//! The launcher's settings and where it keeps its files.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use crate::error::{Error, IoContext, Result};
use serde::{Deserialize, Serialize};

/// Which Wine runs the prefix.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum WineChoice {
    /// A Gin build downloaded and managed by Jenever, named by its folder
    /// under [`Dirs::runtimes`]. `None` until one is installed.
    Gin { version: Option<String> },
    /// Any Wine build: a `wine` binary, an installed build, Proton or a
    /// build tree.
    Custom { path: PathBuf },
    /// `wine` from `PATH`.
    System,
}

impl Default for WineChoice {
    fn default() -> Self {
        WineChoice::Gin { version: None }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub wine: WineChoice,
    /// The prefix Studio lives in.
    pub prefix: PathBuf,
    /// Studio's deployment channel; `production` by default.
    pub channel: String,
    /// Use Wine's Wayland driver: `DISPLAY` is removed from Wine's
    /// environment and the prefix's graphics driver is set to `wayland`.
    pub wayland: bool,
    /// UI scale; the prefix DPI becomes 96 × scale. `None` follows the
    /// desktop's scale, or keeps Wine's 96 when the desktop does not say.
    pub scale: Option<f32>,
    /// Look for a Studio update every time Studio is started.
    pub update_on_launch: bool,
    /// Give Wine and Studio the desktop's light or dark mode when Studio
    /// starts.
    pub match_system_theme: bool,
    /// Run Direct3D through DXVK (Vulkan) rather than Wine's wined3d.
    pub dxvk: bool,
    /// Render on the dedicated GPU of a hybrid-graphics system (PRIME
    /// offload), when there is one.
    pub dedicated_gpu: bool,
    /// How Studio is started, as in Steam's launch options: `%command%`
    /// stands for Wine's command line, as in `strace -f -o s.log %command%`;
    /// without it the command goes at the end. Leading `NAME=value` words
    /// set environment variables. Empty starts Wine directly.
    pub launch_command: String,
    /// Environment variables for every Wine command in the prefix, such as
    /// `WINEDEBUG`; they win over the ones Jenever sets.
    pub env: BTreeMap<String, String>,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            wine: WineChoice::default(),
            prefix: Dirs::get().data.join("prefix"),
            channel: "production".into(),
            wayland: std::env::var_os("WAYLAND_DISPLAY").is_some(),
            scale: None,
            update_on_launch: true,
            match_system_theme: true,
            dxvk: true,
            dedicated_gpu: false,
            launch_command: String::new(),
            env: BTreeMap::new(),
        }
    }
}

impl Config {
    /// Reads the settings file, or the defaults if there is none.
    pub fn load() -> Result<Self> {
        let path = Dirs::get().config_file();
        match std::fs::read_to_string(&path) {
            Ok(text) => {
                toml::from_str(&text).map_err(|source| Error::InvalidConfig { path, source })
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(e).at(path),
        }
    }

    pub fn save(&self) -> Result<()> {
        let path = Dirs::get().config_file();
        let text = toml::to_string_pretty(self)?;
        write_atomic(&path, text.as_bytes())
    }
}

/// Writes a file through a temporary sibling, so a crash never leaves it
/// half written.
pub fn write_atomic(path: &Path, bytes: &[u8]) -> Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).at(dir)?;
    }
    let tmp = path.with_extension("tmp");
    std::fs::write(&tmp, bytes).at(&tmp)?;
    std::fs::rename(&tmp, path).at(path)
}

/// XDG base directories for Jenever.
#[derive(Debug, Clone)]
pub struct Dirs {
    /// `$XDG_CONFIG_HOME/jenever`
    pub config: PathBuf,
    /// `$XDG_DATA_HOME/jenever`
    pub data: PathBuf,
    /// `$XDG_STATE_HOME/jenever`
    pub state: PathBuf,
    /// `$XDG_CACHE_HOME/jenever`
    pub cache: PathBuf,
    /// `$XDG_DATA_HOME`, where `applications/` lives.
    pub data_home: PathBuf,
}

impl Dirs {
    pub fn get() -> &'static Dirs {
        static DIRS: std::sync::OnceLock<Dirs> = std::sync::OnceLock::new();
        DIRS.get_or_init(|| {
            let home = std::env::var_os("HOME")
                .map(PathBuf::from)
                .unwrap_or_else(|| "/".into());
            let xdg = |var: &str, fallback: &str| {
                std::env::var_os(var)
                    .map(PathBuf::from)
                    .filter(|p| p.is_absolute())
                    .unwrap_or_else(|| home.join(fallback))
            };
            let data_home = xdg("XDG_DATA_HOME", ".local/share");
            Dirs {
                config: xdg("XDG_CONFIG_HOME", ".config").join("jenever"),
                data: data_home.join("jenever"),
                state: xdg("XDG_STATE_HOME", ".local/state").join("jenever"),
                cache: xdg("XDG_CACHE_HOME", ".cache").join("jenever"),
                data_home,
            }
        })
    }

    pub fn config_file(&self) -> PathBuf {
        self.config.join("config.toml")
    }

    /// Where downloaded Gin builds are unpacked, one folder each.
    pub fn runtimes(&self) -> PathBuf {
        self.data.join("runtimes")
    }

    /// Downloaded DXVK releases, one folder a version.
    pub fn dxvk(&self) -> PathBuf {
        self.data.join("dxvk")
    }

    /// Microsoft's fonts, one folder an archive they came in.
    pub fn fonts(&self) -> PathBuf {
        self.data.join("fonts")
    }

    pub fn logs(&self) -> PathBuf {
        self.state.join("logs")
    }
}
