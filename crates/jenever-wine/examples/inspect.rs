//! Prints what the crate can see in a prefix, without changing it.
//!
//! `cargo run -p jenever-wine --example inspect -- <prefix> [wine]`

use jenever_wine::{KnownFolder, Prefix, WineRuntime};

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args_os().skip(1);
    let root = args.next().ok_or("usage: inspect <prefix> [wine]")?;
    let runtime = match args.next() {
        Some(wine) => WineRuntime::from_path(wine)?,
        None => WineRuntime::system()?,
    };
    println!(
        "wine:        {} ({})",
        runtime.wine().display(),
        runtime.version().await?
    );
    println!("wineserver:  {}", runtime.wineserver().display());

    let prefix = Prefix::new(root, runtime);
    println!("running:     {}", prefix.is_running());

    let started = std::time::Instant::now();
    let snap = prefix.snapshot()?;
    println!("loaded in:   {:?}", started.elapsed());
    println!("arch:        {:?}", snap.arch());
    println!("user:        {:?}", snap.user());
    println!(
        "windows:     {:?}",
        snap.windows_version().map(|v| v.to_string())
    );

    println!("\ndrives:");
    for drive in snap.drives() {
        println!("  {}: -> {}", drive.letter, drive.target.display());
    }

    println!("\nknown folders:");
    for folder in [
        KnownFolder::Profile,
        KnownFolder::LocalAppData,
        KnownFolder::RoamingAppData,
        KnownFolder::Documents,
        KnownFolder::Desktop,
        KnownFolder::Programs,
        KnownFolder::ProgramFiles,
        KnownFolder::ProgramFilesX86,
        KnownFolder::Temp,
    ] {
        let path = snap.known_folder(folder);
        println!(
            "  {folder:?}: {:?}",
            path.as_deref().map(|p| p.display().to_string())
        );
    }

    println!("\ndll overrides:");
    for (dll, mode) in snap.dll_overrides() {
        println!("  {dll} = {mode:?}");
    }

    println!("\ninstalled programs:");
    for p in snap.installed_programs() {
        println!(
            "  {} {} [{:?}, {}]",
            p.name,
            p.version.as_deref().unwrap_or(""),
            p.scope,
            p.id
        );
        if let Some(dir) = &p.install_location {
            println!("      location: {}", dir.display());
        }
        if let Some(icon) = &p.icon {
            println!("      icon:     {}", icon.display());
        }
    }

    println!("\nshortcuts:");
    for s in snap.shortcuts() {
        println!(
            "  {} -> {:?} {}",
            s.name,
            s.target_windows,
            s.arguments.as_deref().unwrap_or("")
        );
    }

    println!("\nenvironment:");
    for (name, value) in snap.environment().iter() {
        println!("  {name}={value}");
    }
    Ok(())
}
