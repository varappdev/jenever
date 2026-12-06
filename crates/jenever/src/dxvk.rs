//! DXVK: Direct3D 8–11 on Vulkan, in place of Wine's wined3d.
//!
//! Releases come from <https://github.com/doitsujin/dxvk>. Each holds
//! `dxvk-<version>.tar.gz` with `x64/` and `x32/` folders of DLLs. Only
//! the DLLs are kept, unpacked under [`Dirs::dxvk`] one version a folder.
//! Installing copies them into the prefix's system folders and sets their
//! DLL overrides to `native`, as Gin's `setup-prefix.sh` and DXVK's own
//! instructions do.

use std::path::{Path, PathBuf};

use futures::StreamExt;
use jenever_wine::registry::{RegFile, Value};
use jenever_wine::{Arch, Prefix};
use serde::Deserialize;
use tokio::io::AsyncWriteExt;

use crate::config::Dirs;
use crate::error::{Error, HttpContext, IoContext, Result};

pub const REPO: &str = "doitsujin/dxvk";

/// The DLLs DXVK replaces. Older releases lack `d3d8`; missing ones are
/// skipped.
pub const DLLS: [&str; 5] = ["d3d8", "d3d9", "d3d10core", "d3d11", "dxgi"];

/// Written in the prefix once DXVK is in it; holds the version.
const MARKER: &str = ".jenever-dxvk";

const OVERRIDES_KEY: &str = r"HKEY_CURRENT_USER\Software\Wine\DllOverrides";

/// A DXVK release on GitHub.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Release {
    /// The version without the `v`, such as `2.7.1`.
    pub version: String,
    pub url: String,
    pub size: u64,
}

#[derive(Deserialize)]
struct GhRelease {
    tag_name: String,
    assets: Vec<GhAsset>,
}

#[derive(Deserialize)]
struct GhAsset {
    name: String,
    size: u64,
    browser_download_url: String,
}

/// The newest DXVK release.
pub async fn latest(client: &reqwest::Client) -> Result<Release> {
    let url = format!("https://api.github.com/repos/{REPO}/releases/latest");
    let release: GhRelease = client
        .get(&url)
        .header("Accept", "application/vnd.github+json")
        .send()
        .await
        .and_then(|r| r.error_for_status())
        .for_url(&url)?
        .json()
        .await
        .for_url(&url)?;
    release_from(release).ok_or(Error::NoDxvkTarball)
}

fn release_from(r: GhRelease) -> Option<Release> {
    let version = r
        .tag_name
        .strip_prefix('v')
        .unwrap_or(&r.tag_name)
        .to_owned();
    let want = format!("dxvk-{version}.tar.gz");
    let asset = r.assets.into_iter().find(|a| a.name == want)?;
    Some(Release {
        version,
        url: asset.browser_download_url,
        size: asset.size,
    })
}

/// Versions already downloaded, newest last.
pub fn downloaded() -> Vec<String> {
    let Ok(entries) = std::fs::read_dir(Dirs::get().dxvk()) else {
        return Vec::new();
    };
    let mut versions: Vec<String> = entries
        .flatten()
        .filter(|e| e.path().join("x64/dxgi.dll").is_file())
        .filter_map(|e| e.file_name().into_string().ok())
        .filter(|n| !n.starts_with('.'))
        .collect();
    versions.sort_by_key(|a| version_key(a));
    versions
}

fn version_key(v: &str) -> Vec<u64> {
    v.split(['.', '-'])
        .map(|p| p.parse().unwrap_or(0))
        .collect()
}

fn path(version: &str) -> PathBuf {
    Dirs::get().dxvk().join(version)
}

/// Downloads and unpacks a release, unless it is already here. `progress`
/// gets bytes done and the total.
pub async fn download(
    client: &reqwest::Client,
    release: &Release,
    progress: impl Fn(u64, u64),
) -> Result<()> {
    if release.version.contains(['/', '\\']) || release.version.starts_with('.') {
        return Err(Error::UnsafeName(release.version.clone()));
    }
    if path(&release.version).join("x64/dxgi.dll").is_file() {
        return Ok(());
    }

    let response = client
        .get(&release.url)
        .send()
        .await
        .and_then(|r| r.error_for_status())
        .for_url(&release.url)?;
    let total = response.content_length().unwrap_or(release.size);
    let cache = Dirs::get().cache.clone();
    tokio::fs::create_dir_all(&cache).await.at(&cache)?;
    let archive = cache.join(format!("dxvk-{}.tar.gz", release.version));
    let part = archive.with_extension("gz.part");
    let mut file = tokio::fs::File::create(&part).await.at(&part)?;
    let mut done = 0u64;
    let mut body = response.bytes_stream();
    progress(0, total);
    while let Some(chunk) = body.next().await {
        let chunk = chunk.for_url(&release.url)?;
        file.write_all(&chunk).await.at(&part)?;
        done += chunk.len() as u64;
        progress(done, total);
    }
    file.flush().await.at(&part)?;
    drop(file);
    tokio::fs::rename(&part, &archive).await.at(&archive)?;

    let version = release.version.clone();
    tokio::task::spawn_blocking(move || {
        let result = unpack(&archive, &Dirs::get().dxvk(), &version);
        let _ = std::fs::remove_file(&archive);
        result
    })
    .await?
}

/// Keeps only `x64/*.dll` and `x32/*.dll`. Unpacks into a hidden folder
/// first, so an interrupted unpack never looks downloaded.
fn unpack(archive: &Path, root: &Path, version: &str) -> Result<()> {
    let staging = root.join(format!(".unpack-{version}"));
    let _ = std::fs::remove_dir_all(&staging);
    for arch in ["x64", "x32"] {
        std::fs::create_dir_all(staging.join(arch)).at(staging.join(arch))?;
    }

    let unpack_error = |source| Error::Unpack {
        archive: archive.to_owned(),
        source,
    };
    let file = std::fs::File::open(archive).at(archive)?;
    let mut tar = tar::Archive::new(flate2::read::GzDecoder::new(std::io::BufReader::new(file)));
    for entry in tar.entries().map_err(unpack_error)? {
        let mut entry = entry.map_err(unpack_error)?;
        let path = entry.path().map_err(unpack_error)?.into_owned();
        // `dxvk-<version>/x64/d3d11.dll`: take the last two parts only.
        let mut parts = path.iter().rev();
        let (Some(name), Some(arch)) = (parts.next(), parts.next()) else {
            continue;
        };
        let Some(name) = name.to_str() else { continue };
        let Some(stem) = name.strip_suffix(".dll") else {
            continue;
        };
        if (arch == "x64" || arch == "x32") && DLLS.contains(&stem) {
            entry
                .unpack(staging.join(arch).join(name))
                .map_err(unpack_error)?;
        }
    }
    if !staging.join("x64/dxgi.dll").is_file() {
        let _ = std::fs::remove_dir_all(&staging);
        return Err(Error::IncompleteArchive {
            archive: archive.to_owned(),
            file: "x64/dxgi.dll",
        });
    }
    let dest = root.join(version);
    let _ = std::fs::remove_dir_all(&dest);
    std::fs::rename(&staging, &dest).at(&dest)?;
    Ok(())
}

/// The DXVK version in the prefix, if Jenever put one there.
pub fn installed(prefix: &Prefix) -> Option<String> {
    let text = std::fs::read_to_string(prefix.root().join(MARKER)).ok()?;
    let version = text.trim();
    (!version.is_empty()).then(|| version.to_owned())
}

/// Where each DXVK architecture goes in this prefix: 64-bit DLLs in
/// `system32` and 32-bit ones in `syswow64`, or 32-bit ones in `system32`
/// in a 32-bit prefix.
fn targets(prefix: &Prefix) -> Vec<(&'static str, PathBuf)> {
    let windows = prefix.drive_c().join("windows");
    match prefix.arch().ok().flatten() {
        Some(Arch::Win32) => vec![("x32", windows.join("system32"))],
        _ => vec![
            ("x64", windows.join("system32")),
            ("x32", windows.join("syswow64")),
        ],
    }
}

/// Copies a downloaded version into the prefix and makes Wine load it.
pub async fn install(prefix: &Prefix, version: &str) -> Result<()> {
    if !prefix.is_initialised() {
        return Err(Error::PrefixNotSetUp);
    }
    let source = path(version);
    let mut reg = RegFile::new();
    reg.key(OVERRIDES_KEY);
    for dll in DLLS {
        let file = format!("{dll}.dll");
        let mut copied = false;
        for (arch, dir) in targets(prefix) {
            let from = source.join(arch).join(&file);
            if !from.is_file() || !dir.is_dir() {
                continue;
            }
            let to = dir.join(&file);
            // Replace rather than write through: the old file may be a
            // symlink into the Wine build.
            let _ = tokio::fs::remove_file(&to).await;
            tokio::fs::copy(&from, &to)
                .await
                .map_err(|source| Error::Copy {
                    from: from.clone(),
                    to: to.clone(),
                    source,
                })?;
            copied = true;
        }
        if copied {
            reg.set(dll, &Value::String("native".into()));
        }
    }
    prefix
        .import_registry(&reg)
        .await
        .map_err(|source| Error::Registry {
            what: "DXVK's DLL overrides",
            source,
        })?;
    let marker = prefix.root().join(MARKER);
    tokio::fs::write(&marker, format!("{version}\n"))
        .await
        .at(marker)?;
    Ok(())
}

/// Takes DXVK out of the prefix: its DLLs go and Wine's own (builtin)
/// ones load again. `wineboot --update` puts Wine's placeholders back.
pub async fn uninstall(prefix: &Prefix) -> Result<()> {
    if prefix.is_initialised() {
        let mut reg = RegFile::new();
        reg.key(OVERRIDES_KEY);
        for dll in DLLS {
            for (_, dir) in targets(prefix) {
                let _ = tokio::fs::remove_file(dir.join(format!("{dll}.dll"))).await;
            }
            // Explicit, so Wine never looks for the DLL files just removed.
            reg.set(dll, &Value::String("builtin".into()));
        }
        prefix
            .import_registry(&reg)
            .await
            .map_err(|source| Error::Registry {
                what: "Wine's own Direct3D DLL overrides",
                source,
            })?;
    }
    let marker = prefix.root().join(MARKER);
    match tokio::fs::remove_file(&marker).await {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e).at(marker),
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn picks_the_tarball() {
        let json = r#"{"tag_name":"v2.7.1","assets":[
            {"name":"dxvk-2.7.1.tar.gz","size":10,"browser_download_url":"https://x/tar"},
            {"name":"dxvk-native-2.7.1-steamrt-sniper.tar.gz","size":11,"browser_download_url":"https://x/native"}]}"#;
        let r = release_from(serde_json::from_str(json).unwrap()).unwrap();
        assert_eq!(r.version, "2.7.1");
        assert_eq!(r.url, "https://x/tar");
    }

    #[test]
    fn sorts_versions_numerically() {
        let mut v = vec!["2.10", "2.7.1", "2.9"];
        v.sort_by_key(|a| version_key(a));
        assert_eq!(v, ["2.7.1", "2.9", "2.10"]);
    }

    #[test]
    fn unpacks_only_the_dlls() {
        let dir = tempfile::tempdir().unwrap();
        let archive = dir.path().join("dxvk-9.9.tar.gz");
        {
            let gz = flate2::write::GzEncoder::new(
                std::fs::File::create(&archive).unwrap(),
                flate2::Compression::fast(),
            );
            let mut tar = tar::Builder::new(gz);
            for path in [
                "dxvk-9.9/x64/dxgi.dll",
                "dxvk-9.9/x64/d3d11.dll",
                "dxvk-9.9/x32/d3d9.dll",
                "dxvk-9.9/x64/other.dll",
                "dxvk-9.9/setup_dxvk.sh",
            ] {
                let mut header = tar::Header::new_gnu();
                header.set_size(3);
                header.set_mode(0o644);
                header.set_cksum();
                tar.append_data(&mut header, path, &b"dll"[..]).unwrap();
            }
            tar.into_inner().unwrap().finish().unwrap();
        }
        let root = dir.path().join("dxvk");
        unpack(&archive, &root, "9.9").unwrap();
        let out = root.join("9.9");
        assert!(out.join("x64/dxgi.dll").is_file());
        assert!(out.join("x64/d3d11.dll").is_file());
        assert!(out.join("x32/d3d9.dll").is_file());
        assert!(!out.join("x64/other.dll").exists());
        assert!(!out.join("setup_dxvk.sh").exists());
        assert!(!root.join(".unpack-9.9").exists());
    }
}
