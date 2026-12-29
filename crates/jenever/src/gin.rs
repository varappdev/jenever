//! Downloading and managing Gin builds.
//!
//! Releases of <https://github.com/varappdev/gin> are tagged
//! `gin-<wine version>-<YYYYMMDD>`, with `.1`, `.2`… appended to further
//! ones on the same day. Gin's CI attaches `<tag>.tar.xz` and its `.sha256`
//! to each. The tarball holds one folder, named like the tarball, with an
//! installed Wine (`bin/wine`, `lib/wine/…`) that runs from wherever it is
//! unpacked.

use std::path::{Path, PathBuf};

use futures::StreamExt;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use tokio::io::AsyncWriteExt;

use crate::config::Dirs;
use crate::error::{Error, HttpContext, IoContext, Result};

pub const REPO: &str = "varappdev/gin";

/// A Gin build published as a GitHub release.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Release {
    pub tag: String,
    /// The tarball's name without `.tar.xz`; also the folder it unpacks to.
    pub name: String,
    pub url: String,
    pub size: u64,
    pub sha256_url: Option<String>,
    pub published_at: String,
}

#[derive(Deserialize)]
struct GhRelease {
    tag_name: String,
    draft: bool,
    prerelease: bool,
    #[serde(default)]
    published_at: Option<String>,
    assets: Vec<GhAsset>,
}

#[derive(Deserialize)]
struct GhAsset {
    name: String,
    size: u64,
    browser_download_url: String,
}

pub fn client() -> reqwest::Client {
    reqwest::Client::builder()
        .user_agent(concat!("jenever/", env!("CARGO_PKG_VERSION")))
        .build()
        .expect("TLS backend is available")
}

/// The newest published, non-prerelease Gin build. `None` if no release
/// has a Gin tarball yet.
pub async fn latest(client: &reqwest::Client) -> Result<Option<Release>> {
    let url = format!("https://api.github.com/repos/{REPO}/releases?per_page=20");
    let releases: Vec<GhRelease> = client
        .get(&url)
        .header("Accept", "application/vnd.github+json")
        .send()
        .await
        .and_then(|r| r.error_for_status())
        .for_url(&url)?
        .json()
        .await
        .for_url(&url)?;
    Ok(newest(releases))
}

/// The most recently published release with a tarball. GitHub does not
/// promise to list them in that order.
fn newest(releases: Vec<GhRelease>) -> Option<Release> {
    releases
        .into_iter()
        .filter(|r| !r.draft && !r.prerelease)
        .filter_map(release_from)
        // All in UTC and in one format, so they compare as text.
        .max_by(|a, b| a.published_at.cmp(&b.published_at))
}

fn release_from(r: GhRelease) -> Option<Release> {
    let tarball = r
        .assets
        .iter()
        .find(|a| a.name.starts_with("gin-") && a.name.ends_with(".tar.xz"))?;
    let name = tarball.name.strip_suffix(".tar.xz")?.to_owned();
    let sha = format!("{}.sha256", tarball.name);
    Some(Release {
        tag: r.tag_name.clone(),
        url: tarball.browser_download_url.clone(),
        size: tarball.size,
        sha256_url: r
            .assets
            .iter()
            .find(|a| a.name == sha)
            .map(|a| a.browser_download_url.clone()),
        published_at: r.published_at.unwrap_or_default(),
        name,
    })
}

/// Gin builds already unpacked, newest last.
pub fn installed() -> Vec<String> {
    let Ok(entries) = std::fs::read_dir(Dirs::get().runtimes()) else {
        return Vec::new();
    };
    let mut names: Vec<String> = entries
        .flatten()
        .filter(|e| e.path().join("bin/wine").is_file())
        .filter_map(|e| e.file_name().into_string().ok())
        .filter(|n| !n.starts_with('.'))
        .collect();
    sort_builds(&mut names);
    names
}

/// Sorts build names from oldest to newest.
fn sort_builds(names: &mut [String]) {
    names.sort_by(|a, b| build_date(a).cmp(&build_date(b)).then_with(|| a.cmp(b)));
}

/// The date a build's name ends in and its number within that day. The Wine
/// version does not order builds: as text, `12.0-rc3` comes after `12.0-2027…`.
/// `None`, which sorts first, for names without a date.
fn build_date(name: &str) -> Option<(u32, u32)> {
    let (_, suffix) = name.rsplit_once('-')?;
    let (date, number) = suffix.split_once('.').unwrap_or((suffix, "0"));
    if date.len() != 8 {
        return None;
    }
    Some((date.parse().ok()?, number.parse().ok()?))
}

pub fn path(version: &str) -> PathBuf {
    Dirs::get().runtimes().join(version)
}

/// Downloads, checks and unpacks a release. Returns the folder name, to be
/// stored as the Gin version. Already-unpacked builds are not downloaded
/// again. `progress` gets bytes done and the total.
pub async fn install(
    client: &reqwest::Client,
    release: &Release,
    progress: impl Fn(u64, u64),
) -> Result<String> {
    let runtimes = Dirs::get().runtimes();
    let dest = runtimes.join(&release.name);
    if dest.join("bin/wine").is_file() {
        return Ok(release.name.clone());
    }
    if release.name.contains(['/', '\\']) || release.name.starts_with('.') {
        return Err(Error::UnsafeName(release.name.clone()));
    }

    let expected = match &release.sha256_url {
        Some(url) => {
            let text = client
                .get(url)
                .send()
                .await
                .and_then(|r| r.error_for_status())
                .for_url(url)?
                .text()
                .await
                .for_url(url)?;
            Some(
                text.split_whitespace()
                    .next()
                    .ok_or_else(|| Error::EmptyChecksum(url.clone()))?
                    .to_ascii_lowercase(),
            )
        }
        None => {
            tracing::warn!("{} has no .sha256; not checking it", release.name);
            None
        }
    };

    let cache = Dirs::get().cache.clone();
    tokio::fs::create_dir_all(&cache).await.at(&cache)?;
    let archive = cache.join(format!("{}.tar.xz", release.name));
    let part = archive.with_extension("xz.part");

    let response = client
        .get(&release.url)
        .send()
        .await
        .and_then(|r| r.error_for_status())
        .for_url(&release.url)?;
    let total = response.content_length().unwrap_or(release.size);
    let mut file = tokio::fs::File::create(&part).await.at(&part)?;
    let mut hasher = Sha256::new();
    let mut done = 0u64;
    let mut body = response.bytes_stream();
    progress(0, total);
    while let Some(chunk) = body.next().await {
        let chunk = chunk.for_url(&release.url)?;
        hasher.update(&chunk);
        file.write_all(&chunk).await.at(&part)?;
        done += chunk.len() as u64;
        progress(done, total);
    }
    file.flush().await.at(&part)?;
    drop(file);

    let actual = hex(&hasher.finalize());
    if let Some(expected) = expected
        && expected != actual
    {
        let _ = tokio::fs::remove_file(&part).await;
        return Err(Error::ChecksumMismatch {
            name: release.name.clone(),
            expected,
            actual,
        });
    }
    tokio::fs::rename(&part, &archive).await.at(&archive)?;

    let name = release.name.clone();
    tokio::task::spawn_blocking(move || unpack(&archive, &runtimes, &name)).await??;
    Ok(release.name.clone())
}

/// Unpacks into a hidden folder first and moves the build into place, so
/// an interrupted unpack never looks installed.
fn unpack(archive: &Path, runtimes: &Path, name: &str) -> Result<()> {
    let staging = runtimes.join(format!(".unpack-{name}"));
    let _ = std::fs::remove_dir_all(&staging);
    std::fs::create_dir_all(&staging).at(&staging)?;
    let file = std::fs::File::open(archive).at(archive)?;
    let mut tar = tar::Archive::new(xz2::read::XzDecoder::new(std::io::BufReader::new(file)));
    tar.set_preserve_permissions(true);
    tar.unpack(&staging).map_err(|source| Error::Unpack {
        archive: archive.to_owned(),
        source,
    })?;

    // The tarball holds a single folder; take it whatever it is called.
    let mut top = std::fs::read_dir(&staging)
        .at(&staging)?
        .flatten()
        .map(|e| e.path());
    let root = match (top.next(), top.next()) {
        (Some(only), None) if only.is_dir() => only,
        _ => staging.clone(),
    };
    if !root.join("bin/wine").is_file() {
        let _ = std::fs::remove_dir_all(&staging);
        return Err(Error::IncompleteArchive {
            archive: archive.to_owned(),
            file: "bin/wine",
        });
    }
    let dest = runtimes.join(name);
    let _ = std::fs::remove_dir_all(&dest);
    std::fs::rename(&root, &dest).at(&dest)?;
    let _ = std::fs::remove_dir_all(&staging);
    let _ = std::fs::remove_file(archive);
    Ok(())
}

pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn picks_the_tarball_and_its_checksum() {
        let json = r#"{"tag_name":"gin-12.0-20270120","draft":false,"prerelease":false,"published_at":"2026-12-01T00:00:00Z","assets":[
            {"name":"gin-12.0-20270120.tar.xz.sha256","size":90,"browser_download_url":"https://x/sha"},
            {"name":"gin-12.0-20270120.tar.xz","size":1000,"browser_download_url":"https://x/tar"}]}"#;
        let r = release_from(serde_json::from_str(json).unwrap()).unwrap();
        assert_eq!(r.name, "gin-12.0-20270120");
        assert_eq!(r.url, "https://x/tar");
        assert_eq!(r.sha256_url.as_deref(), Some("https://x/sha"));
    }

    #[test]
    fn skips_releases_without_a_tarball() {
        let json =
            r#"{"tag_name":"gin-12.0-20270120","draft":false,"prerelease":false,"assets":[]}"#;
        assert!(release_from(serde_json::from_str(json).unwrap()).is_none());
    }

    #[test]
    fn newest_release_goes_by_publish_date() {
        let release = |tag: &str, published: &str, prerelease: bool| GhRelease {
            tag_name: tag.into(),
            draft: false,
            prerelease,
            published_at: Some(published.into()),
            assets: vec![GhAsset {
                name: format!("{tag}.tar.xz"),
                size: 1,
                browser_download_url: "https://x/tar".into(),
            }],
        };
        let r = newest(vec![
            release("gin-12.0-rc3-20261229", "2026-12-29T16:07:47Z", false),
            release("gin-12.0-20270120", "2027-01-20T12:00:00Z", false),
            release("gin-12.1-20270201", "2027-02-01T12:00:00Z", true),
        ])
        .unwrap();
        assert_eq!(r.tag, "gin-12.0-20270120");
        assert!(newest(Vec::new()).is_none());
    }

    #[test]
    fn sorts_builds_by_date() {
        let expected = [
            "custom-build",
            "gin-v1-wine-11.0",
            "gin-12.0-rc3-20261229",
            "gin-12.0-rc3-20261229.2",
            "gin-12.0-rc3-20261229.10",
            "gin-12.0-20270120",
            "gin-12.2-20270301",
            "gin-12.10-20270701",
        ];
        let mut names: Vec<String> = expected.iter().rev().map(|n| n.to_string()).collect();
        sort_builds(&mut names);
        assert_eq!(names, expected);
    }
}
