//! Drive letters and converting paths between Windows and Unix.

use std::ffi::OsString;
use std::io::ErrorKind;
use std::path::{Component, Path, PathBuf};

use crate::error::{Error, IoContext, Result};
use crate::runtime::normalise;

/// A drive letter and the Unix folder it maps to, from the prefix's
/// `dosdevices` folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Drive {
    /// Upper case, such as `C`.
    pub letter: char,
    /// Where the drive points, made absolute.
    pub target: PathBuf,
}

/// Reads the drive symlinks (`c:`, `z:`, …) in `dosdevices`, sorted by letter.
pub(crate) fn drives(dosdevices: &Path) -> Result<Vec<Drive>> {
    let mut drives = Vec::new();
    for entry in std::fs::read_dir(dosdevices).at(dosdevices)? {
        let entry = entry.at(dosdevices)?;
        let Some(letter) = drive_letter(&entry.file_name()) else {
            continue;
        };
        let Ok(target) = std::fs::read_link(entry.path()) else {
            continue;
        };
        drives.push(Drive {
            letter,
            target: normalise(&dosdevices.join(target)),
        });
    }
    drives.sort_by_key(|d| d.letter);
    Ok(drives)
}

/// `c:` → `C`. Raw device entries such as `d::` are not drives.
fn drive_letter(name: &std::ffi::OsStr) -> Option<char> {
    let name = name.to_str()?;
    let mut chars = name.chars();
    match (chars.next(), chars.next(), chars.next()) {
        (Some(l), Some(':'), None) if l.is_ascii_alphabetic() => Some(l.to_ascii_uppercase()),
        _ => None,
    }
}

/// The `dosdevices` entry name for a drive letter.
pub(crate) fn drive_link(dosdevices: &Path, letter: char) -> Result<PathBuf> {
    if !letter.is_ascii_alphabetic() {
        return Err(Error::InvalidDrive(letter));
    }
    Ok(dosdevices.join(format!("{}:", letter.to_ascii_lowercase())))
}

/// Converts an absolute Windows path to the Unix path Wine would open.
///
/// Accepts `C:\…`, `C:/…`, `\\?\C:\…`, `\??\C:\…` and `\\?\unix\…`. Each
/// part is matched against the files on disk ignoring case, as Wine does;
/// parts that do not exist yet are kept as written.
pub(crate) fn to_unix(dosdevices: &Path, path: &str) -> Result<PathBuf> {
    let invalid = || Error::InvalidWindowsPath(path.to_owned());
    let mut s = path.trim().replace('/', "\\");
    for prefix in [r"\\?\", r"\??\", r"\\.\"] {
        if let Some(rest) = s.strip_prefix(prefix) {
            s = rest.to_owned();
            break;
        }
    }
    if s.len() >= 5 && s[..5].eq_ignore_ascii_case("unix\\") {
        let unix = s[4..].replace('\\', "/");
        return Ok(normalise(Path::new(&unix)));
    }

    let mut chars = s.chars();
    let letter = match (chars.next(), chars.next()) {
        (Some(l), Some(':')) if l.is_ascii_alphabetic() => l,
        _ => return Err(invalid()),
    };
    let link = drive_link(dosdevices, letter)?;
    let target = match std::fs::read_link(&link) {
        Ok(t) => normalise(&dosdevices.join(t)),
        Err(e) if e.kind() == ErrorKind::NotFound => {
            return Err(Error::UnmappedDrive(letter.to_ascii_uppercase()));
        }
        Err(e) => return Err(e).at(link),
    };

    let mut parts: Vec<&str> = Vec::new();
    for part in s[2..].split('\\') {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            part => parts.push(part),
        }
    }

    let mut out = target;
    let mut on_disk = true;
    for part in parts {
        let name = if on_disk {
            find_ignoring_case(&out, part)
        } else {
            None
        };
        match name {
            Some(name) => out.push(name),
            None => {
                on_disk = false;
                out.push(part);
            }
        }
    }
    Ok(out)
}

/// The entry of `dir` named `name`, ignoring case.
fn find_ignoring_case(dir: &Path, name: &str) -> Option<OsString> {
    if dir.join(name).symlink_metadata().is_ok() {
        return Some(name.into());
    }
    let lower = name.to_lowercase();
    std::fs::read_dir(dir)
        .ok()?
        .filter_map(|e| e.ok())
        .map(|e| e.file_name())
        .find(|n| n.to_str().is_some_and(|n| n.to_lowercase() == lower))
}

/// Converts a Unix path to the Windows path a program in the prefix sees:
/// a drive letter if one covers it (the most specific one wins), otherwise
/// `\\?\unix\…`.
pub(crate) fn to_windows(drives: &[Drive], path: &Path) -> Result<String> {
    let path = canonicalise_lenient(&std::path::absolute(path).at(path)?);
    let mut best: Option<(usize, char, &Path)> = None;
    let targets: Vec<(char, PathBuf)> = drives
        .iter()
        .filter_map(|d| Some((d.letter, std::fs::canonicalize(&d.target).ok()?)))
        .collect();
    for (letter, target) in &targets {
        if let Ok(rest) = path.strip_prefix(target) {
            let depth = target.components().count();
            if best.is_none_or(|(d, _, _)| depth > d) {
                best = Some((depth, *letter, rest));
            }
        }
    }
    Ok(match best {
        Some((_, letter, rest)) => {
            let mut out = format!("{letter}:");
            for part in rest.components() {
                out.push('\\');
                out.push_str(&part.as_os_str().to_string_lossy());
            }
            if rest.as_os_str().is_empty() {
                out.push('\\');
            }
            out
        }
        None => format!(r"\\?\unix{}", path.to_string_lossy().replace('/', "\\")),
    })
}

/// Resolves symlinks in the part of `path` that exists and keeps the rest.
fn canonicalise_lenient(path: &Path) -> PathBuf {
    let path = normalise(path);
    let mut existing = path.as_path();
    let mut tail = Vec::new();
    loop {
        if let Ok(mut real) = std::fs::canonicalize(existing) {
            real.extend(tail.iter().rev());
            return real;
        }
        match (existing.parent(), existing.components().next_back()) {
            (Some(parent), Some(Component::Normal(name))) => {
                tail.push(name.to_owned());
                existing = parent;
            }
            _ => return path,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;

    /// A fake prefix: `c:` → `../drive_c`, `z:` → `/`, `d:` → a folder
    /// elsewhere.
    fn prefix() -> (tempfile::TempDir, PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let dosdevices = root.join("pfx/dosdevices");
        std::fs::create_dir_all(&dosdevices).unwrap();
        std::fs::create_dir_all(root.join("pfx/drive_c/Program Files/My App")).unwrap();
        std::fs::create_dir_all(root.join("data")).unwrap();
        symlink("../drive_c", dosdevices.join("c:")).unwrap();
        symlink("/", dosdevices.join("z:")).unwrap();
        symlink(root.join("data"), dosdevices.join("d:")).unwrap();
        symlink("/dev/sr0", dosdevices.join("d::")).unwrap();
        (dir, root)
    }

    #[test]
    fn lists_drives() {
        let (_dir, root) = prefix();
        let drives = drives(&root.join("pfx/dosdevices")).unwrap();
        let letters: Vec<char> = drives.iter().map(|d| d.letter).collect();
        assert_eq!(letters, ['C', 'D', 'Z']);
        assert_eq!(drives[0].target, root.join("pfx/drive_c"));
    }

    #[test]
    fn windows_to_unix() {
        let (_dir, root) = prefix();
        let dd = root.join("pfx/dosdevices");
        let c = root.join("pfx/drive_c");

        assert_eq!(
            to_unix(&dd, r"c:\PROGRAM FILES\my app\new\File.txt").unwrap(),
            c.join("Program Files/My App/new/File.txt")
        );
        assert_eq!(
            to_unix(&dd, r"\\?\C:/Program Files/./x/../My App").unwrap(),
            c.join("Program Files/My App")
        );
        assert_eq!(to_unix(&dd, r"C:\").unwrap(), c);
        assert_eq!(to_unix(&dd, r"Z:\usr\bin").unwrap(), Path::new("/usr/bin"));
        assert_eq!(
            to_unix(&dd, r"\\?\unix\usr\lib").unwrap(),
            Path::new("/usr/lib")
        );
        assert_eq!(to_unix(&dd, r"d:\x").unwrap(), root.join("data/x"));
        assert!(matches!(
            to_unix(&dd, r"Q:\x"),
            Err(Error::UnmappedDrive('Q'))
        ));
        assert!(matches!(
            to_unix(&dd, r"relative\path"),
            Err(Error::InvalidWindowsPath(_))
        ));
    }

    #[test]
    fn unix_to_windows() {
        let (_dir, root) = prefix();
        let drives = drives(&root.join("pfx/dosdevices")).unwrap();
        let c = root.join("pfx/drive_c");

        assert_eq!(
            to_windows(&drives, &c.join("Program Files/My App/missing.exe")).unwrap(),
            r"C:\Program Files\My App\missing.exe"
        );
        assert_eq!(to_windows(&drives, &c).unwrap(), r"C:\");
        assert_eq!(to_windows(&drives, &root.join("data/f")).unwrap(), r"D:\f");
        let tmp = root.join("elsewhere");
        assert_eq!(
            to_windows(&drives, &tmp).unwrap(),
            format!("Z:{}", tmp.to_string_lossy().replace('/', "\\"))
        );
        // Without a Z: drive, Wine falls back to the \\?\unix namespace.
        let no_z: Vec<Drive> = drives.into_iter().filter(|d| d.letter != 'Z').collect();
        assert_eq!(
            to_windows(&no_z, Path::new("/usr/bin")).unwrap(),
            r"\\?\unix\usr\bin"
        );
    }
}
