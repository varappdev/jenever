//! Installs Roblox Studio into a Wine prefix.
//!
//! ```sh
//! cargo run --example install -- <prefix> [wine-binary] [channel]
//! ```

use std::sync::atomic::{AtomicU64, Ordering};

use jenever_installer::{Installer, Progress, WinePrefix};

#[tokio::main]
async fn main() {
    let mut args = std::env::args().skip(1);
    let Some(root) = args.next() else {
        eprintln!("usage: install <prefix> [wine-binary] [channel]");
        std::process::exit(2);
    };
    let mut prefix = WinePrefix::new(root);
    if let Some(wine) = args.next() {
        prefix = prefix.with_wine(wine);
    }
    let mut installer = Installer::new(prefix);
    if let Some(channel) = args.next() {
        installer = installer.channel(channel);
    }

    let last_percent = AtomicU64::new(u64::MAX);
    let result = installer
        .install(move |progress| match progress {
            Progress::Downloading { done, total } => {
                let percent = done * 100 / total.max(1);
                if percent % 10 == 0 && last_percent.swap(percent, Ordering::Relaxed) != percent {
                    println!("downloaded {percent}% of {} MB", total / 1_000_000);
                }
            }
            Progress::Extracted { .. } => {}
            other => println!("{other:?}"),
        })
        .await;

    match result {
        Ok(installation) => println!("installed to {}", installation.studio_exe().display()),
        Err(err) => {
            eprintln!("error: {err}");
            std::process::exit(1);
        }
    }
}
