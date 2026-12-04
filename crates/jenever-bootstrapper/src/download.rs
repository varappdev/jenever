//! Downloading packages with MD5 verification and a reusable cache.

use std::path::{Path, PathBuf};
use std::time::Duration;

use futures::StreamExt;
use md5::{Digest, Md5};
use tokio::io::AsyncWriteExt;

use crate::error::{Error, IoContext, Result};
use crate::manifest::Package;

/// How many times a failed download is attempted before giving up.
pub const ATTEMPTS: u32 = 3;

/// Downloads `package` into `cache_dir`, named after its MD5, and returns the
/// path. A cached file whose MD5 already matches is reused without a request.
///
/// `on_bytes` is called with the change in downloaded bytes: positive per
/// chunk, negative when a corrupt copy is thrown away before a retry.
pub async fn fetch_package(
    client: &reqwest::Client,
    base_url: &str,
    version_guid: &str,
    package: &Package,
    cache_dir: &Path,
    on_bytes: &(dyn Fn(i64) + Send + Sync),
) -> Result<PathBuf> {
    let target = cache_dir.join(&package.md5);
    if file_md5(&target).await?.as_deref() == Some(package.md5.as_str()) {
        tracing::debug!(
            "File already exists for {}. Skipping download",
            package.name
        );
        on_bytes(package.packed_size as i64);
        return Ok(target);
    }

    let url = format!("{base_url}/{version_guid}-{}", package.name);
    let mut last_err = None;
    for attempt in 1..=ATTEMPTS {
        match download_once(client, &url, package, &target, on_bytes).await {
            Ok(()) => return Ok(target),
            Err(err) => {
                tracing::warn!(
                    "Downloading {} (attempt {attempt}/{ATTEMPTS}): {err}",
                    package.name
                );
                last_err = Some(err);
                if attempt < ATTEMPTS {
                    tokio::time::sleep(Duration::from_secs(u64::from(attempt) * 2)).await;
                }
            }
        }
    }
    Err(last_err.expect("at least one attempt"))
}

async fn download_once(
    client: &reqwest::Client,
    url: &str,
    package: &Package,
    target: &Path,
    on_bytes: &(dyn Fn(i64) + Send + Sync),
) -> Result<()> {
    let http = |source| Error::Http {
        url: url.to_owned(),
        source,
    };
    tracing::info!("Downloading file {url}");
    let response = client
        .get(url)
        .send()
        .await
        .and_then(|r| r.error_for_status())
        .map_err(http)?;

    let partial = target.with_extension("part");
    let mut received = 0i64;
    let result = async {
        let mut file = tokio::fs::File::create(&partial).await.at(&partial)?;
        let mut hasher = Md5::new();
        let mut stream = response.bytes_stream();
        while let Some(chunk) = stream.next().await {
            let chunk = chunk.map_err(http)?;
            hasher.update(&chunk);
            file.write_all(&chunk).await.at(&partial)?;
            received += chunk.len() as i64;
            on_bytes(chunk.len() as i64);
        }
        file.flush().await.at(&partial)?;
        drop(file);

        let actual = hex::encode(hasher.finalize());
        if actual != package.md5 {
            return Err(Error::ChecksumMismatch {
                package: package.name.clone(),
                expected: package.md5.clone(),
                actual,
            });
        }
        tokio::fs::rename(&partial, target).await.at(target)
    }
    .await;

    if result.is_err() {
        let _ = tokio::fs::remove_file(&partial).await;
        // Take back the progress reported for the failed copy before a retry.
        on_bytes(-received);
    }
    result
}

/// MD5 of a file, or `None` if it does not exist.
pub async fn file_md5(path: &Path) -> Result<Option<String>> {
    let path = path.to_owned();
    tokio::task::spawn_blocking(move || {
        let mut file = match std::fs::File::open(&path) {
            Ok(f) => f,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(e).at(&path),
        };
        let mut hasher = Md5::new();
        let mut buf = vec![0u8; 1 << 16];
        loop {
            let n = std::io::Read::read(&mut file, &mut buf).at(&path)?;
            if n == 0 {
                break;
            }
            hasher.update(&buf[..n]);
        }
        Ok(Some(hex::encode(hasher.finalize())))
    })
    .await?
}
