//! Wine prefix paths, running Wine, and importing registry keys.

use std::ffi::OsStr;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use tokio::process::Command;

use crate::error::{Error, IoContext, Result};

/// A Wine prefix and the Wine build used to run things in it.
#[derive(Debug, Clone)]
pub struct WinePrefix {
    root: PathBuf,
    wine: PathBuf,
    user: Option<String>,
}

impl WinePrefix {
    /// A prefix at `root`, run with `wine` from `PATH`.
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self {
            root: root.into(),
            wine: PathBuf::from("wine"),
            user: None,
        }
    }

    /// Uses a specific Wine binary, such as one built with the gin patches.
    pub fn with_wine(mut self, wine: impl Into<PathBuf>) -> Self {
        self.wine = wine.into();
        self
    }

    /// Sets the Windows user name instead of detecting it.
    pub fn with_user(mut self, user: impl Into<String>) -> Self {
        self.user = Some(user.into());
        self
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn wine(&self) -> &Path {
        &self.wine
    }

    pub fn drive_c(&self) -> PathBuf {
        self.root.join("drive_c")
    }

    /// Creates or updates the prefix with `wineboot -u` if it has no `drive_c`.
    pub async fn ensure_initialised(&self) -> Result<()> {
        if !self.drive_c().is_dir() {
            self.run_wine(["wineboot", "-u"]).await?;
        }
        if !self.drive_c().is_dir() {
            return Err(Error::NotAPrefix(self.root.clone()));
        }
        Ok(())
    }

    /// The Windows user name. Wine names the profile after the Unix user;
    /// otherwise the only profile folder other than `Public` is used.
    pub fn user(&self) -> Result<String> {
        if let Some(user) = &self.user {
            return Ok(user.clone());
        }
        let users = self.drive_c().join("users");
        if let Ok(name) = std::env::var("USER")
            && users.join(&name).is_dir()
        {
            return Ok(name);
        }
        let mut found = std::fs::read_dir(&users)
            .at(&users)?
            .filter_map(|e| e.ok())
            .filter(|e| e.path().is_dir())
            .filter_map(|e| e.file_name().into_string().ok())
            .filter(|n| !n.eq_ignore_ascii_case("public"));
        match (found.next(), found.next()) {
            (Some(name), None) => Ok(name),
            _ => Err(Error::NoWineUser(self.root.clone())),
        }
    }

    /// `%LOCALAPPDATA%` inside the prefix.
    pub fn local_appdata(&self) -> Result<PathBuf> {
        Ok(self
            .drive_c()
            .join("users")
            .join(self.user()?)
            .join("AppData")
            .join("Local"))
    }

    /// The Windows path for a Unix path: `C:\…` inside `drive_c`, otherwise
    /// `Z:\…`, which Wine maps to `/`.
    pub fn windows_path(&self, path: &Path) -> String {
        let (drive, rest) = match path.strip_prefix(self.drive_c()) {
            Ok(rest) => ("C:", rest),
            Err(_) => ("Z:", path.strip_prefix("/").unwrap_or(path)),
        };
        let mut out = String::from(drive);
        for part in rest.components() {
            out.push('\\');
            out.push_str(&part.as_os_str().to_string_lossy());
        }
        if rest.as_os_str().is_empty() {
            out.push('\\');
        }
        out
    }

    /// A `wine` command with `WINEPREFIX` set. Nothing is run yet.
    pub fn command<I, S>(&self, args: I) -> Command
    where
        I: IntoIterator<Item = S>,
        S: AsRef<OsStr>,
    {
        let mut cmd = Command::new(&self.wine);
        cmd.env("WINEPREFIX", &self.root).args(args);
        cmd
    }

    /// Runs `wine <args>` and waits for it, failing on a non-zero exit.
    pub async fn run_wine<I, S>(&self, args: I) -> Result<()>
    where
        I: IntoIterator<Item = S>,
        S: AsRef<OsStr>,
    {
        let args: Vec<_> = args.into_iter().map(|a| a.as_ref().to_owned()).collect();
        let shown = format!(
            "{} {}",
            self.wine.display(),
            args.iter()
                .map(|a| a.to_string_lossy())
                .collect::<Vec<_>>()
                .join(" ")
        );
        let status = self
            .command(&args)
            .env(
                "WINEDEBUG",
                std::env::var_os("WINEDEBUG").unwrap_or("-all".into()),
            )
            .status()
            .await
            .at(&self.wine)?;
        if !status.success() {
            return Err(Error::Wine {
                command: shown,
                status,
            });
        }
        Ok(())
    }

    /// Imports registry keys with `wine reg import`.
    pub async fn import_registry(&self, reg: &RegFile) -> Result<()> {
        let dir = self.drive_c().join("windows").join("temp");
        tokio::fs::create_dir_all(&dir).await.at(&dir)?;
        let file = dir.join(format!("jenever-{}.reg", std::process::id()));
        tokio::fs::write(&file, reg.to_utf16le()).await.at(&file)?;
        let result = self
            .run_wine(["reg", "import", &self.windows_path(&file)])
            .await;
        let _ = tokio::fs::remove_file(&file).await;
        result
    }
}

/// A registry value as written to a `.reg` file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RegValue {
    /// `REG_SZ`
    String(String),
    /// `REG_EXPAND_SZ`
    ExpandString(String),
    /// `REG_DWORD`
    Dword(u32),
}

/// Builds a `.reg` file (`Windows Registry Editor Version 5.00`).
#[derive(Debug, Clone, Default)]
pub struct RegFile {
    text: String,
}

impl RegFile {
    pub fn new() -> Self {
        Self {
            text: "Windows Registry Editor Version 5.00\r\n".into(),
        }
    }

    /// Starts a key, e.g. `HKEY_CURRENT_USER\Software\Classes\roblox-studio`.
    pub fn key(&mut self, path: &str) -> &mut Self {
        let _ = write!(self.text, "\r\n[{path}]\r\n");
        self
    }

    /// Adds a value to the current key. `None` is the key's default value.
    pub fn value(&mut self, name: Option<&str>, value: RegValue) -> &mut Self {
        let name = match name {
            Some(n) => format!("\"{}\"", escape(n)),
            None => "@".into(),
        };
        let data = match value {
            RegValue::String(s) => format!("\"{}\"", escape(&s)),
            RegValue::Dword(d) => format!("dword:{d:08x}"),
            RegValue::ExpandString(s) => {
                let bytes: Vec<String> = s
                    .encode_utf16()
                    .chain([0])
                    .flat_map(u16::to_le_bytes)
                    .map(|b| format!("{b:02x}"))
                    .collect();
                format!("hex(2):{}", bytes.join(","))
            }
        };
        let _ = write!(self.text, "{name}={data}\r\n");
        self
    }

    pub fn as_str(&self) -> &str {
        &self.text
    }

    /// UTF-16LE with a byte-order mark, the encoding `regedit` writes.
    pub fn to_utf16le(&self) -> Vec<u8> {
        [0xFEFFu16]
            .into_iter()
            .chain(self.text.encode_utf16())
            .flat_map(u16::to_le_bytes)
            .collect()
    }
}

fn escape(s: &str) -> String {
    s.replace('\\', "\\\\").replace('"', "\\\"")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_paths() {
        let p = WinePrefix::new("/pfx");
        assert_eq!(
            p.windows_path(Path::new("/pfx/drive_c/users/a/AppData")),
            r"C:\users\a\AppData"
        );
        assert_eq!(p.windows_path(Path::new("/tmp/x.reg")), r"Z:\tmp\x.reg");
    }

    #[test]
    fn reg_file() {
        let mut r = RegFile::new();
        r.key(r"HKEY_CURRENT_USER\Software\Test")
            .value(None, RegValue::String(r#""C:\a.exe" %1"#.into()))
            .value(Some("NoModify"), RegValue::Dword(1))
            .value(Some("X"), RegValue::ExpandString("a".into()));
        assert_eq!(
            r.as_str(),
            "Windows Registry Editor Version 5.00\r\n\r\n[HKEY_CURRENT_USER\\Software\\Test]\r\n@=\"\\\"C:\\\\a.exe\\\" %1\"\r\n\"NoModify\"=dword:00000001\r\n\"X\"=hex(2):61,00,00,00\r\n"
        );
    }
}
