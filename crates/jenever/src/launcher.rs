//! What the launcher does to the prefix, without any UI: set it up, put
//! Studio in place, install WebView2, start Studio and Wine's own tools.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::Stdio;

use jenever_bootstrapper::{Bootstrapper, Deployment, Progress};
use jenever_wine::registry::{RegFile, Value};
use jenever_wine::{CreateOptions, Prefix, WineRuntime};

use crate::config::{Config, Dirs, WineChoice};
use crate::error::{Error, IoContext, Result};
use crate::{debug, gin, gpu, scale};

/// The Wine build the settings point at.
pub fn runtime(config: &Config) -> Result<WineRuntime> {
    Ok(match &config.wine {
        WineChoice::Gin { version: Some(v) } => {
            WineRuntime::from_path(gin::path(v)).map_err(|source| Error::GinMissing {
                version: v.clone(),
                source,
            })?
        }
        WineChoice::Gin { version: None } => return Err(Error::NoGin),
        WineChoice::Custom { path } => WineRuntime::from_path(path)?,
        WineChoice::System => WineRuntime::system()?,
    })
}

/// The prefix, with the environment every Wine command in it gets.
pub fn prefix(config: &Config) -> Result<Prefix> {
    // Jenever shows its own progress, so Gin's wineboot need not open a window
    // when it creates or updates the prefix. Other Wine builds ignore this.
    let mut prefix =
        Prefix::new(&config.prefix, runtime(config)?).with_env("WINEBOOT_HIDE_DIALOG", "1");
    if config.wayland {
        // Without DISPLAY nothing can fall back to X11 or XWayland.
        prefix = prefix.without_env("DISPLAY");
    }
    if config.dxvk {
        // DXVK otherwise writes its logs next to Studio's executable.
        prefix = prefix.with_env("DXVK_LOG_PATH", Dirs::get().logs());
    }
    if config.dedicated_gpu
        && let Some(gpu) = gpu::dedicated()
    {
        for (key, value) in gpu.env() {
            prefix = prefix.with_env(key, value);
        }
    }
    // Last, so they win over Jenever's own.
    for (key, value) in &config.env {
        prefix = prefix.with_env(key, value);
    }
    Ok(prefix)
}

pub fn bootstrapper(config: &Config, prefix: Prefix) -> Bootstrapper {
    Bootstrapper::new(prefix).channel(config.channel.clone())
}

/// Creates the prefix if needed and applies the settings stored in it:
/// the graphics driver and the DPI.
pub async fn configure_prefix(config: &Config, prefix: &Prefix) -> Result<()> {
    let was_running = prefix.is_running();
    prefix
        .create(&CreateOptions::default())
        .await
        .map_err(Error::CreatePrefix)?;

    let mut reg = RegFile::new();
    reg.key(r"HKEY_CURRENT_USER\Software\Wine\Drivers");
    if config.wayland {
        reg.set("Graphics", &Value::String("wayland".into()));
    } else {
        reg.delete_value("Graphics");
    }
    reg.key(DESKTOP);
    match wanted_dpi(config).await {
        Some(dpi) => reg.set("LogPixels", &Value::Dword(dpi)),
        None => reg.delete_value("LogPixels"),
    };
    prefix
        .import_registry(&reg)
        .await
        .map_err(|source| Error::Registry {
            what: "the display settings",
            source,
        })?;
    restart_for_display_settings(prefix, was_running).await
}

/// Ends the Wine session that saving display settings started.
///
/// Wine reads the graphics driver and each monitor's DPI when a session
/// starts and keeps them until it ends, and writing the registry starts a
/// session with the old values. A program started in it would get the old
/// monitor DPI with the new system DPI: Studio stays small and Wine draws
/// its own frame inside the desktop's, as the frame sizes no longer match.
///
/// A session that was already running is left alone, so open programs are
/// not killed; the settings apply once it ends.
async fn restart_for_display_settings(prefix: &Prefix, was_running: bool) -> Result<()> {
    if was_running {
        tracing::warn!(
            "the prefix is in use; display settings apply once everything in it is closed"
        );
        return Ok(());
    }
    prefix.kill().await.map_err(Error::RestartPrefix)
}

const PERSONALIZE: &str =
    r"HKEY_CURRENT_USER\Software\Microsoft\Windows\CurrentVersion\Themes\Personalize";
const THEME_VALUES: [&str; 2] = ["AppsUseLightTheme", "SystemUsesLightTheme"];

/// Sets the prefix's app and system theme to dark or light, as winecfg's
/// "App theme" does. Wine's controls and Studio both read these values.
/// Skipped when the prefix already has them, which saves starting Wine.
pub async fn apply_theme(prefix: &Prefix, dark: bool) -> Result<()> {
    let light = u32::from(!dark);
    let snapshot = prefix.clone();
    let current = tokio::task::spawn_blocking(move || {
        let snap = snapshot.snapshot().ok()?;
        let key = snap.registry().key(PERSONALIZE)?;
        Some(THEME_VALUES.map(|name| key.dword(name)))
    })
    .await?;
    if current == Some(THEME_VALUES.map(|_| Some(light))) {
        return Ok(());
    }
    let mut reg = RegFile::new();
    reg.key(PERSONALIZE);
    for name in THEME_VALUES {
        reg.set(name, &Value::Dword(light));
    }
    prefix
        .import_registry(&reg)
        .await
        .map_err(|source| Error::Registry {
            what: "the theme",
            source,
        })
}

pub fn dpi(scale: f32) -> u32 {
    (96.0 * scale.clamp(0.5, 4.0)).round() as u32
}

const DESKTOP: &str = r"HKEY_CURRENT_USER\Control Panel\Desktop";

/// The DPI the prefix should have: the custom scale's, or else the
/// desktop's. `None` leaves Wine's default (96).
pub async fn wanted_dpi(config: &Config) -> Option<u32> {
    match config.scale {
        Some(scale) => Some(dpi(scale)),
        None => system_dpi(config.wayland).await,
    }
}

/// The DPI matching the desktop's scale, for Wine's Wayland or X11 driver.
pub async fn system_dpi(wayland: bool) -> Option<u32> {
    tokio::task::spawn_blocking(move || scale::system_dpi(wayland))
        .await
        .ok()
        .flatten()
}

/// Gives the prefix the DPI it should have, so it follows the desktop's
/// scale between launches. Skipped when it already has it, which saves
/// starting Wine.
pub async fn apply_dpi(config: &Config, prefix: &Prefix) -> Result<()> {
    let wanted = wanted_dpi(config).await;
    let snapshot = prefix.clone();
    let current = tokio::task::spawn_blocking(move || {
        let snap = snapshot.snapshot().ok()?;
        Some(
            snap.registry()
                .key(DESKTOP)
                .and_then(|k| k.dword("LogPixels")),
        )
    })
    .await?;
    if current == Some(wanted) {
        return Ok(());
    }
    let was_running = prefix.is_running();
    let mut reg = RegFile::new();
    reg.key(DESKTOP);
    match wanted {
        Some(dpi) => reg.set("LogPixels", &Value::Dword(dpi)),
        None => reg.delete_value("LogPixels"),
    };
    prefix
        .import_registry(&reg)
        .await
        .map_err(|source| Error::Registry {
            what: "the DPI",
            source,
        })?;
    restart_for_display_settings(prefix, was_running).await
}

/// Puts the newest Studio in place (or confirms it is already there).
pub async fn bootstrap(
    config: &Config,
    prefix: &Prefix,
    on_progress: impl Fn(Progress) + Send + Sync + 'static,
) -> Result<Deployment> {
    Ok(bootstrapper(config, prefix.clone())
        .bootstrap(on_progress)
        .await?)
}

/// The newest complete Studio deployment in the prefix, found without the
/// network.
pub fn current_deployment(config: &Config, prefix: &Prefix) -> Option<PathBuf> {
    if !prefix.is_initialised() {
        return None;
    }
    bootstrapper(config, prefix.clone())
        .current_deployment()
        .ok()
        .flatten()
}

/// Whether the Evergreen WebView2 runtime is in the prefix.
pub fn webview2_installed(prefix: &Prefix) -> bool {
    let app = prefix
        .drive_c()
        .join("Program Files (x86)/Microsoft/EdgeWebView/Application");
    std::fs::read_dir(app)
        .map(|entries| {
            entries
                .flatten()
                .any(|e| e.path().join("msedgewebview2.exe").is_file())
        })
        .unwrap_or(false)
}

/// Runs the WebView2 setup that ships with Studio, silently.
///
/// Waits only for the setup itself: it leaves `MicrosoftEdgeUpdate.exe`
/// running, so waiting for the whole prefix would never finish.
pub async fn install_webview2(prefix: &Prefix, deployment_dir: &Path) -> Result<()> {
    let setup = deployment_dir.join(jenever_bootstrapper::WEBVIEW2_SETUP);
    if !setup.is_file() {
        return Err(Error::NoWebView2Setup);
    }
    let (stdout, stderr) = log_output("webview2")?;
    let status = prefix
        .launch(&setup)
        .args(["/silent", "/install"])
        .stdin(Stdio::null())
        .stdout(stdout)
        .stderr(stderr)
        .status()
        .await
        .map_err(|source| Error::Spawn {
            program: setup.clone(),
            source,
        })?;
    if !status.success() && !webview2_installed(prefix) {
        return Err(Error::Failed {
            command: "the WebView2 setup",
            status,
        });
    }
    Ok(())
}

/// Starts Studio, through the settings' launch command. Arguments are
/// passed on as Studio's Windows registration would: links as they are,
/// and Unix paths of existing files as Windows paths.
///
/// Each launch gets a fresh `studio.log`; the one before is kept as
/// `studio.prev.log`. Studio gets its own process group, so it outlives
/// whatever started it.
pub fn launch_studio(
    config: &Config,
    prefix: &Prefix,
    deployment_dir: &Path,
    args: &[OsString],
) -> Result<tokio::process::Child> {
    let exe = deployment_dir.join(jenever_bootstrapper::STUDIO_EXE);
    let mut cmd = prefix.launch(&exe);
    for arg in args {
        let path = Path::new(arg);
        if path.is_absolute() && path.exists() {
            cmd.arg(prefix.to_windows(path)?);
        } else {
            cmd.arg(arg);
        }
    }
    let mut cmd = debug::wrap(&config.launch_command, cmd)?;
    let log = studio_log();
    let (stdout, stderr) = log_files(&log, true)?;
    tracing::info!("starting Studio; log: {}", log.display());
    cmd.stdin(Stdio::null())
        .stdout(stdout)
        .stderr(stderr)
        .kill_on_drop(false)
        .process_group(0)
        .spawn()
        .map_err(|source| Error::Spawn {
            program: cmd.as_std().get_program().into(),
            source,
        })
}

/// Where Studio's output (and Wine's, with it) goes.
pub fn studio_log() -> PathBuf {
    Dirs::get().logs().join("studio.log")
}

/// Wine's own programs, as Bottles offers them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tool {
    CommandPrompt,
    Explorer,
    Registry,
    Configuration,
    TaskManager,
    ControlPanel,
    Uninstaller,
    Notepad,
}

impl Tool {
    pub const ALL: [Tool; 8] = [
        Tool::CommandPrompt,
        Tool::Explorer,
        Tool::Registry,
        Tool::Configuration,
        Tool::TaskManager,
        Tool::ControlPanel,
        Tool::Uninstaller,
        Tool::Notepad,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Tool::CommandPrompt => "Command prompt",
            Tool::Explorer => "File explorer",
            Tool::Registry => "Registry editor",
            Tool::Configuration => "Wine configuration",
            Tool::TaskManager => "Task manager",
            Tool::ControlPanel => "Control panel",
            Tool::Uninstaller => "Uninstaller",
            Tool::Notepad => "Notepad",
        }
    }

    pub fn description(self) -> &'static str {
        match self {
            Tool::CommandPrompt => "cmd.exe in a Wine console",
            Tool::Explorer => "Browse the prefix's drives",
            Tool::Registry => "regedit",
            Tool::Configuration => "winecfg: drives, audio, Windows version",
            Tool::TaskManager => "See and end Windows processes",
            Tool::ControlPanel => "control.exe",
            Tool::Uninstaller => "Remove programs installed in the prefix",
            Tool::Notepad => "A plain text editor",
        }
    }

    fn args(self) -> &'static [&'static str] {
        match self {
            Tool::CommandPrompt => &["wineconsole", "cmd"],
            Tool::Explorer => &["explorer"],
            Tool::Registry => &["regedit"],
            Tool::Configuration => &["winecfg"],
            Tool::TaskManager => &["taskmgr"],
            Tool::ControlPanel => &["control"],
            Tool::Uninstaller => &["uninstaller"],
            Tool::Notepad => &["notepad"],
        }
    }
}

/// Starts a Wine tool without waiting for it.
pub fn run_tool(prefix: &Prefix, tool: Tool) -> Result<()> {
    if !prefix.is_initialised() {
        return Err(Error::PrefixNotSetUp);
    }
    let mut cmd = prefix.command();
    cmd.args(tool.args());
    spawn_detached(cmd, "tools")
}

/// Starts a Windows program, or opens any other file the way Explorer
/// would (`start /unix`), without waiting for it.
pub fn run_file(prefix: &Prefix, file: &Path) -> Result<()> {
    if !prefix.is_initialised() {
        return Err(Error::PrefixNotSetUp);
    }
    let is_exe = file
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("exe"));
    let cmd = if is_exe {
        prefix.launch(file)
    } else {
        let mut cmd = prefix.command();
        cmd.args(["start", "/unix"]).arg(file);
        cmd
    };
    spawn_detached(cmd, "tools")
}

fn spawn_detached(mut cmd: tokio::process::Command, log: &str) -> Result<()> {
    let (stdout, stderr) = log_output(log)?;
    let mut child = cmd
        .stdin(Stdio::null())
        .stdout(stdout)
        .stderr(stderr)
        .spawn()
        .map_err(|source| Error::Spawn {
            program: cmd.as_std().get_program().into(),
            source,
        })?;
    // Reap it when it exits so it does not linger as a zombie.
    tokio::spawn(async move {
        let _ = child.wait().await;
    });
    Ok(())
}

/// Opens (appending) `<state>/logs/<name>.log`, for a program's stdout and
/// stderr. Wine's output goes to a file and never to a pipe: background
/// Wine processes inherit the pipe and reading it would wait for them too.
fn log_output(name: &str) -> Result<(std::fs::File, std::fs::File)> {
    log_files(&Dirs::get().logs().join(format!("{name}.log")), false)
}

/// Opens a log for a program's stdout and stderr: appending, or `fresh`,
/// keeping the old one as `<name>.prev.log`.
pub(crate) fn log_files(path: &Path, fresh: bool) -> Result<(std::fs::File, std::fs::File)> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).at(dir)?;
    }
    if fresh && path.exists() {
        let prev = path.with_extension("prev.log");
        std::fs::rename(path, &prev).at(&prev)?;
    }
    let file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
        .at(path)?;
    Ok((file.try_clone().at(path)?, file))
}

/// Deletes the prefix, Studio and everything installed in it.
pub async fn delete_prefix(config: &Config) -> Result<()> {
    let root = &config.prefix;
    if !root.exists() {
        return Ok(());
    }
    match prefix(config) {
        Ok(prefix) if prefix.is_initialised() => Ok(prefix.delete().await?),
        Ok(_) => Err(Error::NotAPrefix(root.clone())),
        Err(e) => Err(Error::DeleteNeedsWine(Box::new(e))),
    }
}
