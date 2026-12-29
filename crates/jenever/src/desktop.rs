//! Desktop integration: menu entries, and the handler for the
//! `roblox-studio:` and `roblox-studio-auth:` links that the website and
//! Studio's sign-in open in the Linux browser. Studio's entry wears the
//! icon taken out of the installed `RobloxStudioBeta.exe`.
//!
//! A Flatpak cannot write menu entries, so its package brings both entries
//! and registering does nothing there.

use std::path::{Path, PathBuf};

use crate::config::{Dirs, write_atomic};
use crate::error::{Error, IoContext, Result};
use crate::flatpak;

pub const STUDIO_ENTRY: &str = "jenever-studio.desktop";
pub const SCHEMES: [&str; 2] = [
    "x-scheme-handler/roblox-studio",
    "x-scheme-handler/roblox-studio-auth",
];

/// Whether the entries came with the package rather than from Jenever.
pub fn is_packaged() -> bool {
    flatpak::app_id().is_some()
}

fn applications() -> PathBuf {
    Dirs::get().data_home.join("applications")
}

/// Studio's icon, as taken from its executable.
fn icon_path() -> PathBuf {
    Dirs::get().data.join("roblox-studio.png")
}

/// Takes Studio's icon out of `exe` and keeps it for the menu entry.
/// Returns whether the kept icon changed.
fn install_icon(exe: &Path) -> Result<bool> {
    let png = jenever_wine::icon::extract_png(exe)?;
    let path = icon_path();
    if std::fs::read(&path).is_ok_and(|old| old == png) {
        return Ok(false);
    }
    write_atomic(&path, &png)?;
    Ok(true)
}

/// Quotes a path for an `Exec=` line.
fn exec_quote(path: &std::path::Path) -> String {
    let s = path.to_string_lossy();
    let mut out = String::from("\"");
    for c in s.chars() {
        if matches!(c, '"' | '`' | '$' | '\\') {
            out.push('\\');
        }
        out.push(c);
    }
    out.push('"');
    // `%` is a field code in Exec lines.
    out.replace('%', "%%")
}

/// Writes Studio's menu entry, with Studio's icon when it has been taken
/// out of the executable.
fn write_entry() -> Result<()> {
    let exe = std::env::current_exe().map_err(Error::CurrentExe)?;
    let exe = exec_quote(&exe);
    let icon = icon_path();
    // An Icon= value is a plain string, not an Exec= argument: only
    // backslashes and line breaks need escaping.
    let icon = if icon.is_file() {
        let path = icon.to_string_lossy();
        format!("Icon={}\n", path.replace('\\', "\\\\").replace('\n', "\\n"))
    } else {
        String::new()
    };

    let studio = format!(
        "[Desktop Entry]\n\
         Type=Application\n\
         Name=Roblox Studio\n\
         Comment=Roblox Studio under Wine, started by Jenever\n\
         Exec={exe} run %u\n\
         Categories=Development;Game;\n\
         MimeType={};\n\
         StartupWMClass=robloxstudiobeta.exe\n\
         {icon}\
         Terminal=false\n",
        SCHEMES.join(";"),
    );
    write_atomic(&applications().join(STUDIO_ENTRY), studio.as_bytes())
}

/// Writes Studio's menu entry and makes Jenever the default handler for
/// Studio's links. Jenever's own entry is left to whatever installed it.
/// With `studio_exe`, the entry gets Studio's own icon.
pub async fn register(studio_exe: Option<&Path>) -> Result<()> {
    if is_packaged() {
        return Ok(());
    }
    if let Some(exe) = studio_exe
        && let Err(e) = install_icon(exe)
    {
        // The entry works without it.
        tracing::warn!("Studio's icon: {e:#}");
    }
    write_entry()?;
    let dir = applications();

    let status = tokio::process::Command::new("xdg-mime")
        .arg("default")
        .arg(STUDIO_ENTRY)
        .args(SCHEMES)
        .status()
        .await
        .map_err(Error::XdgMime)?;
    if !status.success() {
        return Err(Error::Failed {
            command: "xdg-mime default",
            status,
        });
    }
    // Optional: only some desktops need the cache.
    let _ = tokio::process::Command::new("update-desktop-database")
        .arg(&dir)
        .status()
        .await;
    Ok(())
}

/// Gives an existing menu entry the icon of the Studio at `studio_exe`,
/// after an update changed it or for an entry written before it was
/// known. Does nothing when Studio's entry is not there.
pub async fn refresh_icon(studio_exe: &Path) -> Result<()> {
    let dir = applications();
    let Ok(entry) = std::fs::read_to_string(dir.join(STUDIO_ENTRY)) else {
        return Ok(());
    };
    let changed = install_icon(studio_exe)?;
    if changed || !entry.lines().any(|l| l.starts_with("Icon=")) {
        write_entry()?;
        let _ = tokio::process::Command::new("update-desktop-database")
            .arg(&dir)
            .status()
            .await;
    }
    Ok(())
}

/// Removes Studio's menu entry and its icon. The link handler goes with
/// it.
pub async fn unregister() -> Result<()> {
    let dir = applications();
    for path in [dir.join(STUDIO_ENTRY), icon_path()] {
        match tokio::fs::remove_file(&path).await {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e).at(path),
            _ => {}
        }
    }
    let _ = tokio::process::Command::new("update-desktop-database")
        .arg(&dir)
        .status()
        .await;
    Ok(())
}

/// Whether Jenever's entry exists and handles `roblox-studio-auth:` links,
/// which sign-in needs.
pub async fn is_registered() -> bool {
    if is_packaged() {
        return true;
    }
    if !applications().join(STUDIO_ENTRY).is_file() {
        return false;
    }
    let Ok(out) = tokio::process::Command::new("xdg-mime")
        .args(["query", "default", SCHEMES[1]])
        .stderr(std::process::Stdio::null())
        .output()
        .await
    else {
        return false;
    };
    String::from_utf8_lossy(&out.stdout).trim() == STUDIO_ENTRY
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quotes_exec_paths() {
        assert_eq!(
            exec_quote(std::path::Path::new("/opt/my apps/je$ver%")),
            r#""/opt/my apps/je\$ver%%""#
        );
    }
}
