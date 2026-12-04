use std::path::PathBuf;

/// Errors produced while resolving, downloading or installing Roblox Studio.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("HTTP request to {url} failed: {source}")]
    Http {
        url: String,
        #[source]
        source: reqwest::Error,
    },

    #[error("invalid version response from {url}: {reason}")]
    InvalidVersion { url: String, reason: String },

    #[error("invalid package manifest: {0}")]
    InvalidManifest(String),

    #[error("checksum mismatch for {package}: expected {expected}, got {actual}")]
    ChecksumMismatch {
        package: String,
        expected: String,
        actual: String,
    },

    #[error("failed to extract {package}: {source}")]
    Extract {
        package: String,
        #[source]
        source: zip::result::ZipError,
    },

    #[error("archive {package} contains an unsafe path: {entry:?}")]
    UnsafeArchivePath { package: String, entry: String },

    #[error("not a Wine prefix (missing drive_c): {0}")]
    NotAPrefix(PathBuf),

    #[error("could not determine the Wine user profile in {0}")]
    NoWineUser(PathBuf),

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

    #[error("background task failed: {0}")]
    Join(#[from] tokio::task::JoinError),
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
