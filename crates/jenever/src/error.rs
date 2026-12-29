use std::path::PathBuf;
use std::process::ExitStatus;

/// Everything that can go wrong in Jenever itself. Errors from the Wine and
/// bootstrapper crates pass through unchanged unless there is something to
/// add to them.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    // Settings and files.
    #[error("invalid settings in {path}: {source}")]
    InvalidConfig {
        path: PathBuf,
        #[source]
        source: toml::de::Error,
    },

    #[error("could not save the settings: {0}")]
    SaveConfig(#[from] toml::ser::Error),

    #[error("invalid fast flags in {path}: {source}")]
    InvalidFlagsFile {
        path: PathBuf,
        #[source]
        source: serde_json::Error,
    },

    #[error("I/O error at {path}: {source}")]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },

    #[error("copying {from} to {to}: {source}")]
    Copy {
        from: PathBuf,
        to: PathBuf,
        #[source]
        source: std::io::Error,
    },

    // Downloads.
    #[error("HTTP request to {url} failed: {source}")]
    Http {
        url: String,
        #[source]
        source: reqwest::Error,
    },

    #[error("refusing an unsafe name from GitHub: {0:?}")]
    UnsafeName(String),

    #[error("empty checksum file {0}")]
    EmptyChecksum(String),

    #[error("checksum mismatch for {name}: expected {expected}, got {actual}")]
    ChecksumMismatch {
        name: String,
        expected: String,
        actual: String,
    },

    #[error("unpacking {archive}: {source}")]
    Unpack {
        archive: PathBuf,
        #[source]
        source: std::io::Error,
    },

    #[error("{archive} has no {file}")]
    IncompleteArchive {
        archive: PathBuf,
        file: &'static str,
    },

    #[error(
        "Gin has no published build yet. Choose another Wine in Settings, \
         or point Jenever at a Gin build tree"
    )]
    NoGinRelease,

    #[error("the newest DXVK release has no dxvk-*.tar.gz")]
    NoDxvkTarball,

    #[error("there is nowhere to download the {0} fonts from")]
    NoFontSource(&'static str),

    #[error("the Roblox Client Tracker's flag list looks broken ({0} flags)")]
    BrokenCatalog(usize),

    // Wine and the prefix.
    #[error("no Gin build has been downloaded yet")]
    NoGin,

    #[error("Gin build {version} is missing; download it again: {source}")]
    GinMissing {
        version: String,
        #[source]
        source: jenever_wine::Error,
    },

    #[error("set the prefix up first")]
    PrefixNotSetUp,

    #[error("creating the Wine prefix: {0}")]
    CreatePrefix(#[source] jenever_wine::Error),

    #[error("saving {what} in the prefix: {source}")]
    Registry {
        what: &'static str,
        #[source]
        source: jenever_wine::Error,
    },

    #[error("restarting the prefix for its display settings: {0}")]
    RestartPrefix(#[source] jenever_wine::Error),

    #[error("{0} is not a Wine prefix; not deleting it")]
    NotAPrefix(PathBuf),

    #[error("Wine is needed to stop the prefix before deleting it: {0}")]
    DeleteNeedsWine(#[source] Box<Error>),

    // Studio and WebView2.
    #[error("install Roblox Studio first; WebView2 comes with it")]
    WebView2NeedsStudio,

    #[error("this Studio build does not include the WebView2 setup")]
    NoWebView2Setup,

    // Running programs.
    #[error("starting {program}: {source}")]
    Spawn {
        program: PathBuf,
        #[source]
        source: std::io::Error,
    },

    #[error("{command} failed ({status})")]
    Failed {
        command: &'static str,
        status: ExitStatus,
    },

    #[error("running xdg-mime (is xdg-utils installed?): {0}")]
    XdgMime(#[source] std::io::Error),

    #[error("finding Jenever's own path: {0}")]
    CurrentExe(#[source] std::io::Error),

    // Fast flags typed or imported by hand.
    #[error("this is not valid JSON: {0}")]
    NotJson(#[source] serde_json::Error),

    #[error("expected a JSON object of flag names and values, like {{\"FFlagName\": \"True\"}}")]
    FlagsNotObject,

    #[error("{name}'s value must be text, a number or true/false, not {value}")]
    BadFlagValue { name: String, value: String },

    // Debugging.
    #[error("the launch command has an unclosed quote: {0}")]
    BadLaunchCommand(String),

    #[error("expected NAME=value, not {0:?}")]
    BadEnvLine(String),

    #[error("no {0} is running in the prefix")]
    NoSuchProcess(String),

    #[error("there is no log named {0:?}")]
    NoSuchLog(String),

    #[error("{0} took too long")]
    Timeout(&'static str),

    #[error("winedbg's gdb server stopped: {0}")]
    GdbServer(String),

    // The MCP servers and AI clients.
    #[error("the prefix is not set up yet; run `jenever setup` or open Jenever")]
    McpNeedsPrefix,

    #[error("Roblox Studio is not installed; run `jenever setup`")]
    McpNeedsStudio,

    #[error("this Studio version ({0}) has no {exe}; run `jenever update`", exe = crate::mcp::STUDIO_MCP_EXE)]
    NoStudioMcp(String),

    #[error("Jenever's MCP server: {0}")]
    Mcp(String),

    #[error(
        "the Flatpak cannot change other apps' settings; add the server by hand with what \
         `jenever mcp config` prints"
    )]
    McpAddInFlatpak,

    #[error("`{0}` is not on PATH")]
    NotOnPath(&'static str),

    #[error("{path} is not plain JSON (it may have comments); add the server by hand: {source}")]
    ClientSettingsNotJson {
        path: PathBuf,
        #[source]
        source: serde_json::Error,
    },

    #[error("{0} does not hold a JSON object")]
    ClientSettingsNotObject(PathBuf),

    #[error("`{key}` in {path} is not an object")]
    ClientServersNotObject { key: &'static str, path: PathBuf },

    #[error("`{command}` failed ({status}): {output}")]
    ClientCli {
        command: String,
        status: ExitStatus,
        output: String,
    },

    // The program itself.
    #[error("starting the async runtime: {0}")]
    Runtime(#[source] std::io::Error),

    #[error("serving Jenever's other sandboxes: {0}")]
    FlatpakAgent(#[source] std::io::Error),

    #[error(transparent)]
    Gui(#[from] iced::Error),

    /// A job that failed, as its event reported it.
    #[error("{0}")]
    Job(String),

    #[error("background task failed: {0}")]
    Join(#[from] tokio::task::JoinError),

    #[error(transparent)]
    Wine(#[from] jenever_wine::Error),

    #[error(transparent)]
    Bootstrap(#[from] jenever_bootstrapper::Error),
}

pub type Result<T, E = Error> = std::result::Result<T, E>;

pub trait IoContext<T> {
    /// Tags an I/O error with the path it happened at.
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

pub trait HttpContext<T> {
    /// Tags a request error with the URL it was for.
    fn for_url(self, url: impl Into<String>) -> Result<T>;
}

impl<T> HttpContext<T> for reqwest::Result<T> {
    fn for_url(self, url: impl Into<String>) -> Result<T> {
        self.map_err(|source| Error::Http {
            url: url.into(),
            source,
        })
    }
}
