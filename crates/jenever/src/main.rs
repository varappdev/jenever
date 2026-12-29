//! Jenever: runs Roblox Studio on Linux under Wine.
//!
//! ```text
//! jenever                 open the manager
//! jenever run [ARGS…]     update and start Studio, showing a small progress
//!                         window; ARGS are roblox-studio: links or files
//! jenever setup|update|stop
//!                         the manager's main jobs, without a window
//! jenever mcp             Studio's MCP server on stdin/stdout, for AI clients
//! jenever mcp self        Jenever's own MCP server, to run and debug Studio
//!                         and the Wine build under it
//! jenever mcp add CLIENT [--server self]
//!                         add either command to an AI client's settings
//! ```

mod catalog;
mod config;
mod debug;
mod desktop;
mod dxvk;
mod error;
mod fflags;
mod flatpak;
mod fonts;
mod gin;
mod gpu;
mod jobs;
mod launcher;
mod mcp;
mod mcp_server;
mod scale;
mod ui;

use std::ffi::OsString;
use std::io::{IsTerminal, Write};
use std::process::ExitCode;

use clap::{Parser, Subcommand};
use futures::StreamExt;
use tracing_subscriber::EnvFilter;

use config::{Config, WineChoice};
use error::{Error, Result};
use jobs::{Event, Job};
use ui::{App, Mode};

/// Roblox Studio on Linux, under Wine.
///
/// With no command, opens Jenever's window to set up and manage Studio.
/// Set RUST_LOG=debug for more output.
#[derive(Parser)]
#[command(name = "jenever", version)]
struct Cli {
    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Subcommand)]
enum Command {
    /// Start Roblox Studio, updating it first, with a small progress window.
    Run {
        /// roblox-studio: links and place files to open in Studio.
        #[arg(trailing_var_arg = true, allow_hyphen_values = true)]
        args: Vec<OsString>,
    },
    /// Set everything up without a window: Gin, the prefix, Microsoft's
    /// fonts, Studio, WebView2 and the link handler.
    Setup,
    /// Download the newest Roblox Studio.
    Update,
    /// Stop every Windows program in the prefix, Studio included.
    Stop,
    /// MCP servers for AI clients: Roblox Studio's, and Jenever's own.
    ///
    /// With no subcommand, runs Studio's server on stdin and stdout; this is
    /// the command AI clients start. Studio must have "Enable Studio as MCP
    /// server" turned on (Assistant > ... > Manage MCP Servers).
    Mcp {
        #[command(subcommand)]
        action: Option<McpCommand>,
        /// Log the server's traffic to stderr.
        #[arg(short, long)]
        verbose: bool,
    },
    /// Runs commands for Jenever's other Flatpak sandboxes.
    #[command(name = flatpak::AGENT_COMMAND, hide = true)]
    FlatpakAgent { dir: std::path::PathBuf },
}

#[derive(Subcommand)]
enum McpCommand {
    /// Run Jenever's own MCP server on stdin and stdout: it launches Studio
    /// under any Wine build with extra environment variables or a launch
    /// command, reads logs, lists processes and attaches winedbg.
    #[command(name = "self")]
    Jenever,
    /// Add an MCP server to an AI client's user settings.
    Add {
        #[arg(value_enum)]
        client: mcp::Client,
        /// Which server: Studio's (`jenever mcp`) or Jenever's own
        /// (`jenever mcp self`).
        #[arg(long, value_enum, default_value = "studio")]
        server: mcp::Server,
    },
    /// Print settings for any other MCP client.
    Config {
        #[arg(long, value_enum, default_value = "studio")]
        server: mcp::Server,
    },
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| EnvFilter::new("warn,jenever=info")),
        )
        .with_writer(std::io::stderr)
        .init();

    if !matches!(cli.command, Some(Command::FlatpakAgent { .. })) {
        match flatpak::forward() {
            Ok(Some(code)) => return code.into(),
            Ok(None) => {}
            Err(e) => {
                eprintln!("jenever: reaching the running Jenever sandbox: {e}");
                return ExitCode::FAILURE;
            }
        }
    }

    let result = match cli.command {
        None => gui(Mode::Manager),
        Some(Command::Run { args }) => gui(Mode::Launch(args)),
        Some(Command::Setup) => headless(Job::Prepare {
            launch: None,
            register: true,
        }),
        Some(Command::Update) => headless(Job::UpdateStudio),
        Some(Command::Stop) => headless(Job::StopPrefix),
        Some(Command::Mcp { action, verbose }) => run_mcp(action, verbose),
        Some(Command::FlatpakAgent { dir }) => flatpak::agent(&dir).map_err(Error::FlatpakAgent),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("jenever: {e:#}");
            ExitCode::FAILURE
        }
    }
}

fn gui(mode: Mode) -> Result<()> {
    // Tiling window managers float windows of a fixed size, so the splash
    // stays small there instead of filling a tile.
    let (size, resizable) = match mode {
        Mode::Manager => (iced::Size::new(1000.0, 720.0), true),
        Mode::Launch(_) => (iced::Size::new(440.0, 200.0), false),
    };
    iced::application(move || App::new(mode.clone()), App::update, App::view)
        .title(App::title)
        .subscription(App::subscription)
        .settings(iced::Settings {
            // Controls read below the 15 px row titles they sit beside.
            default_text_size: 14.into(),
            default_font: ui::FONT,
            ..Default::default()
        })
        // The booklet in the desktop's scheme; dark until it is known.
        .theme(|app: &App| ui::theme(app.system_dark != Some(false)))
        .font(include_bytes!("../assets/fonts/Archivo-Regular.ttf").as_slice())
        .font(include_bytes!("../assets/fonts/Archivo-SemiBold.ttf").as_slice())
        .font(include_bytes!("../assets/fonts/Archivo-ExtraBold.ttf").as_slice())
        .font(include_bytes!("../assets/fonts/Archivo-Black.ttf").as_slice())
        .window(iced::window::Settings {
            size,
            resizable,
            // The desktop entry's name, which is how Wayland desktops find
            // the window's icon.
            platform_specific: iced::window::settings::PlatformSpecific {
                application_id: flatpak::app_id().unwrap_or("jenever").into(),
                ..Default::default()
            },
            ..Default::default()
        })
        .run()?;
    Ok(())
}

fn runtime() -> Result<tokio::runtime::Runtime> {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(Error::Runtime)
}

/// Runs a job, reporting its steps on stderr.
fn headless(job: Job) -> Result<()> {
    let mut config = Config::load()?;
    let tty = std::io::stderr().is_terminal();
    runtime()?.block_on(async {
        let mut events = std::pin::pin!(jobs::run(job, config.clone(), None));
        let mut err = std::io::stderr();
        while let Some(event) = events.next().await {
            match event {
                Event::Step(step) => {
                    if tty {
                        eprint!("\r\x1b[K");
                    }
                    eprintln!("{step}…");
                }
                Event::Progress(fraction, detail) if tty => {
                    let percent = fraction.map(|f| format!(" ({:.0} %)", f * 100.0));
                    eprint!("\r\x1b[K  {detail}{}", percent.unwrap_or_default());
                    let _ = err.flush();
                }
                Event::Progress(..) => {}
                Event::GinInstalled(name) => {
                    config.wine = WineChoice::Gin {
                        version: Some(name),
                    };
                    config.save()?;
                }
                Event::Finished(result) => {
                    if tty {
                        eprint!("\r\x1b[K");
                    }
                    return result.map_err(Error::Job);
                }
                Event::StudioStarted(_) | Event::StudioExited(_) => {}
            }
        }
        Ok(())
    })
}

fn run_mcp(action: Option<McpCommand>, verbose: bool) -> Result<()> {
    match action {
        None => match mcp::serve(&Config::load()?, verbose)? {},
        Some(McpCommand::Jenever) => mcp_server::serve(),
        Some(McpCommand::Add { client, server }) => {
            runtime()?.block_on(client.add(server))?;
            eprintln!(
                "Added {} to {client}. Restart {client} to use it.",
                server.name()
            );
            Ok(())
        }
        Some(McpCommand::Config { server }) => {
            println!(
                "Command: {}\n\nFor clients configured with JSON:\n{}",
                mcp::command_line(server),
                mcp::json_snippet(server)
            );
            Ok(())
        }
    }
}
