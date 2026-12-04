//! Finding a Wine build: the `wine` loader and the `wineserver` that goes
//! with it.

use std::ffi::OsString;
use std::path::{Path, PathBuf};

use tokio::process::Command;

use crate::error::{Error, IoContext, Result};

/// Layouts tried, in order, when [`WineRuntime::from_path`] gets a directory:
/// `(wine, wineserver, whether the folder holding wine goes on PATH)`.
const LAYOUTS: &[(&str, &str, bool)] = &[
    // An installed build: /usr, /opt/wine-staging, a Lutris or Bottles runner.
    ("bin/wine", "bin/wineserver", true),
    ("bin/wine64", "bin/wineserver", true),
    // Proton, current and older layouts.
    ("files/bin/wine", "files/bin/wineserver", true),
    ("dist/bin/wine", "dist/bin/wineserver", true),
    // A build tree straight out of `make`, such as a gin build.
    ("wine", "server/wineserver", false),
    // The `bin` folder itself.
    ("wine", "wineserver", true),
    ("wine64", "wineserver", true),
];

/// A Wine build. Every command run in a prefix uses its `wine`, and
/// `WINESERVER` points at its `wineserver` so that a different Wine on
/// `PATH` never ends up serving the prefix.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WineRuntime {
    wine: PathBuf,
    wineserver: PathBuf,
    bin_dir: Option<PathBuf>,
}

impl WineRuntime {
    /// Finds Wine at `path`, which may be the `wine` binary, the root of an
    /// installed build (containing `bin/`), a Proton folder (containing
    /// `files/bin/`), a Wine build tree (containing `wine` and
    /// `server/wineserver`), or a folder holding the `wine` binary, such as
    /// a build tree's `loader/`.
    pub fn from_path(path: impl AsRef<Path>) -> Result<Self> {
        let path = std::path::absolute(path.as_ref()).at(path.as_ref())?;

        if path.is_file() {
            let dir = path.parent().unwrap_or(Path::new("/"));
            // `build/wine`, `build/loader/wine` and `build/tools/wine/wine`
            // in a build tree all go with `build/server/wineserver`.
            let candidates = [
                dir.join("wineserver"),
                dir.join("server/wineserver"),
                dir.join("../server/wineserver"),
                dir.join("../../server/wineserver"),
            ];
            let wineserver = candidates
                .into_iter()
                .find(|p| p.is_file())
                .ok_or_else(|| Error::WineNotFound(path.clone()))?;
            let bin_dir = dir.join("wineserver").is_file().then(|| dir.to_owned());
            return Ok(Self {
                wineserver: normalise(&wineserver),
                wine: path,
                bin_dir,
            });
        }

        for (wine, server, on_path) in LAYOUTS {
            let wine = path.join(wine);
            let server = path.join(server);
            if wine.is_file() && server.is_file() {
                return Ok(Self {
                    bin_dir: on_path.then(|| wine.parent().unwrap().to_owned()),
                    wine,
                    wineserver: server,
                });
            }
        }
        // A folder holding the binary but no known layout, such as a build
        // tree's `loader/`: look for its wineserver as for the binary.
        for name in ["wine", "wine64"] {
            let wine = path.join(name);
            if wine.is_file() {
                return Self::from_path(wine).map_err(|_| Error::WineNotFound(path.clone()));
            }
        }
        Err(Error::WineNotFound(path))
    }

    /// The `wine` found on `PATH`.
    pub fn system() -> Result<Self> {
        let path = std::env::var_os("PATH").unwrap_or_default();
        std::env::split_paths(&path)
            .map(|dir| dir.join("wine"))
            .find(|p| p.is_file())
            .ok_or(Error::WineNotOnPath)
            .and_then(Self::from_path)
    }

    /// The `wine` loader.
    pub fn wine(&self) -> &Path {
        &self.wine
    }

    /// The `wineserver` belonging to this build.
    pub fn wineserver(&self) -> &Path {
        &self.wineserver
    }

    /// The folder put first on `PATH` for commands, if this build has a
    /// `bin` folder. A build tree has none.
    pub fn bin_dir(&self) -> Option<&Path> {
        self.bin_dir.as_deref()
    }

    /// The output of `wine --version`, such as `wine-11.23`.
    pub async fn version(&self) -> Result<String> {
        let mut cmd = Command::new(&self.wine);
        cmd.arg("--version");
        self.apply_env(&mut cmd);
        let out = cmd.output().await.at(&self.wine)?;
        if !out.status.success() {
            return Err(Error::Wine {
                command: format!("{} --version", self.wine.display()),
                status: out.status,
            });
        }
        Ok(String::from_utf8_lossy(&out.stdout).trim().to_owned())
    }

    /// Sets `WINESERVER`, and puts [`bin_dir`](Self::bin_dir) first on `PATH`
    /// so that tools started by Wine (such as `wine` from a script) come from
    /// this build.
    pub(crate) fn apply_env(&self, cmd: &mut Command) {
        cmd.env("WINESERVER", &self.wineserver);
        if let Some(bin) = &self.bin_dir {
            let mut path = OsString::from(bin);
            if let Some(rest) = std::env::var_os("PATH").filter(|p| !p.is_empty()) {
                path.push(":");
                path.push(rest);
            }
            cmd.env("PATH", path);
        }
    }
}

/// Removes `.` and `..` without touching the filesystem, so that
/// `build/loader/../server/wineserver` reads as `build/server/wineserver`.
pub(crate) fn normalise(path: &Path) -> PathBuf {
    use std::path::Component;
    let mut out = PathBuf::new();
    for part in path.components() {
        match part {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            other => out.push(other),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn touch(path: &Path) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, "").unwrap();
    }

    #[test]
    fn installed_layout() {
        let dir = tempfile::tempdir().unwrap();
        touch(&dir.path().join("bin/wine"));
        touch(&dir.path().join("bin/wineserver"));
        let rt = WineRuntime::from_path(dir.path()).unwrap();
        assert_eq!(rt.wine(), dir.path().join("bin/wine"));
        assert_eq!(rt.wineserver(), dir.path().join("bin/wineserver"));
        assert_eq!(rt.bin_dir(), Some(dir.path().join("bin").as_path()));
    }

    #[test]
    fn build_tree_layout() {
        let dir = tempfile::tempdir().unwrap();
        touch(&dir.path().join("wine"));
        touch(&dir.path().join("loader/wine"));
        touch(&dir.path().join("server/wineserver"));

        let rt = WineRuntime::from_path(dir.path()).unwrap();
        assert_eq!(rt.wine(), dir.path().join("wine"));
        assert_eq!(rt.wineserver(), dir.path().join("server/wineserver"));
        assert_eq!(rt.bin_dir(), None);

        let rt = WineRuntime::from_path(dir.path().join("loader")).unwrap();
        assert_eq!(rt.wine(), dir.path().join("loader/wine"));
        assert_eq!(rt.wineserver(), dir.path().join("server/wineserver"));

        let rt = WineRuntime::from_path(dir.path().join("loader/wine")).unwrap();
        assert_eq!(rt.wineserver(), dir.path().join("server/wineserver"));
    }

    #[test]
    fn proton_layout() {
        let dir = tempfile::tempdir().unwrap();
        touch(&dir.path().join("files/bin/wine"));
        touch(&dir.path().join("files/bin/wineserver"));
        let rt = WineRuntime::from_path(dir.path()).unwrap();
        assert_eq!(rt.wine(), dir.path().join("files/bin/wine"));
    }

    #[test]
    fn missing() {
        let dir = tempfile::tempdir().unwrap();
        assert!(matches!(
            WineRuntime::from_path(dir.path()),
            Err(Error::WineNotFound(_))
        ));
    }
}
