use std::path::PathBuf;

/// Errors produced while finding Wine or working with a prefix.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("no Wine build found at {0} (looked for wine and wineserver)")]
    WineNotFound(PathBuf),

    #[error("`wine` was not found on PATH")]
    WineNotOnPath,

    #[error("not an initialised Wine prefix: {0}")]
    NotAPrefix(PathBuf),

    #[error("invalid registry file {path}, line {line}: {reason}")]
    Registry {
        path: PathBuf,
        line: usize,
        reason: String,
    },

    #[error("not an absolute Windows path: {0:?}")]
    InvalidWindowsPath(String),

    #[error("drive {0}: is not mapped in this prefix")]
    UnmappedDrive(char),

    #[error("invalid drive letter {0:?}")]
    InvalidDrive(char),

    #[error("could not determine the Windows user of {0}")]
    NoUser(PathBuf),

    #[error("invalid shortcut {path}: {reason}")]
    InvalidShortcut { path: PathBuf, reason: &'static str },

    #[error("could not take the icon out of {path}: {reason}")]
    Icon { path: PathBuf, reason: &'static str },

    #[error("`{command}` exited unsuccessfully ({status})")]
    Wine {
        command: String,
        status: std::process::ExitStatus,
    },

    #[error("I/O error at {path}: {source}")]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
}

pub type Result<T, E = Error> = std::result::Result<T, E>;

pub(crate) trait IoContext<T> {
    fn at(self, path: impl Into<PathBuf>) -> Result<T>;
}

impl<T> IoContext<T> for std::io::Result<T> {
    fn at(self, path: impl Into<PathBuf>) -> Result<T> {
        self.map_err(|source| Error::Io {
            path: path.into(),
            source,
        })
    }
}
