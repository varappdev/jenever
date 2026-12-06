//! Jenever: runs Roblox Studio on Linux under Wine.
//!
//! ```text
//! jenever                 open the manager
//! jenever run [ARGS…]     update and start Studio, showing a small progress
//!                         window; ARGS are roblox-studio: links or files
//! jenever setup|update|stop
//!                         the manager's main jobs, without a window
//! jenever mcp             Studio's MCP server on stdin/stdout, for AI clients
//! jenever mcp add CLIENT  add that command to an AI client's settings
//! ```

mod catalog;
mod config;
mod desktop;
mod dxvk;
mod error;
mod fflags;
mod gin;
mod gpu;
mod jobs;
mod launcher;
mod mcp;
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
    /// Set everything up without a window: Gin, the prefix, Studio,
    /// WebView2 and the link handler.
    Setup,
    /// Download the newest Roblox Studio.
    Update,
    /// Stop every Windows program in the prefix, Studio included.
    Stop,
    /// Roblox Studio's MCP server, for AI clients.
    ///
    /// With no subcommand, runs the server on stdin and stdout; this is the
    /// command AI clients start. Studio must have "Enable Studio as MCP
    /// server" turned on (Assistant > ... > Manage MCP Servers).
    Mcp {
        #[command(subcommand)]
        action: Option<McpCommand>,
        /// Log the server's traffic to stderr.
        #[arg(short, long)]
        verbose: bool,
    },
}

#[derive(Subcommand)]
enum McpCommand {
    /// Add `jenever mcp` to an AI client's user settings.
    Add {
        #[arg(value_enum)]
        client: mcp::Client,
    },
    /// Print settings for any other MCP client.
    Config,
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
    let size = match mode {
        Mode::Manager => iced::Size::new(1000.0, 720.0),
        Mode::Launch(_) => iced::Size::new(440.0, 200.0),
    };
    iced::application(move || App::new(mode.clone()), App::update, App::view)
        .title(App::title)
        .subscription(App::subscription)
        .theme(|_: &App| None::<iced::Theme>)
        .window_size(size)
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
                Event::StudioStarted | Event::StudioExited(_) => {}
            }
        }
        Ok(())
    })
}

fn run_mcp(action: Option<McpCommand>, verbose: bool) -> Result<()> {
    match action {
        None => match mcp::serve(&Config::load()?, verbose)? {},
        Some(McpCommand::Add { client }) => {
            runtime()?.block_on(client.add())?;
            eprintln!(
                "Added {} to {client}. Restart {client} to use it.",
                mcp::SERVER_NAME
            );
            Ok(())
        }
        Some(McpCommand::Config) => {
            println!(
                "Command: {}\n\nFor clients configured with JSON:\n{}",
                mcp::command_line(),
                mcp::json_snippet()
            );
            Ok(())
        }
    }
}
