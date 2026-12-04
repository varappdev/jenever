//! Finding what is installed in a prefix: Add/Remove Programs entries and
//! Start Menu shortcuts.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use crate::error::{Error, IoContext, Result};
use crate::lnk;
use crate::registry::Key;
use crate::snapshot::{KnownFolder, Snapshot};

const UNINSTALL: &[(&str, InstallScope)] = &[
    (
        r"HKLM\Software\Microsoft\Windows\CurrentVersion\Uninstall",
        InstallScope::Machine,
    ),
    (
        r"HKLM\Software\Wow6432Node\Microsoft\Windows\CurrentVersion\Uninstall",
        InstallScope::Machine32,
    ),
    (
        r"HKCU\Software\Microsoft\Windows\CurrentVersion\Uninstall",
        InstallScope::User,
    ),
];

/// Where a program registered its uninstall entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum InstallScope {
    /// For all users, by a 64-bit installer (or any installer in a 32-bit
    /// prefix).
    Machine,
    /// For all users, by a 32-bit installer in a 64-bit prefix.
    Machine32,
    /// For the current user only.
    User,
}

/// A program listed in Add/Remove Programs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InstalledProgram {
    /// The name of its `Uninstall` key, such as `roblox-studio` or an MSI
    /// product code.
    pub id: String,
    pub scope: InstallScope,
    /// `DisplayName`
    pub name: String,
    /// `DisplayVersion`
    pub version: Option<String>,
    pub publisher: Option<String>,
    /// `InstallLocation`, as a Unix path.
    pub install_location: Option<PathBuf>,
    /// The file named by `DisplayIcon`, as a Unix path. Often the program's
    /// main executable.
    pub icon: Option<PathBuf>,
    /// `UninstallString`: a Windows command line.
    pub uninstall_command: Option<String>,
}

pub(crate) fn installed(snap: &Snapshot) -> Vec<InstalledProgram> {
    let reg = snap.registry();
    let mut seen: HashSet<*const Key> = HashSet::new();
    let mut programs = Vec::new();

    for &(path, scope) in UNINSTALL {
        for id in reg.subkeys(path) {
            let Some(key) = reg.key(&format!(r"{path}\{id}")) else {
                continue;
            };
            // `Wow6432Node` may link back to the 64-bit key.
            if !seen.insert(key as *const Key) {
                continue;
            }
            if let Some(program) = program_from_key(snap, key, id, scope) {
                programs.push(program);
            }
        }
    }
    programs.sort_by_key(|p| p.name.to_lowercase());
    programs
}

fn program_from_key(
    snap: &Snapshot,
    key: &Key,
    id: String,
    scope: InstallScope,
) -> Option<InstalledProgram> {
    let text = |name: &str| {
        key.string(name)
            .map(|v| snap.expand(v).trim().to_owned())
            .filter(|v| !v.is_empty())
    };
    let hidden = key.dword("SystemComponent") == Some(1)
        || key.string("ParentKeyName").is_some()
        || matches!(
            key.string("ReleaseType"),
            Some("Update" | "Hotfix" | "Security Update")
        );
    if hidden {
        return None;
    }
    Some(InstalledProgram {
        name: text("DisplayName")?,
        version: text("DisplayVersion"),
        publisher: text("Publisher"),
        install_location: text("InstallLocation").and_then(|p| snap.to_unix(&p).ok()),
        icon: text("DisplayIcon").and_then(|p| snap.to_unix(&strip_icon_index(&p).0).ok()),
        uninstall_command: text("UninstallString"),
        id,
        scope,
    })
}

/// Splits `"C:\app.exe",1` or `C:\app.exe,-101` into the path and index.
fn strip_icon_index(s: &str) -> (String, i32) {
    let s = s.trim();
    let (path, index) = match s.rsplit_once(',') {
        Some((path, index)) if index.trim().parse::<i32>().is_ok() => {
            (path, index.trim().parse().unwrap())
        }
        _ => (s, 0),
    };
    (path.trim().trim_matches('"').to_owned(), index)
}

/// A Windows shortcut (`.lnk`) file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Shortcut {
    /// The file name without `.lnk`, which is what Windows shows.
    pub name: String,
    /// The `.lnk` file itself.
    pub path: PathBuf,
    /// What the shortcut runs, as a Unix path.
    pub target: Option<PathBuf>,
    /// What the shortcut runs, as the Windows path stored in it.
    pub target_windows: Option<String>,
    /// Arguments: a Windows command line, not yet split.
    pub arguments: Option<String>,
    pub working_dir: Option<PathBuf>,
    pub icon: Option<PathBuf>,
    pub icon_index: i32,
    pub description: Option<String>,
}

pub(crate) fn read_shortcut(snap: &Snapshot, path: &Path) -> Result<Shortcut> {
    let data = std::fs::read(path).at(path)?;
    let link = lnk::parse(&data).map_err(|reason| Error::InvalidShortcut {
        path: path.to_owned(),
        reason,
    })?;

    let target_windows = link
        .target
        .or_else(|| link.target_unexpanded.map(|t| snap.expand(&t)))
        .or_else(|| {
            let dir = snap.to_windows(path.parent()?).ok()?;
            Some(format!(
                r"{}\{}",
                dir.trim_end_matches('\\'),
                link.relative_path?
            ))
        });
    let unix = |p: &str| snap.to_unix(p).ok();
    let (icon, icon_index) = match &link.icon_location {
        Some(loc) => (unix(loc), link.icon_index),
        None => (None, 0),
    };

    Ok(Shortcut {
        name: path
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default(),
        path: path.to_owned(),
        target: target_windows.as_deref().and_then(unix),
        target_windows,
        arguments: link.arguments,
        working_dir: link.working_dir.as_deref().and_then(unix),
        icon,
        icon_index,
        description: link.description,
    })
}

pub(crate) fn shortcuts(snap: &Snapshot) -> Vec<Shortcut> {
    let root = std::fs::canonicalize(snap.root()).unwrap_or_else(|_| snap.root().to_owned());
    let mut dirs: Vec<PathBuf> = Vec::new();
    for folder in [
        KnownFolder::Programs,
        KnownFolder::CommonPrograms,
        KnownFolder::Desktop,
        KnownFolder::CommonDesktop,
    ] {
        let Some(dir) = snap
            .known_folder(folder)
            .and_then(|d| std::fs::canonicalize(d).ok())
        else {
            continue;
        };
        if !dir.starts_with(&root) {
            tracing::debug!(dir = %dir.display(), "skipping shortcuts outside the prefix");
            continue;
        }
        if !dirs.contains(&dir) {
            dirs.push(dir);
        }
    }

    let mut files = Vec::new();
    for dir in &dirs {
        collect_links(dir, &mut files, 0);
    }
    files
        .into_iter()
        .filter_map(|file| match read_shortcut(snap, &file) {
            Ok(shortcut) => Some(shortcut),
            Err(error) => {
                tracing::debug!(%error, "skipping shortcut");
                None
            }
        })
        .collect()
}

/// Every `.lnk` under `dir`. Symlinked subfolders are not entered.
fn collect_links(dir: &Path, out: &mut Vec<PathBuf>, depth: usize) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let mut entries: Vec<_> = entries.filter_map(|e| e.ok()).collect();
    entries.sort_by_key(|e| e.file_name());
    for entry in entries {
        let path = entry.path();
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        if kind.is_dir() && depth < 8 {
            collect_links(&path, out, depth + 1);
        } else if (kind.is_file() || kind.is_symlink() && path.is_file())
            && path
                .extension()
                .is_some_and(|e| e.eq_ignore_ascii_case("lnk"))
        {
            out.push(path);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn icon_index() {
        assert_eq!(
            strip_icon_index(r#""C:\a b\x.exe",1"#),
            (r"C:\a b\x.exe".into(), 1)
        );
        assert_eq!(
            strip_icon_index(r"C:\x.exe,-101"),
            (r"C:\x.exe".into(), -101)
        );
        assert_eq!(
            strip_icon_index(r"C:\x,y\x.exe"),
            (r"C:\x,y\x.exe".into(), 0)
        );
        assert_eq!(strip_icon_index(r#""C:\x.exe""#), (r"C:\x.exe".into(), 0));
    }
}
