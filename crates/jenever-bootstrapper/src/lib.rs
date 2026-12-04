//! Bootstraps Roblox Studio in a Wine prefix: puts the current build in
//! place the way the official `RobloxStudioInstaller.exe` does, without
//! running it.
//!
//! The steps, in the official bootstrapper's order:
//!
//! 1. Ask `clientsettingscdn.roblox.com/v2/client-version/WindowsStudio64`
//!    for the current build (a channel first, falling back to production).
//! 2. Fetch `{guid}-rbxPkgManifest.txt` from `setup.rbxcdn.com` and download
//!    every package to `%LOCALAPPDATA%\Roblox\Downloads\roblox-studio\{md5}`,
//!    checking each MD5.
//! 3. Unpack each package into `%LOCALAPPDATA%\Roblox\Versions\{guid}` using
//!    the installer's package-to-folder table ([`manifest::PACKAGE_DESTINATIONS`]).
//! 4. Copy `RobloxStudioInstaller.exe` (listed in
//!    `{guid}-rbxInstallerPkgManifest.txt`) into the folder; the registry's
//!    uninstall entry points at it.
//! 5. Write `AppSettings.xml`.
//! 6. Register the `roblox-studio` and `roblox-studio-auth` URL protocols,
//!    `.rbxl`/`.rbxlx` files and the uninstall entry ([`registry`]).
//! 7. Remove older Studio versions.
//!
//! Unlike the official bootstrapper, this never runs the WebView2 runtime
//! setup. The setup is still unpacked; [`Deployment::webview2_setup`] gives
//! its path, for the launcher to run when it wants to. Shortcuts are not
//! created either; the Linux launcher provides its own.
//!
//! ```no_run
//! # async fn run() -> jenever_bootstrapper::Result<()> {
//! use jenever_bootstrapper::Bootstrapper;
//! use jenever_wine::{Prefix, WineRuntime};
//!
//! let wine = WineRuntime::from_path("/home/me/gin/build")?;
//! let prefix = Prefix::new("/home/me/.local/share/jenever/prefix", wine);
//! let deployment = Bootstrapper::new(prefix.clone())
//!     .bootstrap(|progress| println!("{progress:?}"))
//!     .await?;
//! deployment.command(&prefix).spawn().ok();
//! # Ok(()) }
//! ```

pub mod download;
mod error;
pub mod extract;
pub mod manifest;
pub mod registry;
pub mod version;

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicI64, AtomicUsize, Ordering};

use futures::{StreamExt, TryStreamExt};

use error::IoContext;
pub use error::{Error, Result};
pub use jenever_wine::{self, Prefix};
use jenever_wine::{CreateOptions, KnownFolder};
pub use manifest::{Manifest, Package};
pub use version::{ClientVersion, ResolvedVersion};

/// Default CDN host for packages.
pub const CDN_HOST: &str = "https://setup.rbxcdn.com";

/// Website host written to `AppSettings.xml` and the registry.
pub const BASE_HOST: &str = "www.roblox.com";

/// Studio's executable inside the deployment folder.
pub const STUDIO_EXE: &str = "RobloxStudioBeta.exe";

/// The official installer's executable, copied into the deployment folder;
/// the uninstall entry runs it.
pub const INSTALLER_EXE: &str = "RobloxStudioInstaller.exe";

const APP_SETTINGS: &str = "AppSettings.xml";

/// The WebView2 runtime setup, relative to the deployment folder.
pub const WEBVIEW2_SETUP: &str = "WebView2RuntimeInstaller/MicrosoftEdgeWebview2Setup.exe";

/// A step of bootstrapping, reported to the progress callback.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Progress {
    ResolvingVersion,
    Resolved(ResolvedVersion),
    /// The build is already in place; files are not downloaded again.
    UpToDate,
    FetchingManifest,
    /// Bytes downloaded so far of the total, across all packages.
    Downloading {
        done: u64,
        total: u64,
    },
    /// A package has been unpacked.
    Extracted {
        package: String,
        done: usize,
        total: usize,
    },
    Registering,
    RemovingOldVersions,
    Done,
}

/// A Studio build that is ready to run.
#[derive(Debug, Clone)]
pub struct Deployment {
    pub version: ResolvedVersion,
    /// `…/AppData/Local/Roblox/Versions/{guid}` on the Unix side.
    pub dir: PathBuf,
}

impl Deployment {
    /// Path to `RobloxStudioBeta.exe`.
    pub fn studio_exe(&self) -> PathBuf {
        self.dir.join(STUDIO_EXE)
    }

    /// The bundled Microsoft Edge WebView2 runtime setup, which Studio needs
    /// for sign-in and some panels. Run it with `/silent /install`. `None`
    /// if this build does not ship it.
    pub fn webview2_setup(&self) -> Option<PathBuf> {
        Some(self.dir.join(WEBVIEW2_SETUP)).filter(|p| p.is_file())
    }

    /// A command that starts Studio in `prefix`. Add arguments such as a
    /// `roblox-studio:` URL or a place file before spawning it.
    pub fn command(&self, prefix: &Prefix) -> tokio::process::Command {
        prefix.launch(self.studio_exe())
    }
}

/// Bootstraps Roblox Studio in a Wine prefix: puts the newest build in
/// place, or repairs the registration of one that already is.
#[derive(Debug, Clone)]
pub struct Bootstrapper {
    prefix: Prefix,
    client: reqwest::Client,
    channel: String,
    cdn_host: String,
    concurrency: usize,
    with_installer_exe: bool,
    remove_old_versions: bool,
    force: bool,
}

impl Bootstrapper {
    pub fn new(prefix: Prefix) -> Self {
        let client = reqwest::Client::builder()
            .user_agent(concat!("jenever-bootstrapper/", env!("CARGO_PKG_VERSION")))
            .build()
            .expect("TLS backend is available");
        Self {
            prefix,
            client,
            channel: version::PRODUCTION_CHANNEL.to_owned(),
            cdn_host: CDN_HOST.to_owned(),
            concurrency: 6,
            with_installer_exe: true,
            remove_old_versions: true,
            force: false,
        }
    }

    /// Uses your own HTTP client.
    pub fn with_client(mut self, client: reqwest::Client) -> Self {
        self.client = client;
        self
    }

    /// Uses a deployment channel. Production is the default.
    pub fn channel(mut self, channel: impl Into<String>) -> Self {
        self.channel = channel.into();
        self
    }

    /// Downloads packages from another CDN host.
    pub fn cdn_host(mut self, host: impl Into<String>) -> Self {
        self.cdn_host = host.into();
        self
    }

    /// How many packages are downloaded at once (at least 1).
    pub fn concurrency(mut self, n: usize) -> Self {
        self.concurrency = n.max(1);
        self
    }

    /// Whether to copy `RobloxStudioInstaller.exe` into the deployment and
    /// add the uninstall entry. On by default, as on Windows.
    pub fn with_installer_exe(mut self, yes: bool) -> Self {
        self.with_installer_exe = yes;
        self
    }

    /// Whether to delete older Studio versions afterwards. On by default.
    pub fn remove_old_versions(mut self, yes: bool) -> Self {
        self.remove_old_versions = yes;
        self
    }

    /// Downloads and unpacks again even if this build is already in place.
    pub fn force(mut self, yes: bool) -> Self {
        self.force = yes;
        self
    }

    pub fn prefix(&self) -> &Prefix {
        &self.prefix
    }

    /// `%LOCALAPPDATA%\Roblox` in the prefix, read from its registry.
    pub fn roblox_dir(&self) -> Result<PathBuf> {
        let local = self
            .prefix
            .snapshot()?
            .known_folder(KnownFolder::LocalAppData)
            .ok_or_else(|| Error::NoLocalAppData(self.prefix.root().to_owned()))?;
        Ok(local.join("Roblox"))
    }

    /// The newest build available, without bootstrapping it.
    pub async fn latest(&self) -> Result<ResolvedVersion> {
        version::resolve(&self.client, &self.channel).await
    }

    /// Whether the folder holds a complete deployment. `AppSettings.xml` is
    /// written last, so it marks completion.
    pub fn is_complete(dir: &Path) -> bool {
        dir.join(STUDIO_EXE).is_file() && dir.join(APP_SETTINGS).is_file()
    }

    /// Puts the newest build in place, or only registers it again if it
    /// already is. `on_progress` may be called from several tasks.
    pub async fn bootstrap<F>(&self, on_progress: F) -> Result<Deployment>
    where
        F: Fn(Progress) + Send + Sync + 'static,
    {
        let on_progress: Arc<dyn Fn(Progress) + Send + Sync> = Arc::new(on_progress);
        self.prefix.create(&CreateOptions::default()).await?;

        on_progress(Progress::ResolvingVersion);
        let resolved = self.latest().await?;
        tracing::info!(
            "Current version: {} and version GUID: {}",
            resolved.version.version,
            resolved.version.client_version_upload
        );
        on_progress(Progress::Resolved(resolved.clone()));

        let guid = resolved.version.client_version_upload.clone();
        let roblox = self.roblox_dir()?;
        let versions = roblox.join("Versions");
        let dir = versions.join(&guid);
        let cache = roblox.join("Downloads").join("roblox-studio");
        tokio::fs::create_dir_all(&cache).await.at(&cache)?;
        tokio::fs::create_dir_all(&dir).await.at(&dir)?;
        let base = resolved.cdn_base(&self.cdn_host);

        if !self.force && Self::is_complete(&dir) {
            on_progress(Progress::UpToDate);
        } else {
            // Start from a clean folder so files left by an interrupted
            // attempt do not linger.
            tokio::fs::remove_dir_all(&dir).await.at(&dir)?;
            tokio::fs::create_dir_all(&dir).await.at(&dir)?;

            on_progress(Progress::FetchingManifest);
            let manifest = self
                .fetch_manifest(&format!("{base}/{guid}-rbxPkgManifest.txt"))
                .await?;
            let packages: Vec<(Package, &'static str)> = manifest
                .packages
                .into_iter()
                .filter_map(|p| match p.destination() {
                    Some(dest) => Some((p, dest)),
                    None => {
                        tracing::warn!("Unknown package {}, skipping it", p.name);
                        None
                    }
                })
                .collect();
            self.download_and_extract(&base, &guid, &packages, &cache, &dir, &on_progress)
                .await?;

            if self.with_installer_exe {
                self.fetch_installer_exe(&base, &guid, &cache, &dir).await?;
            }
            write_app_settings(&dir).await?;
        }

        on_progress(Progress::Registering);
        self.register(&guid, &dir).await?;

        if self.remove_old_versions {
            on_progress(Progress::RemovingOldVersions);
            remove_old_versions(&versions, &guid).await;
        }

        on_progress(Progress::Done);
        Ok(Deployment {
            version: resolved,
            dir,
        })
    }

    async fn fetch_manifest(&self, url: &str) -> Result<Manifest> {
        tracing::info!("Manifest URL: {url}");
        let http = |source| Error::Http {
            url: url.to_owned(),
            source,
        };
        let text = self
            .client
            .get(url)
            .send()
            .await
            .and_then(|r| r.error_for_status())
            .map_err(http)?
            .text()
            .await
            .map_err(http)?;
        Manifest::parse(&text)
    }

    async fn download_and_extract(
        &self,
        base: &str,
        guid: &str,
        packages: &[(Package, &'static str)],
        cache: &Path,
        dir: &Path,
        on_progress: &Arc<dyn Fn(Progress) + Send + Sync>,
    ) -> Result<()> {
        let total_bytes: u64 = packages.iter().map(|(p, _)| p.packed_size).sum();
        let downloaded = Arc::new(AtomicI64::new(0));
        let extracted = Arc::new(AtomicUsize::new(0));
        let count = packages.len();
        on_progress(Progress::Downloading {
            done: 0,
            total: total_bytes,
        });

        // Indices, not `&(Package, _)` items: a closure taking a borrowed
        // item makes the future fail rustc's `Send` check in callers that
        // need it, such as a GUI.
        futures::stream::iter(0..packages.len())
            .map(|i| {
                let (package, dest) = &packages[i];
                let downloaded = downloaded.clone();
                let extracted = extracted.clone();
                let on_progress = on_progress.clone();
                async move {
                    let report = {
                        let on_progress = on_progress.clone();
                        move |delta: i64| {
                            let now = downloaded.fetch_add(delta, Ordering::Relaxed) + delta;
                            on_progress(Progress::Downloading {
                                done: now.max(0) as u64,
                                total: total_bytes,
                            });
                        }
                    };
                    let archive =
                        download::fetch_package(&self.client, base, guid, package, cache, &report)
                            .await?;

                    let target = dir.join(dest);
                    tracing::info!("Unpack path: {} = {}", package.name, target.display());
                    let name = package.name.clone();
                    tokio::task::spawn_blocking(move || extract::extract(&name, &archive, &target))
                        .await??;

                    let done = extracted.fetch_add(1, Ordering::Relaxed) + 1;
                    on_progress(Progress::Extracted {
                        package: package.name.clone(),
                        done,
                        total: count,
                    });
                    Ok::<_, Error>(())
                }
            })
            .buffer_unordered(self.concurrency)
            .try_collect::<()>()
            .await
    }

    /// Downloads the installer listed in `rbxInstallerPkgManifest.txt` and
    /// copies it into the deployment folder.
    async fn fetch_installer_exe(
        &self,
        base: &str,
        guid: &str,
        cache: &Path,
        dir: &Path,
    ) -> Result<()> {
        let manifest = self
            .fetch_manifest(&format!("{base}/{guid}-rbxInstallerPkgManifest.txt"))
            .await?;
        for package in &manifest.packages {
            // Only a bare file name may be copied into the deployment folder.
            if package.name.contains(['/', '\\']) || package.name.starts_with('.') {
                return Err(Error::UnsafeArchivePath {
                    package: "rbxInstallerPkgManifest.txt".into(),
                    entry: package.name.clone(),
                });
            }
            let cached =
                download::fetch_package(&self.client, base, guid, package, cache, &|_| {}).await?;
            let target = dir.join(&package.name);
            tokio::fs::copy(&cached, &target).await.at(&target)?;
        }
        Ok(())
    }

    /// Writes the registry keys for the deployment in `dir`. Done by
    /// [`bootstrap`](Self::bootstrap); call it alone to repair them.
    pub async fn register(&self, guid: &str, dir: &Path) -> Result<()> {
        let snapshot = self.prefix.snapshot()?;
        let win = |p: &Path| snapshot.to_windows(p);
        let installer = dir.join(INSTALLER_EXE);
        let installer_win = installer.is_file().then(|| win(&installer)).transpose()?;
        let user = snapshot
            .user()
            .ok_or_else(|| Error::NoLocalAppData(self.prefix.root().to_owned()))?;
        let reg = registry::studio_keys(&registry::RegistryTarget {
            version_guid: guid,
            deployment_dir: &win(dir)?,
            studio_exe: &win(&dir.join(STUDIO_EXE))?,
            installer_exe: installer_win.as_deref(),
            user,
            install_date: &registry::today(),
            base_host: BASE_HOST,
        });
        self.prefix.import_registry(&reg).await?;
        Ok(())
    }

    /// The newest complete deployment in the prefix, if any.
    pub fn current_deployment(&self) -> Result<Option<PathBuf>> {
        let versions = self.roblox_dir()?.join("Versions");
        let Ok(entries) = std::fs::read_dir(&versions) else {
            return Ok(None);
        };
        Ok(entries
            .flatten()
            .map(|e| e.path())
            .filter(|p| Self::is_complete(p))
            .max_by_key(|p| p.metadata().and_then(|m| m.modified()).ok()))
    }
}

async fn write_app_settings(dir: &Path) -> Result<()> {
    let path = dir.join(APP_SETTINGS);
    let text = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<Settings>\n\t<ContentFolder>content</ContentFolder>\n\t<BaseUrl>http://{BASE_HOST}</BaseUrl>\n</Settings>\n"
    );
    tokio::fs::write(&path, text).await.at(&path)
}

/// Removes other Studio versions. Folders without `RobloxStudioBeta.exe`
/// (for example Roblox Player deployments) are left alone. Failures are logged.
async fn remove_old_versions(versions: &Path, keep: &str) {
    let Ok(mut entries) = tokio::fs::read_dir(versions).await else {
        return;
    };
    while let Ok(Some(entry)) = entries.next_entry().await {
        let path = entry.path();
        let name = entry.file_name();
        if name == keep || !name.to_string_lossy().starts_with("version-") {
            continue;
        }
        if !path.join(STUDIO_EXE).is_file() {
            continue;
        }
        tracing::info!("Removing old deployment {}", path.display());
        if let Err(err) = tokio::fs::remove_dir_all(&path).await {
            tracing::warn!("Failed to remove old files in {}: {err}", path.display());
        }
    }
}
