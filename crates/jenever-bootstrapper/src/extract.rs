//! Unpacking package archives.
//!
//! Roblox builds its archives on Windows: entry names use `\` separators and
//! folders appear as entries such as `\` or `\Qt5\`. They are turned into
//! relative `/` paths here, and anything that would escape the target folder
//! is refused.

use std::fs;
use std::io;
use std::path::{Component, Path, PathBuf};

use crate::error::{Error, IoContext, Result};

/// Unpacks the archive at `archive` into `dest`, creating folders as needed
/// and overwriting files. Blocking; call it from `spawn_blocking`.
pub fn extract(package: &str, archive: &Path, dest: &Path) -> Result<()> {
    let zip_err = |source| Error::Extract {
        package: package.to_owned(),
        source,
    };
    let file = fs::File::open(archive).at(archive)?;
    let mut zip = zip::ZipArchive::new(io::BufReader::new(file)).map_err(zip_err)?;
    fs::create_dir_all(dest).at(dest)?;

    for i in 0..zip.len() {
        let mut entry = zip.by_index(i).map_err(zip_err)?;
        let raw = entry.name().map_err(zip_err)?.into_owned();
        let Some(relative) = entry_path(&raw) else {
            return Err(Error::UnsafeArchivePath {
                package: package.to_owned(),
                entry: raw,
            });
        };
        let is_dir = raw.ends_with(['\\', '/']);
        if relative.as_os_str().is_empty() {
            continue;
        }
        let target = dest.join(&relative);
        if is_dir {
            fs::create_dir_all(&target).at(&target)?;
            continue;
        }
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent).at(parent)?;
        }
        let mut out = fs::File::create(&target).at(&target)?;
        io::copy(&mut entry, &mut out).at(&target)?;
    }
    Ok(())
}

/// Turns an archive entry name into a safe relative path, or `None` if it
/// would leave the target folder.
pub fn entry_path(name: &str) -> Option<PathBuf> {
    let mut out = PathBuf::new();
    for part in name.split(['\\', '/']) {
        match part {
            "" | "." => {}
            ".." => return None,
            // Drive letters such as `C:` and any other colon are not allowed.
            part if part.contains(':') => return None,
            part => {
                let mut components = Path::new(part).components();
                match (components.next(), components.next()) {
                    (Some(Component::Normal(_)), None) => out.push(part),
                    _ => return None,
                }
            }
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalises_windows_names() {
        assert_eq!(entry_path("\\").unwrap(), PathBuf::new());
        assert_eq!(entry_path("\\Qt5\\").unwrap(), PathBuf::from("Qt5"));
        assert_eq!(
            entry_path("Qt5\\imageformats\\qgif.dll").unwrap(),
            PathBuf::from("Qt5/imageformats/qgif.dll")
        );
    }

    #[test]
    fn refuses_escapes() {
        assert!(entry_path("..\\evil.dll").is_none());
        assert!(entry_path("a\\..\\..\\evil").is_none());
        assert!(entry_path("C:\\Windows\\evil").is_none());
    }

    #[test]
    fn extracts_backslash_archive() {
        use std::io::Write;
        let dir = std::env::temp_dir().join(format!("jenever-extract-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let archive = dir.join("test.zip");
        {
            let mut zip = zip::ZipWriter::new(fs::File::create(&archive).unwrap());
            let opts = zip::write::SimpleFileOptions::default();
            zip.add_directory("\\Qt5\\", opts).unwrap();
            zip.start_file("Qt5\\platforms\\qwindows.dll", opts)
                .unwrap();
            zip.write_all(b"dll").unwrap();
            zip.finish().unwrap();
        }
        let out = dir.join("out");
        extract("test.zip", &archive, &out).unwrap();
        assert_eq!(
            fs::read(out.join("Qt5/platforms/qwindows.dll")).unwrap(),
            b"dll"
        );
        fs::remove_dir_all(&dir).unwrap();
    }
}
