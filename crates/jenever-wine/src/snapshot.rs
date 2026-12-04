//! A read-only view of a prefix: its registry, environment and drives,
//! loaded once from disk.

use std::path::{Path, PathBuf};

use crate::env::Environment;
use crate::error::Result;
use crate::paths::{self, Drive};
use crate::programs::{self, InstalledProgram, Shortcut};
use crate::registry::Registry;
use crate::settings::{DllMode, WindowsVersion};
use crate::{Arch, Prefix};

const USER_SHELL_FOLDERS: &str =
    r"HKCU\Software\Microsoft\Windows\CurrentVersion\Explorer\User Shell Folders";
const USER_SHELL_FOLDERS_SAVED: &str =
    r"HKCU\Software\Microsoft\Windows\CurrentVersion\Explorer\Shell Folders";
const COMMON_SHELL_FOLDERS: &str =
    r"HKLM\Software\Microsoft\Windows\CurrentVersion\Explorer\User Shell Folders";
const COMMON_SHELL_FOLDERS_SAVED: &str =
    r"HKLM\Software\Microsoft\Windows\CurrentVersion\Explorer\Shell Folders";
const DLL_OVERRIDES: &str = r"HKCU\Software\Wine\DllOverrides";
const NT_CURRENT_VERSION: &str = r"HKLM\Software\Microsoft\Windows NT\CurrentVersion";

/// A prefix's registry, environment variables and drives as they were on
/// disk when [`Prefix::snapshot`] loaded them.
///
/// `wineserver` saves the registry every 30 seconds or so and when it exits,
/// so values written by a running program may not be here yet. Paths and
/// drives are always read live.
#[derive(Debug, Clone)]
pub struct Snapshot {
    registry: Registry,
    environment: Environment,
    drives: Vec<Drive>,
    root: PathBuf,
}

impl Snapshot {
    pub(crate) fn load(prefix: &Prefix) -> Result<Self> {
        if !prefix.is_initialised() {
            return Err(crate::Error::NotAPrefix(prefix.root().to_owned()));
        }
        let registry = Registry::load(prefix.root())?;
        let environment = Environment::from_registry(&registry);
        Ok(Self {
            drives: prefix.drives()?,
            root: prefix.root().to_owned(),
            registry,
            environment,
        })
    }

    pub fn registry(&self) -> &Registry {
        &self.registry
    }

    /// The environment a 64-bit program starts with. See
    /// [`Environment::from_registry`] for what is and is not included.
    pub fn environment(&self) -> &Environment {
        &self.environment
    }

    pub fn arch(&self) -> Option<Arch> {
        self.registry.arch()
    }

    /// The Windows user name (`%USERNAME%`).
    pub fn user(&self) -> Option<&str> {
        self.environment.get("USERNAME")
    }

    /// The prefix folder.
    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn drives(&self) -> &[Drive] {
        &self.drives
    }

    /// Replaces `%VARIABLES%` in `s`.
    pub fn expand(&self, s: &str) -> String {
        self.environment.expand(s)
    }

    /// The Unix path for a Windows path that may contain `%VARIABLES%`,
    /// such as `%LOCALAPPDATA%\Roblox`. Parts are matched ignoring case, as
    /// Wine does; parts that do not exist are kept as written.
    pub fn to_unix(&self, windows: &str) -> Result<PathBuf> {
        paths::to_unix(&self.root.join("dosdevices"), &self.expand(windows))
    }

    /// The Windows path a program in the prefix would use for a Unix path.
    pub fn to_windows(&self, unix: &Path) -> Result<String> {
        paths::to_windows(&self.drives, unix)
    }

    /// The Windows path of a known folder, such as
    /// `C:\users\me\AppData\Local`.
    pub fn known_folder_windows(&self, folder: KnownFolder) -> Option<String> {
        if folder == KnownFolder::SystemX86 && self.arch() == Some(Arch::Win32) {
            return None;
        }
        let (user_key, saved_key, name) = match folder.source() {
            Source::Env(var) => return self.environment.get(var).map(str::to_owned),
            Source::Fixed(path) => return Some(self.expand(path)),
            Source::User(name) => (USER_SHELL_FOLDERS, USER_SHELL_FOLDERS_SAVED, name),
            Source::Common(name) => (COMMON_SHELL_FOLDERS, COMMON_SHELL_FOLDERS_SAVED, name),
        };
        self.registry
            .string(user_key, name)
            .or_else(|| self.registry.string(saved_key, name))
            .map(|p| self.expand(p))
    }

    /// The Unix path of a known folder.
    pub fn known_folder(&self, folder: KnownFolder) -> Option<PathBuf> {
        self.to_unix(&self.known_folder_windows(folder)?).ok()
    }

    /// The DLL overrides saved in the prefix (`HKCU\Software\Wine\DllOverrides`).
    /// Values Wine would not understand are left out.
    pub fn dll_overrides(&self) -> Vec<(String, DllMode)> {
        let Some(key) = self.registry.key(DLL_OVERRIDES) else {
            return Vec::new();
        };
        key.values()
            .filter(|(name, _)| !name.is_empty())
            .filter_map(|(name, v)| Some((name.to_owned(), DllMode::parse(v.as_str()?)?)))
            .collect()
    }

    /// The Windows version the prefix reports, from its build number.
    pub fn windows_version(&self) -> Option<WindowsVersion> {
        let key = self.registry.key(NT_CURRENT_VERSION)?;
        let build = key
            .string("CurrentBuild")
            .or_else(|| key.string("CurrentBuildNumber"))?;
        WindowsVersion::from_build(build.trim().parse().ok()?)
    }

    /// Programs registered for Add/Remove Programs, sorted by name. System
    /// components and updates are left out, as Windows does.
    pub fn installed_programs(&self) -> Vec<InstalledProgram> {
        programs::installed(self)
    }

    /// Shortcuts in the Start Menu and on the Desktop, for the user and for
    /// all users. Shortcuts that cannot be read are skipped, and so are
    /// folders outside the prefix: Wine links the user's Desktop to the
    /// Linux one, which every prefix shares.
    pub fn shortcuts(&self) -> Vec<Shortcut> {
        programs::shortcuts(self)
    }

    /// Reads one `.lnk` file.
    pub fn shortcut(&self, path: &Path) -> Result<Shortcut> {
        programs::read_shortcut(self, path)
    }
}

/// Folders whose location the prefix records in the registry or the
/// environment.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum KnownFolder {
    /// `%USERPROFILE%`
    Profile,
    Desktop,
    Documents,
    Downloads,
    Music,
    Pictures,
    Videos,
    Favorites,
    SavedGames,
    /// `%APPDATA%`
    RoamingAppData,
    /// `%LOCALAPPDATA%`
    LocalAppData,
    /// `%USERPROFILE%\AppData\LocalLow`
    LocalAppDataLow,
    /// `%TEMP%`
    Temp,
    StartMenu,
    /// The Start Menu's `Programs` folder.
    Programs,
    Startup,
    CommonDesktop,
    CommonDocuments,
    CommonStartMenu,
    CommonPrograms,
    CommonStartup,
    /// `%ProgramData%`
    ProgramData,
    /// `%PUBLIC%`
    Public,
    /// `%ProgramFiles%` (the 64-bit one in a 64-bit prefix)
    ProgramFiles,
    /// `%ProgramFiles(x86)%`, only in a 64-bit prefix.
    ProgramFilesX86,
    CommonProgramFiles,
    CommonProgramFilesX86,
    /// `%SystemRoot%`
    Windows,
    /// `%SystemRoot%\system32`
    System,
    /// `%SystemRoot%\syswow64`, the 32-bit system folder of a 64-bit prefix.
    SystemX86,
    Fonts,
}

enum Source {
    Env(&'static str),
    Fixed(&'static str),
    User(&'static str),
    Common(&'static str),
}

impl KnownFolder {
    fn source(self) -> Source {
        use KnownFolder::*;
        use Source::*;
        match self {
            Profile => Env("USERPROFILE"),
            Desktop => User("Desktop"),
            Documents => User("Personal"),
            Downloads => User("{374DE290-123F-4565-9164-39C4925E467B}"),
            Music => User("My Music"),
            Pictures => User("My Pictures"),
            Videos => User("My Videos"),
            Favorites => User("Favorites"),
            SavedGames => User("{4C5C32FF-BB9D-43B0-B5B4-2D72E54EAAA4}"),
            RoamingAppData => User("AppData"),
            LocalAppData => User("Local AppData"),
            LocalAppDataLow => User("{A520A1A4-1780-4FF6-BD18-167343C5AF16}"),
            Temp => Env("TEMP"),
            StartMenu => User("Start Menu"),
            Programs => User("Programs"),
            Startup => User("Startup"),
            CommonDesktop => Common("Common Desktop"),
            CommonDocuments => Common("Common Documents"),
            CommonStartMenu => Common("Common Start Menu"),
            CommonPrograms => Common("Common Programs"),
            CommonStartup => Common("Common Startup"),
            ProgramData => Env("ProgramData"),
            Public => Env("PUBLIC"),
            ProgramFiles => Env("ProgramFiles"),
            ProgramFilesX86 => Env("ProgramFiles(x86)"),
            CommonProgramFiles => Env("CommonProgramFiles"),
            CommonProgramFilesX86 => Env("CommonProgramFiles(x86)"),
            Windows => Env("SystemRoot"),
            System => Fixed(r"%SystemRoot%\system32"),
            SystemX86 => Fixed(r"%SystemRoot%\syswow64"),
            Fonts => User("Fonts"),
        }
    }
}
