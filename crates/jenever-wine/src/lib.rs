//! Create, inspect and run programs in Wine prefixes.
//!
//! - [`WineRuntime`] finds a Wine build: an installed one, Proton, or a
//!   build tree such as a gin build.
//! - [`Prefix`] sets a prefix up, runs programs in it, changes settings
//!   (DLL overrides, Windows version, drives, registry) and stops it.
//! - [`Snapshot`] reads a prefix without running Wine: Windows to Unix
//!   paths with `%VARIABLES%` expanded, known folders, the registry,
//!   installed programs and shortcuts.
//! - [`icon::extract_png`] takes a program's icon out of its `.exe`.
//!
//! ```no_run
//! # async fn run() -> jenever_wine::Result<()> {
//! use jenever_wine::{CreateOptions, KnownFolder, Prefix, WineRuntime};
//!
//! let wine = WineRuntime::from_path("/home/me/gin/build")?;
//! let prefix = Prefix::new("/home/me/.local/share/jenever/prefix", wine);
//! prefix.create(&CreateOptions::default()).await?;
//!
//! let snap = prefix.snapshot()?;
//! let roblox = snap.to_unix(r"%LOCALAPPDATA%\Roblox")?;
//! let start_menu = snap.known_folder(KnownFolder::Programs);
//! for program in snap.installed_programs() {
//!     println!("{} {:?}", program.name, program.install_location);
//! }
//!
//! let exe = roblox.join("Versions/version-abc/RobloxStudioBeta.exe");
//! prefix.launch(&exe).spawn().ok();
//! # Ok(()) }
//! ```

pub mod env;
mod error;
pub mod icon;
mod lnk;
pub mod paths;
mod prefix;
pub mod programs;
pub mod registry;
pub mod runtime;
pub mod settings;
mod snapshot;

pub use env::Environment;
pub use error::{Error, Result};
pub use paths::Drive;
pub use prefix::{CreateOptions, Prefix};
pub use programs::{InstallScope, InstalledProgram, Shortcut};
pub use runtime::WineRuntime;
pub use settings::{DllMode, WindowsVersion};
pub use snapshot::{KnownFolder, Snapshot};

/// A prefix's architecture.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Arch {
    Win32,
    Win64,
}

impl Arch {
    /// The `WINEARCH` value.
    pub fn as_str(self) -> &'static str {
        match self {
            Arch::Win32 => "win32",
            Arch::Win64 => "win64",
        }
    }
}
