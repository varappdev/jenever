//! The iced interface: one prefix, Studio in it, and Wine's tools.
//!
//! Two modes share the same state:
//! - the manager, the full window with Overview, Tools and Settings;
//! - the launch splash, a small window `jenever run` opens to show updates
//!   while Studio starts, which closes once Studio is running.

mod flags;
mod style;
mod view;

pub use style::{ARCHIVO as FONT, theme};

use std::ffi::OsString;
use std::path::PathBuf;
use std::time::Duration;

use iced::task::Handle;
use iced::widget::text_editor;
use iced::{Subscription, Task};

use crate::config::{Config, Dirs, WineChoice};
use crate::gin::{self, Release};
use crate::jobs::{self, Event, Job};
use crate::launcher::{self, Tool};
use crate::mcp::{self, Client, Server};
use crate::{debug, desktop, dxvk, flatpak, fonts};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Page {
    Overview,
    Tools,
    Mcp,
    FastFlags,
    Settings,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Mode {
    Manager,
    /// Started by `jenever run`; holds Studio's arguments.
    Launch(Vec<OsString>),
}

/// What the overview shows, read from disk.
#[derive(Debug, Clone, Default)]
pub struct Status {
    /// The Wine build, or why there is none.
    pub wine: Option<Result<String, String>>,
    pub wine_version: Option<String>,
    pub prefix_ready: bool,
    pub prefix_running: bool,
    /// The deployment folder name (`version-…`).
    pub studio: Option<String>,
    pub studio_dir: Option<PathBuf>,
    pub webview2: bool,
    /// The DXVK version in the prefix.
    pub dxvk: Option<String>,
    /// Whether Microsoft's fonts are in the prefix.
    pub fonts: bool,
    pub handler: bool,
    pub gin_installed: Vec<String>,
    /// Whether the installed Studio has `StudioMCP.exe`.
    pub mcp_server: bool,
    pub mcp_clients: Vec<ClientStatus>,
    /// The DPI matching the desktop's scale, for the chosen Wine driver.
    pub system_dpi: Option<u32>,
}

/// An AI client, as the MCP page shows it.
#[derive(Debug, Clone, Copy)]
pub struct ClientStatus {
    pub client: Client,
    pub available: bool,
    /// Whether it has Studio's server and Jenever's.
    pub added_studio: bool,
    pub added_jenever: bool,
}

impl ClientStatus {
    pub fn added(&self, server: Server) -> bool {
        match server {
            Server::Studio => self.added_studio,
            Server::Jenever => self.added_jenever,
        }
    }
}

pub struct RunningJob {
    pub job: Job,
    pub step: String,
    pub fraction: Option<f32>,
    pub detail: String,
    handle: Handle,
}

/// Text fields that are edited before they are applied.
#[derive(Debug, Clone, Default)]
pub struct Drafts {
    pub custom_wine: String,
    pub prefix: String,
    pub channel: String,
    pub launch_command: String,
}

pub struct App {
    pub mode: Mode,
    pub page: Page,
    pub config: Config,
    pub drafts: Drafts,
    pub status: Status,
    pub job: Option<RunningJob>,
    pub error: Option<String>,
    pub notice: Option<String>,
    /// The newest Gin release: not asked yet, being asked, or the answer.
    pub gin_latest: Option<Result<Option<Release>, String>>,
    pub studio_running: bool,
    pub confirm_delete: bool,
    /// The desktop's colour scheme: dark, light, or not known (yet).
    pub system_dark: Option<bool>,
    /// `jenever run`'s arguments, held until the colour scheme is known.
    pending_launch: Option<Vec<OsString>>,
    /// AI clients an MCP server is being added to.
    pub mcp_adding: Vec<(Client, Server)>,
    /// The environment variables being edited, one `NAME=value` a line.
    pub env_editor: text_editor::Content,
    pub env_error: Option<String>,
    /// The fast flags page.
    pub flags: flags::Flags,
}

#[derive(Debug, Clone)]
pub enum Message {
    Navigate(Page),
    SystemTheme(iced::theme::Mode),
    MatchSystemTheme(bool),
    StatusLoaded(Box<Status>),
    Tick,
    GinLatest(Result<Option<Release>, String>),
    CheckGin,

    Start(Job),
    Cancel,
    Job(Event),
    DismissError,
    DismissNotice,

    Launch,
    RunTool(Tool),
    RunFile,
    FilePicked(Option<PathBuf>),
    OpenFolder(PathBuf),
    OpenUrl(&'static str),
    Copy(String),
    McpAdd(Client, Server),
    McpAdded(Client, Server, Result<(), String>),
    /// Opens winedbg in a Wine console, attached to Studio if `true`.
    OpenDebugger(bool),
    StudioPid(Result<u32, String>),
    Flags(flags::FlagMessage),

    // Settings
    WineKind(WineKind),
    GinVersion(String),
    CustomWineInput(String),
    BrowseWine,
    WinePicked(Option<PathBuf>),
    ApplyCustomWine,
    PrefixInput(String),
    BrowsePrefix,
    PrefixPicked(Option<PathBuf>),
    ApplyPrefix,
    ChannelInput(String),
    ApplyChannel,
    LaunchCommandInput(String),
    ApplyLaunchCommand,
    EnvAction(text_editor::Action),
    ApplyEnv,
    UpdateOnLaunch(bool),
    Wayland(bool),
    Dxvk(bool),
    DedicatedGpu(bool),
    CustomScale(bool),
    Scale(f32),
    ApplyDisplay,
    AskDelete(bool),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WineKind {
    Gin,
    Custom,
    System,
}

impl WineKind {
    /// The kinds to choose from. A Flatpak has no system Wine.
    pub fn all() -> &'static [WineKind] {
        const ALL: [WineKind; 3] = [WineKind::Gin, WineKind::Custom, WineKind::System];
        if flatpak::app_id().is_some() {
            &ALL[..2]
        } else {
            &ALL
        }
    }

    pub fn of(choice: &WineChoice) -> Self {
        match choice {
            WineChoice::Gin { .. } => WineKind::Gin,
            WineChoice::Custom { .. } => WineKind::Custom,
            WineChoice::System => WineKind::System,
        }
    }
}

impl std::fmt::Display for WineKind {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            WineKind::Gin => "Gin (downloaded by Jenever)",
            WineKind::Custom => "Another Wine build",
            WineKind::System => "System Wine",
        })
    }
}

impl App {
    pub fn new(mode: Mode) -> (Self, Task<Message>) {
        let (config, error) = match Config::load() {
            Ok(c) => (c, None),
            Err(e) => (
                Config::default(),
                Some(format!("{e:#}; using the defaults")),
            ),
        };
        let (flags, flags_error) = flags::Flags::load();
        let error = error.or(flags_error);
        let drafts = Drafts {
            custom_wine: match &config.wine {
                WineChoice::Custom { path } => path.display().to_string(),
                _ => String::new(),
            },
            prefix: config.prefix.display().to_string(),
            channel: config.channel.clone(),
            launch_command: config.launch_command.clone(),
        };
        let env_editor = text_editor::Content::with_text(&debug::format_env(&config.env));
        let mut app = App {
            mode: mode.clone(),
            page: Page::Overview,
            config,
            drafts,
            status: Status::default(),
            job: None,
            error,
            notice: None,
            gin_latest: None,
            studio_running: false,
            confirm_delete: false,
            system_dark: None,
            pending_launch: None,
            mcp_adding: Vec::new(),
            env_editor,
            env_error: None,
            flags,
        };
        // In launch mode, Studio starts once the colour scheme is known,
        // so the prefix gets the right theme first.
        let first = match mode {
            Mode::Launch(args) => {
                app.pending_launch = Some(args);
                Task::none()
            }
            Mode::Manager => app.check_gin(),
        };
        let theme = iced::system::theme().map(Message::SystemTheme);
        let refresh = app.refresh();
        (app, Task::batch([refresh, theme, first]))
    }

    pub fn title(&self) -> String {
        match &self.mode {
            Mode::Launch(_) => "Roblox Studio".into(),
            Mode::Manager => "Jenever".into(),
        }
    }

    pub fn subscription(&self) -> Subscription<Message> {
        Subscription::batch([
            iced::time::every(Duration::from_secs(3)).map(|_| Message::Tick),
            iced::system::theme_changes().map(Message::SystemTheme),
        ])
    }

    fn refresh(&self) -> Task<Message> {
        let config = self.config.clone();
        Task::perform(load_status(config), |s| Message::StatusLoaded(Box::new(s)))
    }

    fn check_gin(&mut self) -> Task<Message> {
        Task::perform(
            async {
                gin::latest(&gin::client())
                    .await
                    .map_err(|e| format!("{e:#}"))
            },
            Message::GinLatest,
        )
    }

    fn save(&mut self) {
        if let Err(e) = self.config.save() {
            self.error = Some(format!("Could not save settings: {e:#}"));
        }
    }

    fn start(&mut self, job: Job) -> Task<Message> {
        if self.job.is_some() {
            return Task::none();
        }
        self.error = None;
        self.notice = None;
        let (task, handle) = Task::run(
            jobs::run(job.clone(), self.config.clone(), self.system_dark),
            Message::Job,
        )
        .abortable();
        self.job = Some(RunningJob {
            step: job.title().into(),
            job,
            fraction: None,
            detail: String::new(),
            handle,
        });
        task
    }

    pub fn update(&mut self, message: Message) -> Task<Message> {
        match message {
            Message::Navigate(page) => {
                self.page = page;
                self.confirm_delete = false;
                Task::none()
            }
            Message::SystemTheme(mode) => {
                self.system_dark = match mode {
                    iced::theme::Mode::Dark => Some(true),
                    iced::theme::Mode::Light => Some(false),
                    iced::theme::Mode::None => None,
                };
                match self.pending_launch.take() {
                    Some(args) => self.start(Job::Prepare {
                        launch: Some(args),
                        register: false,
                    }),
                    None => Task::none(),
                }
            }
            Message::MatchSystemTheme(on) => {
                self.config.match_system_theme = on;
                self.save();
                Task::none()
            }
            Message::StatusLoaded(status) => {
                self.status = *status;
                self.flags.adopt_studio(self.status.studio_dir.as_deref());
                self.flags_status_changed()
            }
            Message::Tick => {
                // Cheap: one socket connect. The rest is refreshed after jobs.
                if let Ok(prefix) = launcher::prefix(&self.config) {
                    self.status.prefix_running = prefix.is_running();
                }
                Task::none()
            }
            Message::CheckGin => {
                self.gin_latest = None;
                self.check_gin()
            }
            Message::GinLatest(result) => {
                self.gin_latest = Some(result);
                Task::none()
            }

            Message::Start(job) => self.start(job),
            Message::Cancel => {
                if let Some(job) = self.job.take() {
                    job.handle.abort();
                    self.notice = Some(format!("{} was cancelled.", job.job.title()));
                }
                if matches!(self.mode, Mode::Launch(_)) {
                    return iced::exit();
                }
                self.refresh()
            }
            Message::Job(event) => self.on_job_event(event),
            Message::DismissError => {
                self.error = None;
                Task::none()
            }
            Message::DismissNotice => {
                self.notice = None;
                Task::none()
            }

            Message::Launch => self.start(Job::Prepare {
                launch: Some(Vec::new()),
                register: false,
            }),
            Message::RunTool(tool) => {
                match launcher::prefix(&self.config).and_then(|p| launcher::run_tool(&p, tool)) {
                    Ok(()) => self.notice = Some(format!("Started {}.", tool.name())),
                    Err(e) => self.error = Some(format!("{e:#}")),
                }
                Task::none()
            }
            Message::RunFile => {
                let start = self.config.prefix.join("drive_c");
                Task::perform(
                    async move {
                        rfd::AsyncFileDialog::new()
                            .set_title("Run a program in the prefix")
                            .add_filter("Windows programs", &["exe", "msi", "bat", "lnk"])
                            .add_filter("All files", &["*"])
                            .set_directory(start)
                            .pick_file()
                            .await
                            .map(|f| f.path().to_owned())
                    },
                    Message::FilePicked,
                )
            }
            Message::FilePicked(Some(file)) => {
                match launcher::prefix(&self.config).and_then(|p| launcher::run_file(&p, &file)) {
                    Ok(()) => {
                        self.notice = Some(format!(
                            "Started {}.",
                            file.file_name().unwrap_or_default().to_string_lossy()
                        ))
                    }
                    Err(e) => self.error = Some(format!("{e:#}")),
                }
                Task::none()
            }
            Message::FilePicked(None) => Task::none(),
            Message::OpenUrl(url) => {
                if let Err(e) = open::that_detached(url) {
                    self.error = Some(format!("Could not open {url}: {e}"));
                }
                Task::none()
            }
            Message::Copy(text) => {
                self.notice = Some("Copied to the clipboard.".into());
                iced::clipboard::write(text)
            }
            Message::McpAdd(client, server) => {
                if self.mcp_adding.contains(&(client, server)) {
                    return Task::none();
                }
                self.mcp_adding.push((client, server));
                Task::perform(
                    async move { client.add(server).await.map_err(|e| format!("{e:#}")) },
                    move |result| Message::McpAdded(client, server, result),
                )
            }
            Message::McpAdded(client, server, result) => {
                self.mcp_adding.retain(|c| *c != (client, server));
                let what = match server {
                    Server::Studio => "Roblox Studio",
                    Server::Jenever => "Jenever",
                };
                match result {
                    Ok(()) => {
                        self.error = None;
                        self.notice = Some(format!(
                            "Added {what} to {client}. Restart {client} to use it."
                        ));
                    }
                    Err(e) => self.error = Some(format!("Could not add it to {client}: {e}")),
                }
                self.refresh()
            }
            Message::Flags(message) => self.update_flags(message),
            Message::OpenDebugger(false) => {
                match launcher::prefix(&self.config).and_then(|p| debug::winedbg_console(&p, None))
                {
                    Ok(()) => self.notice = Some("Started winedbg.".into()),
                    Err(e) => self.error = Some(format!("{e:#}")),
                }
                Task::none()
            }
            Message::OpenDebugger(true) => {
                let config = self.config.clone();
                Task::perform(
                    async move {
                        let prefix = launcher::prefix(&config).map_err(|e| format!("{e:#}"))?;
                        if !prefix.is_running() {
                            return Err("Roblox Studio is not running.".into());
                        }
                        debug::find_process(&prefix, None)
                            .await
                            .map(|p| p.pid)
                            .map_err(|e| format!("{e:#}"))
                    },
                    Message::StudioPid,
                )
            }
            Message::StudioPid(Ok(pid)) => {
                match launcher::prefix(&self.config)
                    .and_then(|p| debug::winedbg_console(&p, Some(pid)))
                {
                    Ok(()) => {
                        self.notice = Some(format!(
                            "Attached winedbg to Studio (process {pid:#x}). Studio is paused \
                             until you type `cont`; `bt all` shows every thread's stack, and \
                             `detach` lets go. Closing winedbg while attached ends Studio."
                        ))
                    }
                    Err(e) => self.error = Some(format!("{e:#}")),
                }
                Task::none()
            }
            Message::StudioPid(Err(e)) => {
                self.error = Some(format!("Could not attach the debugger: {e}"));
                Task::none()
            }
            Message::OpenFolder(dir) => {
                let _ = std::fs::create_dir_all(&dir);
                if let Err(e) = open::that_detached(&dir) {
                    self.error = Some(format!("Could not open {}: {e}", dir.display()));
                }
                Task::none()
            }

            Message::WineKind(kind) => {
                if WineKind::of(&self.config.wine) == kind {
                    return Task::none();
                }
                match kind {
                    WineKind::Gin => {
                        self.config.wine = WineChoice::Gin {
                            version: self.status.gin_installed.last().cloned(),
                        }
                    }
                    WineKind::System => self.config.wine = WineChoice::System,
                    WineKind::Custom => {
                        // Show the path field straight away, even before a
                        // path is given or when the remembered one is wrong.
                        let path = PathBuf::from(expand_tilde(self.drafts.custom_wine.trim()));
                        self.config.wine = WineChoice::Custom { path };
                        if self.drafts.custom_wine.trim().is_empty() {
                            return Task::none();
                        }
                        return self.update(Message::ApplyCustomWine);
                    }
                }
                self.save();
                self.refresh()
            }
            Message::GinVersion(version) => {
                self.config.wine = WineChoice::Gin {
                    version: Some(version),
                };
                self.save();
                self.refresh()
            }
            Message::CustomWineInput(s) => {
                self.drafts.custom_wine = s;
                Task::none()
            }
            Message::BrowseWine => Task::perform(
                async {
                    rfd::AsyncFileDialog::new()
                        .set_title("Choose a Wine build folder")
                        .pick_folder()
                        .await
                        .map(|f| f.path().to_owned())
                },
                Message::WinePicked,
            ),
            Message::WinePicked(Some(path)) => {
                self.drafts.custom_wine = path.display().to_string();
                self.update(Message::ApplyCustomWine)
            }
            Message::WinePicked(None) => Task::none(),
            Message::ApplyCustomWine => {
                let path = PathBuf::from(expand_tilde(self.drafts.custom_wine.trim()));
                // Kept even when it is wrong, so the path field stays on
                // screen to be corrected; the error says what is missing.
                let check = jenever_wine::WineRuntime::from_path(&path);
                self.config.wine = WineChoice::Custom { path };
                self.save();
                match check {
                    Ok(_) => {
                        self.error = None;
                        self.notice = Some("Wine build changed.".into());
                    }
                    Err(e) => {
                        self.notice = None;
                        self.error = Some(format!(
                            "{e}. Choose the build folder (with wine and server/wineserver), \
                             an install's root (with bin/), or the wine binary."
                        ));
                    }
                }
                self.refresh()
            }
            Message::PrefixInput(s) => {
                self.drafts.prefix = s;
                Task::none()
            }
            Message::BrowsePrefix => Task::perform(
                async {
                    rfd::AsyncFileDialog::new()
                        .set_title("Choose the prefix folder")
                        .pick_folder()
                        .await
                        .map(|f| f.path().to_owned())
                },
                Message::PrefixPicked,
            ),
            Message::PrefixPicked(Some(path)) => {
                self.drafts.prefix = path.display().to_string();
                self.update(Message::ApplyPrefix)
            }
            Message::PrefixPicked(None) => Task::none(),
            Message::ApplyPrefix => {
                let path = PathBuf::from(expand_tilde(self.drafts.prefix.trim()));
                if !path.is_absolute() {
                    self.error = Some("The prefix needs an absolute path.".into());
                    return Task::none();
                }
                self.config.prefix = path;
                self.drafts.prefix = self.config.prefix.display().to_string();
                self.save();
                self.notice =
                    Some("Prefix location changed. The old prefix was left where it was.".into());
                self.refresh()
            }
            Message::ChannelInput(s) => {
                self.drafts.channel = s;
                Task::none()
            }
            Message::ApplyChannel => {
                let channel = self.drafts.channel.trim();
                self.config.channel = if channel.is_empty() {
                    "production".into()
                } else {
                    channel.into()
                };
                self.drafts.channel = self.config.channel.clone();
                self.save();
                self.notice = Some(format!(
                    "Channel set to {}. Update Studio to switch builds.",
                    self.config.channel
                ));
                Task::none()
            }
            Message::LaunchCommandInput(s) => {
                self.drafts.launch_command = s;
                Task::none()
            }
            Message::ApplyLaunchCommand => {
                let command = self.drafts.launch_command.trim().to_owned();
                if let Err(e) = debug::wrap(&command, tokio::process::Command::new("wine")) {
                    self.error = Some(format!("{e:#}"));
                    return Task::none();
                }
                self.config.launch_command = command;
                self.drafts.launch_command = self.config.launch_command.clone();
                self.save();
                self.notice = Some(if self.config.launch_command.is_empty() {
                    "Studio starts with Wine directly.".into()
                } else {
                    "Launch command saved; it applies the next time Studio starts.".into()
                });
                Task::none()
            }
            Message::EnvAction(action) => {
                if action.is_edit() {
                    self.env_error = None;
                }
                self.env_editor.perform(action);
                Task::none()
            }
            Message::ApplyEnv => {
                match debug::parse_env(&self.env_editor.text()) {
                    Ok(env) => {
                        self.config.env = env;
                        self.env_editor =
                            text_editor::Content::with_text(&debug::format_env(&self.config.env));
                        self.env_error = None;
                        self.save();
                        self.notice = Some(
                            "Environment saved; it applies to Wine commands started from now on."
                                .into(),
                        );
                    }
                    Err(e) => self.env_error = Some(format!("{e:#}")),
                }
                Task::none()
            }
            Message::UpdateOnLaunch(on) => {
                self.config.update_on_launch = on;
                self.save();
                Task::none()
            }
            Message::Wayland(on) => {
                self.config.wayland = on;
                self.save();
                // The desktop's DPI is read differently for each driver.
                Task::batch([self.apply_display(), self.refresh()])
            }
            Message::Dxvk(on) => {
                self.config.dxvk = on;
                self.save();
                if self.status.prefix_ready {
                    self.start(Job::ApplyDxvk)
                } else {
                    Task::none()
                }
            }
            Message::DedicatedGpu(on) => {
                // Read when Wine starts; nothing in the prefix changes.
                self.config.dedicated_gpu = on;
                self.save();
                Task::none()
            }
            Message::CustomScale(on) => {
                // Start from the desktop's scale, in the slider's steps.
                let system = self
                    .status
                    .system_dpi
                    .map_or(1.0, |dpi| (dpi as f32 / 96.0 * 4.0).round() / 4.0);
                self.config.scale = on.then_some(system.clamp(1.0, 3.0));
                self.save();
                self.apply_display()
            }
            Message::Scale(scale) => {
                self.config.scale = Some((scale * 4.0).round() / 4.0);
                Task::none()
            }
            Message::ApplyDisplay => {
                self.save();
                self.apply_display()
            }
            Message::AskDelete(ask) => {
                self.confirm_delete = ask;
                Task::none()
            }
        }
    }

    /// Writes the display settings into an existing prefix right away.
    fn apply_display(&mut self) -> Task<Message> {
        if self.status.prefix_ready {
            self.start(Job::ConfigurePrefix)
        } else {
            Task::none()
        }
    }

    fn on_job_event(&mut self, event: Event) -> Task<Message> {
        match event {
            Event::Step(step) => {
                if let Some(job) = &mut self.job {
                    job.step = step;
                    job.fraction = None;
                    job.detail.clear();
                }
                Task::none()
            }
            Event::Progress(fraction, detail) => {
                if let Some(job) = &mut self.job {
                    job.fraction = fraction;
                    job.detail = detail;
                }
                Task::none()
            }
            Event::GinInstalled(name) => {
                self.config.wine = WineChoice::Gin {
                    version: Some(name),
                };
                self.save();
                Task::none()
            }
            Event::StudioStarted(_) => {
                self.studio_running = true;
                if matches!(self.mode, Mode::Launch(_)) {
                    // Studio carries on without us.
                    return iced::exit();
                }
                Task::none()
            }
            Event::StudioExited(code) => {
                self.studio_running = false;
                if let Some(code) = code.filter(|c| *c != 0) {
                    self.notice = Some(format!(
                        "Roblox Studio exited with code {code}. Its log is in {}.",
                        Dirs::get().logs().display()
                    ));
                }
                Task::none()
            }
            Event::Finished(result) => {
                let job = self.job.take();
                match result {
                    Ok(()) => {
                        self.confirm_delete = false;
                        if let Some(job) = job {
                            self.notice = match job.job {
                                Job::Prepare { launch: None, .. } => {
                                    Some("Roblox Studio is ready.".into())
                                }
                                Job::Prepare { .. } => None,
                                Job::UpdateStudio => Some("Roblox Studio is up to date.".into()),
                                Job::InstallGin(r) => {
                                    Some(format!("{} is installed and in use.", r.tag))
                                }
                                Job::InstallWebView2 => Some("WebView2 is installed.".into()),
                                Job::InstallFonts => Some(
                                    "The fonts are installed. Programs already open in the \
                                     prefix see them once everything in it is closed."
                                        .into(),
                                ),
                                Job::UpdateDxvk => Some("DXVK is up to date.".into()),
                                Job::ApplyDxvk => Some(
                                    if self.config.dxvk {
                                        "DXVK is on. It takes effect the next time Studio starts."
                                    } else {
                                        "DXVK is off; Studio will use Wine's wined3d."
                                    }
                                    .into(),
                                ),
                                Job::RepairPrefix => Some("The prefix was updated.".into()),
                                Job::DeletePrefix => Some("The prefix was deleted.".into()),
                                _ => None,
                            };
                        }
                    }
                    Err(e) => self.error = Some(e),
                }
                self.refresh()
            }
        }
    }
}

fn expand_tilde(s: &str) -> String {
    match (s.strip_prefix('~'), std::env::var("HOME")) {
        (Some(rest), Ok(home)) if rest.is_empty() || rest.starts_with('/') => home + rest,
        _ => s.to_owned(),
    }
}

async fn load_status(config: Config) -> Status {
    let gin_installed = gin::installed();
    let (wine, prefix) = match launcher::prefix(&config) {
        Ok(p) => (Ok(p.runtime().wine().display().to_string()), Some(p)),
        Err(e) => (Err(format!("{e:#}")), None),
    };
    let wine_version = match &prefix {
        Some(p) => p.runtime().version().await.ok(),
        None => None,
    };
    let handler = desktop::is_registered().await;
    let system_dpi = launcher::system_dpi(config.wayland).await;
    let mcp_clients = tokio::task::spawn_blocking(|| {
        Client::ALL
            .into_iter()
            .map(|client| ClientStatus {
                client,
                available: client.is_available(),
                added_studio: client.is_added(Server::Studio),
                added_jenever: client.is_added(Server::Jenever),
            })
            .collect()
    })
    .await
    .unwrap_or_default();
    let mut status = Status {
        wine: Some(wine),
        wine_version,
        handler,
        gin_installed,
        mcp_clients,
        system_dpi,
        ..Status::default()
    };
    if let Some(prefix) = prefix {
        let config = config.clone();
        let disk = tokio::task::spawn_blocking(move || {
            let dir = launcher::current_deployment(&config, &prefix);
            (
                prefix.is_initialised(),
                prefix.is_running(),
                launcher::webview2_installed(&prefix),
                dxvk::installed(&prefix),
                fonts::installed(&prefix),
                dir,
            )
        })
        .await;
        if let Ok((ready, running, webview2, dxvk, fonts, dir)) = disk {
            status.fonts = fonts;
            status.dxvk = dxvk;
            status.prefix_ready = ready;
            status.prefix_running = running;
            status.webview2 = webview2;
            status.studio = dir
                .as_ref()
                .and_then(|d| d.file_name())
                .map(|n| n.to_string_lossy().into_owned());
            status.mcp_server = dir
                .as_ref()
                .is_some_and(|d| d.join(mcp::STUDIO_MCP_EXE).is_file());
            status.studio_dir = dir;
        }
    }
    status
}
