//! A Wine prefix and the Wine build that runs it.

use std::ffi::{OsStr, OsString};
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicU64, Ordering};

use tokio::process::Command;

use crate::Arch;
use crate::error::{Error, IoContext, Result};
use crate::paths::{self, Drive};
use crate::programs::Shortcut;
use crate::registry::{RegFile, Value};
use crate::runtime::WineRuntime;
use crate::settings::{DllMode, WindowsVersion, dll_overrides_env};
use crate::snapshot::Snapshot;

const DLL_OVERRIDES_KEY: &str = r"HKEY_CURRENT_USER\Software\Wine\DllOverrides";

/// Options for [`Prefix::create`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CreateOptions {
    pub arch: Arch,
    /// Let `wineboot` offer to install Wine Mono (.NET). Off by default:
    /// it opens a download dialog.
    pub mono: bool,
    /// Let `wineboot` offer to install Wine Gecko (the old IE engine). Off
    /// by default, for the same reason.
    pub gecko: bool,
    /// The Windows version to report, if not Wine's default.
    pub windows_version: Option<WindowsVersion>,
}

impl Default for CreateOptions {
    fn default() -> Self {
        Self {
            arch: Arch::Win64,
            mono: false,
            gecko: false,
            windows_version: None,
        }
    }
}

/// A Wine prefix, and the Wine build used to run things in it.
///
/// Creating a `Prefix` touches nothing on disk. Commands from
/// [`command`](Self::command) and [`launch`](Self::launch) get:
///
/// - `WINEPREFIX`, and `WINESERVER` for the chosen build;
/// - `WINEDEBUG=-all`, unless `WINEDEBUG` is already set;
/// - `WINEDLLOVERRIDES` with `winemenubuilder.exe` disabled, so programs in
///   the prefix do not add menu entries and file associations to the Linux
///   desktop. Change this with [`with_dll_override`](Self::with_dll_override);
/// - anything set with [`with_env`](Self::with_env).
#[derive(Debug, Clone)]
pub struct Prefix {
    root: PathBuf,
    runtime: WineRuntime,
    dll_overrides: Vec<(String, DllMode)>,
    env: Vec<(OsString, Option<OsString>)>,
}

impl Prefix {
    pub fn new(root: impl Into<PathBuf>, runtime: WineRuntime) -> Self {
        let root = root.into();
        Self {
            root: std::path::absolute(&root).unwrap_or(root),
            runtime,
            dll_overrides: vec![("winemenubuilder.exe".into(), DllMode::Disabled)],
            env: Vec::new(),
        }
    }

    /// Overrides how a DLL loads for commands started from this `Prefix`
    /// (through `WINEDLLOVERRIDES`). Nothing is saved in the prefix; use
    /// [`set_dll_overrides`](Self::set_dll_overrides) for that.
    pub fn with_dll_override(mut self, dll: impl Into<String>, mode: DllMode) -> Self {
        let dll = dll.into();
        self.dll_overrides
            .retain(|(d, _)| !d.eq_ignore_ascii_case(&dll));
        self.dll_overrides.push((dll, mode));
        self
    }

    /// Sets an environment variable for commands started from this `Prefix`.
    /// `WINEDLLOVERRIDES` is added to the prefix's own overrides rather than
    /// replacing them.
    pub fn with_env(mut self, key: impl Into<OsString>, value: impl Into<OsString>) -> Self {
        self.env.push((key.into(), Some(value.into())));
        self
    }

    /// Removes an inherited environment variable, such as `DISPLAY` to make
    /// Wine use its Wayland driver.
    pub fn without_env(mut self, key: impl Into<OsString>) -> Self {
        self.env.push((key.into(), None));
        self
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn runtime(&self) -> &WineRuntime {
        &self.runtime
    }

    pub fn drive_c(&self) -> PathBuf {
        self.root.join("drive_c")
    }

    pub fn dosdevices(&self) -> PathBuf {
        self.root.join("dosdevices")
    }

    /// Whether `wineboot` has set the prefix up: it has a `system.reg` and
    /// a `drive_c`.
    pub fn is_initialised(&self) -> bool {
        self.root.join("system.reg").is_file() && self.drive_c().is_dir()
    }

    /// The architecture, read from the top of `system.reg`.
    pub fn arch(&self) -> Result<Option<Arch>> {
        let path = self.root.join("system.reg");
        let file = std::fs::File::open(&path).at(&path)?;
        for line in BufReader::new(file).lines().take(10) {
            let line = line.at(&path)?;
            match line.trim().strip_prefix("#arch=") {
                Some("win32") => return Ok(Some(Arch::Win32)),
                Some("win64") => return Ok(Some(Arch::Win64)),
                _ if line.starts_with('[') => break,
                _ => {}
            }
        }
        Ok(None)
    }

    /// Sets the prefix up with `wineboot --init`. Does nothing if it is
    /// already set up. Waits for `wineserver` to exit, so the registry is
    /// on disk when this returns.
    pub async fn create(&self, options: &CreateOptions) -> Result<()> {
        if self.is_initialised() {
            return Ok(());
        }
        tokio::fs::create_dir_all(&self.root).await.at(&self.root)?;

        let mut cmd = self.boot_command("--init", options.mono, options.gecko);
        cmd.env("WINEARCH", options.arch.as_str());
        run(cmd, "wineboot --init").await?;
        self.wait().await?;

        if !self.is_initialised() {
            return Err(Error::NotAPrefix(self.root.clone()));
        }
        if let Some(version) = options.windows_version {
            self.set_windows_version(version).await?;
            self.wait().await?;
        }
        Ok(())
    }

    /// Brings the prefix up to date with the Wine build (`wineboot --update`).
    /// Wine also does this by itself the first time a newer build runs.
    /// Mono and Gecko are not offered.
    pub async fn update(&self) -> Result<()> {
        if !self.is_initialised() {
            return Err(Error::NotAPrefix(self.root.clone()));
        }
        run(
            self.boot_command("--update", false, false),
            "wineboot --update",
        )
        .await?;
        self.wait().await
    }

    fn boot_command(&self, mode: &str, mono: bool, gecko: bool) -> Command {
        let mut extra = Vec::new();
        if !mono {
            extra.push(("mscoree", DllMode::Disabled));
        }
        if !gecko {
            extra.push(("mshtml", DllMode::Disabled));
        }
        let mut cmd = self.command_with(&extra);
        cmd.args(["wineboot", mode]);
        cmd
    }

    /// Reads the registry, environment and drives. This reads a few
    /// megabytes from disk; in async code, consider
    /// [`tokio::task::spawn_blocking`].
    pub fn snapshot(&self) -> Result<Snapshot> {
        Snapshot::load(self)
    }

    /// A `wine` command with the prefix's environment and no arguments yet.
    pub fn command(&self) -> Command {
        self.command_with(&[])
    }

    fn command_with(&self, extra_overrides: &[(&str, DllMode)]) -> Command {
        let mut cmd = Command::new(self.runtime.wine());
        self.runtime.apply_env(&mut cmd);
        cmd.env("WINEPREFIX", &self.root);
        if std::env::var_os("WINEDEBUG").is_none() {
            cmd.env("WINEDEBUG", "-all");
        }

        let ours = self
            .dll_overrides
            .iter()
            .map(|(d, m)| (d.as_str(), *m))
            .chain(extra_overrides.iter().copied());
        let mut overrides = dll_overrides_env(ours);
        // The inherited value, then any given with `with_env`, go after
        // ours rather than replacing them.
        let inherited = std::env::var_os("WINEDLLOVERRIDES");
        let given = self
            .env
            .iter()
            .filter(|(k, _)| k == "WINEDLLOVERRIDES")
            .filter_map(|(_, v)| v.as_ref());
        for extra in inherited.iter().chain(given) {
            let extra = extra.to_string_lossy();
            if extra.is_empty() {
                continue;
            }
            if !overrides.is_empty() {
                overrides.push(';');
            }
            overrides.push_str(&extra);
        }
        if !overrides.is_empty() {
            cmd.env("WINEDLLOVERRIDES", overrides);
        }

        for (key, value) in &self.env {
            if key == "WINEDLLOVERRIDES" && value.is_some() {
                continue;
            }
            match value {
                Some(value) => cmd.env(key, value),
                None => cmd.env_remove(key),
            };
        }
        cmd
    }

    /// A command that runs a Windows program, given by its Unix path, from
    /// its own folder. Add arguments before spawning it.
    pub fn launch(&self, exe: impl AsRef<Path>) -> Command {
        let exe = exe.as_ref();
        let mut cmd = self.command();
        cmd.arg(exe);
        if let Some(dir) = exe.parent().filter(|d| !d.as_os_str().is_empty()) {
            cmd.current_dir(dir);
        }
        cmd
    }

    /// A command that opens a shortcut the way Explorer would, with its
    /// arguments and working folder. It waits for the program to exit.
    pub fn launch_shortcut(&self, shortcut: &Shortcut) -> Command {
        let mut cmd = self.command();
        cmd.args([OsStr::new("start"), "/wait".as_ref(), "/unix".as_ref()])
            .arg(&shortcut.path);
        cmd
    }

    /// Runs `wine <args>` with no input or output and waits for it, failing
    /// on a non-zero exit.
    ///
    /// Output is discarded on purpose: Wine's background processes inherit
    /// the pipes, so reading them would wait for those processes too.
    pub async fn run<I, S>(&self, args: I) -> Result<()>
    where
        I: IntoIterator<Item = S>,
        S: AsRef<OsStr>,
    {
        let args: Vec<OsString> = args.into_iter().map(|a| a.as_ref().to_owned()).collect();
        let shown = args
            .iter()
            .map(|a| a.to_string_lossy())
            .collect::<Vec<_>>()
            .join(" ");
        let mut cmd = self.command();
        cmd.args(&args);
        run(cmd, &shown).await
    }

    /// Imports a `.reg` file with `wine reg import`.
    pub async fn import_registry(&self, reg: &RegFile) -> Result<()> {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let dir = self.drive_c().join("windows").join("temp");
        tokio::fs::create_dir_all(&dir).await.at(&dir)?;
        let file = dir.join(format!(
            "jenever-{}-{}.reg",
            std::process::id(),
            COUNTER.fetch_add(1, Ordering::Relaxed)
        ));
        tokio::fs::write(&file, reg.to_utf16le()).await.at(&file)?;
        let result = match self.to_windows(&file) {
            Ok(path) => {
                self.run([OsStr::new("reg"), "import".as_ref(), path.as_ref()])
                    .await
            }
            Err(e) => Err(e),
        };
        let _ = tokio::fs::remove_file(&file).await;
        result
    }

    /// Saves DLL overrides in the prefix (`HKCU\Software\Wine\DllOverrides`).
    /// `None` removes a DLL's override.
    pub async fn set_dll_overrides(&self, overrides: &[(&str, Option<DllMode>)]) -> Result<()> {
        let mut reg = RegFile::new();
        reg.key(DLL_OVERRIDES_KEY);
        for (dll, mode) in overrides {
            match mode {
                Some(mode) => reg.set(dll, &Value::String(mode.registry_value().into())),
                None => reg.delete_value(dll),
            };
        }
        self.import_registry(&reg).await
    }

    /// Sets the Windows version the prefix reports, with `winecfg -v`.
    pub async fn set_windows_version(&self, version: WindowsVersion) -> Result<()> {
        let arch = self.arch()?.unwrap_or(Arch::Win64);
        self.run(["winecfg", "-v", version.winecfg_name(arch)])
            .await
    }

    /// The prefix's drive letters.
    pub fn drives(&self) -> Result<Vec<Drive>> {
        paths::drives(&self.dosdevices())
    }

    /// Maps a drive letter to a Unix folder, replacing any existing mapping.
    pub fn set_drive(&self, letter: char, target: impl AsRef<Path>) -> Result<()> {
        let link = paths::drive_link(&self.dosdevices(), letter)?;
        let target = std::path::absolute(target.as_ref()).at(target.as_ref())?;
        if link.symlink_metadata().is_ok() {
            std::fs::remove_file(&link).at(&link)?;
        }
        std::os::unix::fs::symlink(&target, &link).at(&link)
    }

    /// Removes a drive letter. Removing a letter that is not mapped is not
    /// an error.
    pub fn remove_drive(&self, letter: char) -> Result<()> {
        let link = paths::drive_link(&self.dosdevices(), letter)?;
        match std::fs::remove_file(&link) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e).at(link),
            _ => Ok(()),
        }
    }

    /// The Unix path for an absolute Windows path. `%VARIABLES%` are not
    /// expanded here; [`Snapshot::to_unix`] does that.
    pub fn to_unix(&self, windows: &str) -> Result<PathBuf> {
        paths::to_unix(&self.dosdevices(), windows)
    }

    /// The Windows path a program in the prefix would use for a Unix path:
    /// on the most specific drive that holds it, or `\\?\unix\…`.
    pub fn to_windows(&self, unix: &Path) -> Result<String> {
        paths::to_windows(&self.drives()?, unix)
    }

    /// Whether a `wineserver` is serving this prefix right now. Checked by
    /// connecting to its socket, without starting Wine.
    pub fn is_running(&self) -> bool {
        use std::os::unix::fs::MetadataExt;
        let Ok(meta) = std::fs::metadata(&self.root) else {
            return false;
        };
        // Wine puts the socket in /tmp/.wine-<uid>/server-<dev>-<inode>/.
        let socket = format!(
            "/tmp/.wine-{}/server-{:x}-{:x}/socket",
            meta.uid(),
            meta.dev(),
            meta.ino()
        );
        std::os::unix::net::UnixStream::connect(socket).is_ok()
    }

    /// Waits for every program in the prefix to exit and `wineserver` to
    /// save the registry and stop (`wineserver -w`).
    pub async fn wait(&self) -> Result<()> {
        if !self.is_running() {
            return Ok(());
        }
        run(self.wineserver_command("-w"), "wineserver -w").await
    }

    /// Kills every program in the prefix and its `wineserver`
    /// (`wineserver -k`). Programs are not asked to close first;
    /// `wineserver` still saves the registry as it stops.
    pub async fn kill(&self) -> Result<()> {
        if !self.is_running() {
            return Ok(());
        }
        run(self.wineserver_command("-k"), "wineserver -k").await?;
        self.wait().await
    }

    fn wineserver_command(&self, arg: &str) -> Command {
        let mut cmd = Command::new(self.runtime.wineserver());
        cmd.arg(arg).env("WINEPREFIX", &self.root);
        cmd
    }

    /// Kills anything running in the prefix and deletes it. Refuses a
    /// folder that is not an initialised prefix.
    pub async fn delete(self) -> Result<()> {
        if !self.is_initialised() {
            return Err(Error::NotAPrefix(self.root));
        }
        self.kill().await?;
        tokio::fs::remove_dir_all(&self.root).await.at(&self.root)
    }
}

/// Runs a command with no stdio and checks its exit status.
async fn run(mut cmd: Command, shown: &str) -> Result<()> {
    let program = PathBuf::from(cmd.as_std().get_program());
    tracing::debug!(command = shown, "running");
    let status = cmd
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .await
        .at(&program)?;
    if !status.success() {
        return Err(Error::Wine {
            command: shown.to_owned(),
            status,
        });
    }
    Ok(())
}
