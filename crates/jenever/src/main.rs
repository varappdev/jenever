//! Jenever: runs Roblox Studio on Linux under Wine.
//!
//! ```text
//! jenever                 open the manager
//! jenever run [ARGS…]     update and start Studio, showing a small progress
//!                         window; ARGS are roblox-studio: links or files
//! ```

mod config;
mod desktop;
mod gin;
mod jobs;
mod launcher;
mod ui;

use std::ffi::OsString;

use tracing_subscriber::EnvFilter;

use ui::{App, Mode};

const USAGE: &str = "\
Usage: jenever [run [LINK-OR-FILE…]]

  jenever          Open Jenever to set up and manage Roblox Studio
  jenever run …    Start Roblox Studio, updating it first; passes roblox-studio:
                   links and place files on to Studio

Set RUST_LOG=debug for more output.";

fn main() -> iced::Result {
    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("warn,jenever=info")),
        )
        .with_writer(std::io::stderr)
        .init();

    let mut args = std::env::args_os().skip(1);
    let mode = match args.next() {
        None => Mode::Manager,
        Some(cmd) if cmd == "run" => Mode::Launch(args.collect::<Vec<OsString>>()),
        Some(cmd) if cmd == "-h" || cmd == "--help" => {
            println!("{USAGE}");
            return Ok(());
        }
        Some(other) => {
            eprintln!("jenever: unknown command {}\n\n{USAGE}", other.to_string_lossy());
            std::process::exit(2);
        }
    };

    let size = match mode {
        Mode::Manager => iced::Size::new(1000.0, 720.0),
        Mode::Launch(_) => iced::Size::new(440.0, 200.0),
    };
    iced::application(move || App::new(mode.clone()), App::update, App::view)
        .title(App::title)
        .subscription(App::subscription)
        .theme(|_: &App| None::<iced::Theme>)
        .window_size(size)
        .run()
}
