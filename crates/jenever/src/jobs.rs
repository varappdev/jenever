//! Long-running work (downloads, setup, launching Studio) as streams of
//! events the UI can show.

use std::ffi::OsString;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use futures::channel::mpsc;
use futures::{Stream, StreamExt};
use jenever_bootstrapper::Progress;

use crate::config::{Config, WineChoice};
use crate::error::{Error, Result};
use crate::{desktop, dxvk, fflags, fonts, gin, launcher};

#[derive(Debug, Clone)]
pub enum Job {
    /// Everything Studio needs: Gin, the prefix, fonts, Studio, WebView2 and,
    /// with `register`, the link handler. Then starts Studio with `launch`.
    Prepare {
        launch: Option<Vec<OsString>>,
        register: bool,
    },
    /// Downloads the newest Studio even if Studio would start without it.
    UpdateStudio,
    InstallGin(gin::Release),
    InstallWebView2,
    /// Puts Microsoft's common fonts in the prefix.
    InstallFonts,
    /// Downloads the newest DXVK and puts it in the prefix.
    UpdateDxvk,
    /// Puts DXVK in the prefix or takes it out, as the settings say.
    ApplyDxvk,
    /// Applies the display settings to the prefix.
    ConfigurePrefix,
    /// Stops the prefix and runs `wineboot --update`.
    RepairPrefix,
    DeletePrefix,
    RegisterHandler,
    UnregisterHandler,
    StopPrefix,
}

impl Job {
    pub fn title(&self) -> &'static str {
        match self {
            Job::Prepare {
                launch: Some(_), ..
            } => "Starting Roblox Studio",
            Job::Prepare { launch: None, .. } => "Setting up",
            Job::UpdateStudio => "Updating Roblox Studio",
            Job::InstallGin(_) => "Downloading Gin",
            Job::InstallWebView2 => "Installing WebView2",
            Job::InstallFonts => "Installing Microsoft's fonts",
            Job::UpdateDxvk => "Updating DXVK",
            Job::ApplyDxvk => "Changing the Direct3D setting",
            Job::ConfigurePrefix => "Applying display settings",
            Job::RepairPrefix => "Repairing the prefix",
            Job::DeletePrefix => "Deleting the prefix",
            Job::RegisterHandler => "Registering desktop entries",
            Job::UnregisterHandler => "Removing desktop entries",
            Job::StopPrefix => "Stopping Wine",
        }
    }
}

#[derive(Debug, Clone)]
pub enum Event {
    /// A new step began.
    Step(String),
    /// Progress through the current step: a fraction, if known, and text.
    Progress(Option<f32>, String),
    /// A Gin build was installed and is now the runtime.
    GinInstalled(String),
    /// Studio was started, with this Linux pid (of the launch command's
    /// program, if there is one); the job is done but its stream stays
    /// open until Studio exits.
    StudioStarted(Option<u32>),
    StudioExited(Option<i32>),
    Finished(Result<(), String>),
}

#[derive(Clone)]
struct Reporter(mpsc::UnboundedSender<Event>);

impl Reporter {
    fn send(&self, event: Event) {
        let _ = self.0.unbounded_send(event);
    }
    fn step(&self, text: impl Into<String>) {
        self.send(Event::Step(text.into()));
    }
    fn progress(&self, fraction: Option<f32>, text: impl Into<String>) {
        self.send(Event::Progress(fraction, text.into()));
    }

    /// A bootstrapper progress callback that reports at most every 0.5 %.
    fn studio_progress(&self) -> impl Fn(Progress) + Send + Sync + 'static {
        let this = self.clone();
        let last = Arc::new(AtomicU64::new(u64::MAX));
        move |p| match p {
            Progress::ResolvingVersion => this.progress(None, "Looking for the newest version"),
            Progress::Resolved(v) => this.progress(
                None,
                format!(
                    "Version {} ({})",
                    v.version.version, v.version.client_version_upload
                ),
            ),
            Progress::UpToDate => this.progress(Some(1.0), "Already up to date"),
            Progress::FetchingManifest => this.progress(None, "Reading the package list"),
            Progress::Downloading { done, total } => {
                let step = done * 200 / total.max(1);
                if last.swap(step, Ordering::Relaxed) != step {
                    this.progress(
                        Some(done as f32 / total.max(1) as f32),
                        format!("Downloading: {} of {}", mb(done), mb(total)),
                    );
                }
            }
            Progress::Extracted {
                package,
                done,
                total,
            } => {
                tracing::debug!("unpacked {package}");
                this.progress(
                    None,
                    format!("Downloaded and unpacked {done} of {total} packages"),
                )
            }
            Progress::Registering => this.progress(None, "Registering Studio in the prefix"),
            Progress::RemovingOldVersions => this.progress(None, "Removing older versions"),
            Progress::Done => {}
        }
    }
}

pub fn mb(bytes: u64) -> String {
    format!("{:.0} MB", bytes as f64 / 1_000_000.0)
}

/// Runs a job; its events end with [`Event::Finished`] (and, after
/// launching Studio, [`Event::StudioExited`]). `dark` is the desktop's
/// colour scheme, if known.
pub fn run(job: Job, config: Config, dark: Option<bool>) -> impl Stream<Item = Event> {
    let (tx, rx) = mpsc::unbounded();
    let reporter = Reporter(tx);
    let work = async move {
        let result = execute(job, config, dark, &reporter).await;
        match result {
            Ok(Some(mut child)) => {
                reporter.send(Event::Finished(Ok(())));
                reporter.send(Event::StudioStarted(child.id()));
                let code = child.wait().await.ok().and_then(|s| s.code());
                reporter.send(Event::StudioExited(code));
            }
            Ok(None) => reporter.send(Event::Finished(Ok(()))),
            Err(e) => {
                tracing::error!("{e:#}");
                reporter.send(Event::Finished(Err(format!("{e:#}"))));
            }
        }
    };
    // Every event goes through the channel so they keep their order; the
    // work itself yields nothing.
    futures::stream::select(
        rx,
        futures::stream::once(work).filter_map(|()| async { None }),
    )
}

async fn execute(
    job: Job,
    mut config: Config,
    dark: Option<bool>,
    r: &Reporter,
) -> Result<Option<tokio::process::Child>> {
    match job {
        Job::Prepare { launch, register } => prepare(&mut config, launch, register, dark, r).await,
        Job::UpdateStudio => {
            let prefix = launcher::prefix(&config)?;
            r.step("Updating Roblox Studio");
            launcher::configure_prefix(&config, &prefix).await?;
            let deployment = launcher::bootstrap(&config, &prefix, r.studio_progress()).await?;
            // A new version goes into a new folder, without the flags.
            fflags::sync(&deployment.dir)?;
            Ok(None)
        }
        Job::InstallGin(release) => {
            install_gin(&release, r).await?;
            Ok(None)
        }
        Job::InstallWebView2 => {
            let prefix = launcher::prefix(&config)?;
            let dir =
                launcher::current_deployment(&config, &prefix).ok_or(Error::WebView2NeedsStudio)?;
            r.step("Installing WebView2");
            r.progress(None, "Running Microsoft's setup; this takes a minute");
            launcher::install_webview2(&prefix, &dir).await?;
            Ok(None)
        }
        Job::InstallFonts => {
            let prefix = launcher::prefix(&config)?;
            install_fonts(&prefix, r).await?;
            Ok(None)
        }
        Job::UpdateDxvk => {
            let prefix = launcher::prefix(&config)?;
            r.step("Finding the newest DXVK");
            let release = dxvk::latest(&gin::client()).await?;
            download_dxvk(&release, r).await?;
            r.step(format!("Installing DXVK {}", release.version));
            dxvk::install(&prefix, &release.version).await?;
            Ok(None)
        }
        Job::ApplyDxvk => {
            let prefix = launcher::prefix(&config)?;
            sync_dxvk(&config, &prefix, r).await?;
            Ok(None)
        }
        Job::ConfigurePrefix => {
            let prefix = launcher::prefix(&config)?;
            r.step("Applying display settings");
            launcher::configure_prefix(&config, &prefix).await?;
            Ok(None)
        }
        Job::RepairPrefix => {
            let prefix = launcher::prefix(&config)?;
            r.step("Stopping Wine");
            prefix.kill().await?;
            r.step("Updating the prefix (wineboot)");
            launcher::configure_prefix(&config, &prefix).await?;
            prefix.update().await?;
            Ok(None)
        }
        Job::DeletePrefix => {
            r.step("Deleting the prefix");
            launcher::delete_prefix(&config).await?;
            Ok(None)
        }
        Job::RegisterHandler => {
            let exe = launcher::prefix(&config)
                .ok()
                .and_then(|prefix| launcher::current_deployment(&config, &prefix))
                .map(|dir| dir.join(jenever_bootstrapper::STUDIO_EXE));
            desktop::register(exe.as_deref()).await?;
            Ok(None)
        }
        Job::UnregisterHandler => {
            desktop::unregister().await?;
            Ok(None)
        }
        Job::StopPrefix => {
            let prefix = launcher::prefix(&config)?;
            r.step("Stopping everything running in the prefix");
            prefix.kill().await?;
            Ok(None)
        }
    }
}

async fn install_gin(release: &gin::Release, r: &Reporter) -> Result<String> {
    r.step(format!("Downloading {}", release.tag));
    let last = AtomicU64::new(u64::MAX);
    let name = gin::install(&gin::client(), release, |done, total| {
        let step = done * 200 / total.max(1);
        if last.swap(step, Ordering::Relaxed) != step {
            r.progress(
                Some(done as f32 / total.max(1) as f32),
                format!("{} of {}", mb(done), mb(total)),
            );
        }
    })
    .await?;
    r.send(Event::GinInstalled(name.clone()));
    Ok(name)
}

async fn download_dxvk(release: &dxvk::Release, r: &Reporter) -> Result<()> {
    r.step(format!("Downloading DXVK {}", release.version));
    let last = AtomicU64::new(u64::MAX);
    dxvk::download(&gin::client(), release, |done, total| {
        let step = done * 200 / total.max(1);
        if last.swap(step, Ordering::Relaxed) != step {
            r.progress(
                Some(done as f32 / total.max(1) as f32),
                format!("{} of {}", mb(done), mb(total)),
            );
        }
    })
    .await
}

/// Downloads Microsoft's fonts, unless they are here already, and puts them
/// in the prefix. Those that did download are installed even if others fail.
async fn install_fonts(prefix: &jenever_wine::Prefix, r: &Reporter) -> Result<()> {
    if fonts::installed(prefix) {
        return Ok(());
    }
    r.step("Downloading Microsoft's fonts");
    let last = AtomicU64::new(u64::MAX);
    let downloaded = fonts::download(&gin::client(), |file, files, done, total| {
        let step = done * 200 / total.max(1);
        if last.swap(step, Ordering::Relaxed) != step {
            r.progress(
                (total > 0).then_some(done as f32 / total as f32),
                format!("File {file} of {files}: {}", mb(done)),
            );
        }
    })
    .await;
    r.step("Installing Microsoft's fonts");
    fonts::install(prefix).await?;
    downloaded
}

/// Puts DXVK in the prefix or takes it out, to match the settings. A
/// prefix that already has it keeps its version; the newest download is
/// used, or the newest release when there is none.
async fn sync_dxvk(config: &Config, prefix: &jenever_wine::Prefix, r: &Reporter) -> Result<()> {
    match (config.dxvk, dxvk::installed(prefix)) {
        (true, None) => {
            let version = match dxvk::downloaded().pop() {
                Some(version) => version,
                None => {
                    r.step("Finding the newest DXVK");
                    let release = dxvk::latest(&gin::client()).await?;
                    download_dxvk(&release, r).await?;
                    release.version
                }
            };
            r.step(format!("Installing DXVK {version}"));
            dxvk::install(prefix, &version).await
        }
        (false, Some(_)) => {
            r.step("Removing DXVK");
            dxvk::uninstall(prefix).await
        }
        _ => Ok(()),
    }
}

/// What a fresh install, and each launch, goes through. Steps that are
/// already done are skipped.
async fn prepare(
    config: &mut Config,
    launch: Option<Vec<OsString>>,
    register: bool,
    dark: Option<bool>,
    r: &Reporter,
) -> Result<Option<tokio::process::Child>> {
    if let WineChoice::Gin { version: None } = config.wine {
        r.step("Finding the newest Gin build");
        let release = gin::latest(&gin::client())
            .await?
            .ok_or(Error::NoGinRelease)?;
        let name = install_gin(&release, r).await?;
        config.wine = WineChoice::Gin {
            version: Some(name),
        };
    }

    let prefix = launcher::prefix(config)?;
    let first_time = !prefix.is_initialised();
    r.step(if first_time {
        "Creating the Wine prefix"
    } else {
        "Checking the Wine prefix"
    });
    if first_time || launch.is_none() {
        launcher::configure_prefix(config, &prefix).await?;
    } else if let Err(e) = launcher::apply_dpi(config, &prefix).await {
        // The desktop's scale may have changed since the last launch; not
        // worth failing a launch over.
        tracing::warn!("{e:#}");
    }

    // Not on every launch: a mirror that is down should not hold Studio up.
    // Before anything else starts Wine, which looks for fonts only then.
    if (first_time || launch.is_none())
        && let Err(e) = install_fonts(&prefix, r).await
    {
        // Everything works without them; the overview offers them again.
        tracing::warn!("fonts: {e:#}");
    }

    if let Err(e) = sync_dxvk(config, &prefix, r).await {
        // Studio still runs on wined3d; a launch should not fail over it.
        if launch.is_none() {
            return Err(e);
        }
        tracing::warn!("DXVK: {e:#}");
    }

    let existing = launcher::current_deployment(config, &prefix);
    let check_update = launch.is_none() || config.update_on_launch;
    let dir = match existing {
        Some(dir) if !check_update => dir,
        existing => {
            r.step("Checking for Roblox Studio updates");
            match launcher::bootstrap(config, &prefix, r.studio_progress()).await {
                Ok(deployment) => deployment.dir,
                // Offline, or Roblox's servers are down: start what is there.
                Err(e) => match existing {
                    Some(dir) if launch.is_some() => {
                        tracing::warn!(
                            "could not update Studio, starting the installed one: {e:#}"
                        );
                        dir
                    }
                    _ => return Err(e),
                },
            }
        }
    };

    if !launcher::webview2_installed(&prefix) {
        r.step("Installing WebView2 (needed for signing in)");
        r.progress(None, "Running Microsoft's setup; this takes a minute");
        if let Err(e) = launcher::install_webview2(&prefix, &dir).await {
            // Studio still starts without it; only some panels need it.
            tracing::warn!("WebView2: {e:#}");
            if launch.is_none() {
                return Err(e);
            }
        }
    }

    if let Err(e) = fflags::sync(&dir) {
        // Studio runs without them; a launch should not fail over it.
        if launch.is_none() {
            return Err(e);
        }
        tracing::warn!("fast flags: {e:#}");
    }

    let studio_exe = dir.join(jenever_bootstrapper::STUDIO_EXE);
    if register && !desktop::is_registered().await {
        r.step("Registering roblox-studio: links");
        desktop::register(Some(&studio_exe)).await?;
    } else if let Err(e) = desktop::refresh_icon(&studio_exe).await {
        // The menu entry keeps its old icon, or none.
        tracing::warn!("Studio's icon: {e:#}");
    }

    if let (true, Some(dark)) = (config.match_system_theme, dark) {
        // Not worth failing a launch over.
        if let Err(e) = launcher::apply_theme(&prefix, dark).await {
            tracing::warn!("{e:#}");
        }
    }

    match launch {
        Some(args) => {
            r.step("Starting Roblox Studio");
            Ok(Some(launcher::launch_studio(config, &prefix, &dir, &args)?))
        }
        None => Ok(None),
    }
}
