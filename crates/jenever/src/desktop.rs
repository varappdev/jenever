//! Desktop integration: menu entries, and the handler for the
//! `roblox-studio:` and `roblox-studio-auth:` links that the website and
//! Studio's sign-in open in the Linux browser.

use std::path::PathBuf;

use crate::config::{Dirs, write_atomic};
use crate::error::{Error, IoContext, Result};

pub const STUDIO_ENTRY: &str = "jenever-studio.desktop";
pub const APP_ENTRY: &str = "jenever.desktop";
pub const SCHEMES: [&str; 2] = [
    "x-scheme-handler/roblox-studio",
    "x-scheme-handler/roblox-studio-auth",
];

fn applications() -> PathBuf {
    Dirs::get().data_home.join("applications")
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

/// Writes both menu entries and makes Jenever the default handler for
/// Studio's links.
pub async fn register() -> Result<()> {
    let exe = std::env::current_exe().map_err(Error::CurrentExe)?;
    let exe = exec_quote(&exe);
    let dir = applications();

    let studio = format!(
        "[Desktop Entry]\n\
         Type=Application\n\
         Name=Roblox Studio\n\
         Comment=Roblox Studio under Wine, started by Jenever\n\
         Exec={exe} run %u\n\
         Categories=Development;Game;\n\
         MimeType={};\n\
         StartupWMClass=robloxstudiobeta.exe\n\
         Terminal=false\n",
        SCHEMES.join(";"),
    );
    let app = format!(
        "[Desktop Entry]\n\
         Type=Application\n\
         Name=Jenever\n\
         Comment=Manage Roblox Studio's Wine prefix\n\
         Exec={exe}\n\
         Categories=Development;Settings;\n\
         Terminal=false\n"
    );
    write_atomic(&dir.join(STUDIO_ENTRY), studio.as_bytes())?;
    write_atomic(&dir.join(APP_ENTRY), app.as_bytes())?;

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

/// Removes the menu entries. The link handler goes with them.
pub async fn unregister() -> Result<()> {
    let dir = applications();
    for entry in [STUDIO_ENTRY, APP_ENTRY] {
        let path = dir.join(entry);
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
