//! Bootstraps Roblox Studio in a Wine prefix.
//!
//! ```sh
//! cargo run --example bootstrap -- <prefix> [wine] [channel]
//! ```

use std::sync::atomic::{AtomicU64, Ordering};

use jenever_bootstrapper::{Bootstrapper, Prefix, Progress};
use jenever_wine::WineRuntime;

#[tokio::main]
async fn main() {
    let mut args = std::env::args().skip(1);
    let Some(root) = args.next() else {
        eprintln!("usage: bootstrap <prefix> [wine] [channel]");
        std::process::exit(2);
    };
    // A wine binary, an installed build, Proton, or a build tree.
    let wine = match args.next() {
        Some(wine) => WineRuntime::from_path(wine),
        None => WineRuntime::system(),
    };
    let wine = wine.unwrap_or_else(|err| {
        eprintln!("error: {err}");
        std::process::exit(1);
    });
    let prefix = Prefix::new(root, wine);
    let mut bootstrapper = Bootstrapper::new(prefix);
    if let Some(channel) = args.next() {
        bootstrapper = bootstrapper.channel(channel);
    }

    let last_percent = AtomicU64::new(u64::MAX);
    let result = bootstrapper
        .bootstrap(move |progress| match progress {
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
        Ok(deployment) => {
            println!("ready: {}", deployment.studio_exe().display());
            if let Some(setup) = deployment.webview2_setup() {
                println!("WebView2 setup (not run): {}", setup.display());
            }
        }
        Err(err) => {
            eprintln!("error: {err}");
            std::process::exit(1);
        }
    }
}
