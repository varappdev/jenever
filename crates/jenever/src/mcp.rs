//! MCP servers for AI clients: Roblox Studio's, made reachable from Linux,
//! and Jenever's own (see [`crate::mcp_server`]).
//!
//! Studio ships `StudioMCP.exe`, an MCP server that speaks JSON-RPC on
//! stdin and stdout. The first copy to start listens on
//! `ws://127.0.0.1:13469`; Studio connects to it there, and later copies
//! join as proxies. Both ends authenticate with a token file inside the
//! prefix (`AppData\Local\Roblox\StudioMCP\auth.token`).
//!
//! Wine passes stdin and stdout through, and its sockets are ordinary Linux
//! sockets, so `jenever mcp` only needs to start `StudioMCP.exe` in the
//! prefix with the right Wine and hand it its own stdio. This module also
//! adds either server's command to the settings of well-known AI clients.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::Stdio;

use serde_json::{Map, Value, json};

use crate::config::{Config, write_atomic};
use crate::error::{Error, IoContext, Result};
use crate::{flatpak, launcher};

/// The MCP servers Jenever offers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, clap::ValueEnum)]
pub enum Server {
    /// Roblox Studio's own server: `jenever mcp`.
    Studio,
    /// Jenever's server, to run and debug Studio and Wine: `jenever mcp self`.
    #[value(name = "self")]
    Jenever,
}

impl Server {
    /// The server's name in clients' settings. Studio's is the one Roblox's
    /// own docs use.
    pub fn name(self) -> &'static str {
        match self {
            Server::Studio => "Roblox_Studio",
            Server::Jenever => "Jenever",
        }
    }

    /// The arguments to Jenever that run the server.
    fn args(self) -> Vec<String> {
        match self {
            Server::Studio => vec!["mcp".into()],
            Server::Jenever => vec!["mcp".into(), "self".into()],
        }
    }
}

/// The MCP server's file name in a Studio deployment.
pub const STUDIO_MCP_EXE: &str = "StudioMCP.exe";

/// `StudioMCP.exe` in the newest installed Studio, if there is one.
pub fn studio_mcp_exe(config: &Config) -> Result<PathBuf> {
    let prefix = launcher::prefix(config)?;
    if !prefix.is_initialised() {
        return Err(Error::McpNeedsPrefix);
    }
    let dir = launcher::current_deployment(config, &prefix).ok_or(Error::McpNeedsStudio)?;
    let exe = dir.join(STUDIO_MCP_EXE);
    if !exe.is_file() {
        return Err(Error::NoStudioMcp(
            dir.file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned(),
        ));
    }
    Ok(exe)
}

/// Replaces this process with `StudioMCP.exe` under Wine. stdin, stdout and
/// stderr pass straight through, so the MCP client talks to the server
/// itself. Returns only if the server could not be started.
pub fn serve(config: &Config, verbose: bool) -> Result<std::convert::Infallible> {
    use std::os::unix::process::CommandExt;

    let exe = studio_mcp_exe(config)?;
    let prefix = launcher::prefix(config)?;
    let mut cmd = prefix.launch(&exe).into_std();
    if verbose {
        cmd.arg("--verbose");
    }
    let source = cmd.exec();
    Err(Error::Spawn {
        program: prefix.runtime().wine().to_owned(),
        source,
    })
}

/// The command a client should run for a server: this executable, or
/// `flatpak run` with the app's ID, with the server's arguments.
pub fn command(server: Server) -> (PathBuf, Vec<String>) {
    if let Some(id) = flatpak::app_id() {
        let mut args = vec!["run".into(), id.into()];
        args.extend(server.args());
        return ("flatpak".into(), args);
    }
    let exe = std::env::current_exe().unwrap_or_else(|_| PathBuf::from("jenever"));
    (exe, server.args())
}

/// The command as one shell line, for showing and copying.
pub fn command_line(server: Server) -> String {
    let (exe, args) = command(server);
    std::iter::once(exe.display().to_string())
        .chain(args)
        .map(|s| shell_quote(&s))
        .collect::<Vec<_>>()
        .join(" ")
}

/// The usual `mcpServers` snippet, for clients without a button.
pub fn json_snippet(server: Server) -> String {
    let (exe, args) = command(server);
    let value = json!({ "mcpServers": { server.name(): { "command": exe, "args": args } } });
    serde_json::to_string_pretty(&value).expect("JSON values always serialise")
}

fn shell_quote(s: &str) -> String {
    if !s.is_empty()
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"/._-+=:,@%".contains(&b))
    {
        s.to_owned()
    } else {
        format!("'{}'", s.replace('\'', r"'\''"))
    }
}

/// AI clients Jenever can add the server to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, clap::ValueEnum)]
pub enum Client {
    ClaudeCode,
    Codex,
    GeminiCli,
    Cursor,
    VsCode,
    Opencode,
}

/// How a client is told about the server.
enum Method {
    /// Through its own command line.
    Cli(&'static str),
    /// By adding an entry to a JSON settings file.
    JsonFile,
}

impl Client {
    pub const ALL: [Client; 6] = [
        Client::ClaudeCode,
        Client::Codex,
        Client::GeminiCli,
        Client::Cursor,
        Client::VsCode,
        Client::Opencode,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Client::ClaudeCode => "Claude Code",
            Client::Codex => "Codex CLI",
            Client::GeminiCli => "Gemini CLI",
            Client::Cursor => "Cursor",
            Client::VsCode => "Visual Studio Code",
            Client::Opencode => "opencode",
        }
    }

    fn method(self) -> Method {
        match self {
            Client::ClaudeCode => Method::Cli("claude"),
            Client::Codex => Method::Cli("codex"),
            Client::VsCode => Method::Cli("code"),
            Client::GeminiCli | Client::Cursor | Client::Opencode => Method::JsonFile,
        }
    }

    /// The settings file that holds the server once it is added. For CLI
    /// clients it is only read, to tell whether the server is there.
    pub fn settings_file(self) -> Option<PathBuf> {
        let home = home();
        let config = std::env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
            .unwrap_or_else(|| home.join(".config"));
        Some(match self {
            Client::ClaudeCode => std::env::var_os("CLAUDE_CONFIG_DIR")
                .map(PathBuf::from)
                .unwrap_or_else(|| home.clone())
                .join(".claude.json"),
            Client::Codex => std::env::var_os("CODEX_HOME")
                .map(PathBuf::from)
                .unwrap_or_else(|| home.join(".codex"))
                .join("config.toml"),
            Client::GeminiCli => home.join(".gemini/settings.json"),
            Client::Cursor => home.join(".cursor/mcp.json"),
            Client::VsCode => config.join("Code/User/mcp.json"),
            Client::Opencode => config.join("opencode/opencode.json"),
        })
    }

    /// Where the server goes, in words, for the UI.
    pub fn description(self) -> String {
        let file = self.settings_file().map(|p| tilde(&p)).unwrap_or_default();
        match self.method() {
            Method::Cli(bin) => match self {
                Client::VsCode => format!("Added with `{bin} --add-mcp` to your user profile"),
                _ => format!("Added for your user with `{bin} mcp add` ({file})"),
            },
            Method::JsonFile => format!("Added to {file}"),
        }
    }

    /// Whether Jenever can reach clients at all. A Flatpak sees neither
    /// their programs nor their settings.
    pub fn can_add() -> bool {
        flatpak::app_id().is_none()
    }

    /// Whether the client seems to be installed.
    pub fn is_available(self) -> bool {
        match self.method() {
            Method::Cli(bin) => find_in_path(bin).is_some(),
            Method::JsonFile => {
                let bin = match self {
                    Client::GeminiCli => "gemini",
                    Client::Cursor => "cursor",
                    _ => "opencode",
                };
                find_in_path(bin).is_some()
                    || self
                        .settings_file()
                        .and_then(|f| f.parent().map(Path::is_dir))
                        .unwrap_or(false)
            }
        }
    }

    /// Whether the client's settings already name the server. Best effort:
    /// settings that cannot be read count as "no".
    pub fn is_added(self, server: Server) -> bool {
        let Some(file) = self.settings_file() else {
            return false;
        };
        let Ok(text) = std::fs::read_to_string(file) else {
            return false;
        };
        if self == Client::Codex {
            return toml::from_str::<toml::Table>(&text)
                .ok()
                .and_then(|t| t.get("mcp_servers")?.get(server.name()).cloned())
                .is_some();
        }
        let Ok(json) = serde_json::from_str::<Value>(&text) else {
            return false;
        };
        json.get(self.servers_key())
            .and_then(|s| s.get(server.name()))
            .is_some()
    }

    /// The top-level key servers live under in the client's JSON file.
    fn servers_key(self) -> &'static str {
        match self {
            Client::VsCode => "servers",
            Client::Opencode => "mcp",
            _ => "mcpServers",
        }
    }

    /// The client's entry for the server, in its own JSON format.
    fn json_entry(self, server: Server) -> Value {
        let (exe, args) = command(server);
        match self {
            Client::Opencode => {
                let mut cmd = vec![exe.display().to_string()];
                cmd.extend(args);
                json!({ "type": "local", "command": cmd, "enabled": true })
            }
            Client::VsCode => json!({ "type": "stdio", "command": exe, "args": args }),
            _ => json!({ "command": exe, "args": args }),
        }
    }

    /// Adds the server to the client's user settings, replacing an older
    /// entry of the same name (for example one with another path).
    pub async fn add(self, server: Server) -> Result<()> {
        if !Self::can_add() {
            return Err(Error::McpAddInFlatpak);
        }
        let (exe, args) = command(server);
        match self.method() {
            Method::Cli(bin) => {
                let path = find_in_path(bin).ok_or(Error::NotOnPath(bin))?;
                match self {
                    Client::VsCode => {
                        let mut entry = self.json_entry(server);
                        entry["name"] = server.name().into();
                        cli(
                            &path,
                            [OsString::from("--add-mcp"), entry.to_string().into()],
                        )
                        .await
                    }
                    Client::ClaudeCode | Client::Codex => {
                        let scope: &[&str] = if self == Client::ClaudeCode {
                            &["--scope", "user"]
                        } else {
                            &[]
                        };
                        // `mcp add` refuses names that exist, so remove the
                        // old entry first; it is fine if there is none.
                        let mut remove: Vec<OsString> = vec!["mcp".into(), "remove".into()];
                        remove.extend(scope.iter().map(OsString::from));
                        remove.push(server.name().into());
                        let _ = cli(&path, remove).await;

                        let mut add: Vec<OsString> = vec!["mcp".into(), "add".into()];
                        add.extend(scope.iter().map(OsString::from));
                        add.extend([server.name().into(), "--".into(), exe.into_os_string()]);
                        add.extend(args.into_iter().map(OsString::from));
                        cli(&path, add).await
                    }
                    _ => unreachable!("only these clients are added through a CLI"),
                }
            }
            Method::JsonFile => {
                let file = self.settings_file().expect("JSON clients have a file");
                let entry = self.json_entry(server);
                let key = self.servers_key();
                tokio::task::spawn_blocking(move || add_to_json(&file, key, server.name(), entry))
                    .await?
            }
        }
    }
}

impl std::fmt::Display for Client {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.name())
    }
}

/// Sets `<key>.<name>` in a JSON settings file, keeping everything else
/// (and its order). Refuses files it cannot parse, such as ones with
/// comments, rather than rewriting them.
fn add_to_json(file: &Path, key: &'static str, name: &str, entry: Value) -> Result<()> {
    let mut root = match std::fs::read_to_string(file) {
        Ok(text) if text.trim().is_empty() => Value::Object(Map::new()),
        Ok(text) => serde_json::from_str(&text).map_err(|source| Error::ClientSettingsNotJson {
            path: file.to_owned(),
            source,
        })?,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Value::Object(Map::new()),
        Err(e) => return Err(e).at(file),
    };
    let Value::Object(top) = &mut root else {
        return Err(Error::ClientSettingsNotObject(file.to_owned()));
    };
    let servers = top.entry(key).or_insert_with(|| Value::Object(Map::new()));
    let Value::Object(servers) = servers else {
        return Err(Error::ClientServersNotObject {
            key,
            path: file.to_owned(),
        });
    };
    servers.insert(name.into(), entry);
    let mut text = serde_json::to_string_pretty(&root).expect("a JSON value always serialises");
    text.push('\n');
    write_atomic(file, text.as_bytes())
}

/// Runs a client's CLI and turns a failure into its own error output.
async fn cli<I, S>(program: &Path, args: I) -> Result<()>
where
    I: IntoIterator<Item = S>,
    S: Into<OsString>,
{
    let args: Vec<OsString> = args.into_iter().map(Into::into).collect();
    let out = tokio::process::Command::new(program)
        .args(&args)
        .stdin(Stdio::null())
        .output()
        .await
        .map_err(|source| Error::Spawn {
            program: program.to_owned(),
            source,
        })?;
    if out.status.success() {
        return Ok(());
    }
    let msg = String::from_utf8_lossy(&out.stderr);
    let msg = if msg.trim().is_empty() {
        String::from_utf8_lossy(&out.stdout)
    } else {
        msg
    };
    let command = std::iter::once(program.file_name().unwrap_or_default())
        .chain(args.iter().map(OsString::as_os_str))
        .map(|a| a.to_string_lossy())
        .collect::<Vec<_>>()
        .join(" ");
    Err(Error::ClientCli {
        command,
        status: out.status,
        output: msg.trim().to_owned(),
    })
}

fn find_in_path(bin: &str) -> Option<PathBuf> {
    use std::os::unix::fs::PermissionsExt;
    std::env::split_paths(&std::env::var_os("PATH")?)
        .map(|dir| dir.join(bin))
        .find(|p| {
            p.metadata()
                .is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
        })
}

fn home() -> PathBuf {
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| "/".into())
}

fn tilde(path: &Path) -> String {
    match path.strip_prefix(home()) {
        Ok(rest) => format!("~/{}", rest.display()),
        Err(_) => path.display().to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NAME: &str = "Roblox_Studio";

    #[test]
    fn json_entry_is_added_and_others_kept() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("settings.json");
        std::fs::write(
            &file,
            r#"{"theme":"dark","mcpServers":{"other":{"command":"x"}}}"#,
        )
        .unwrap();
        add_to_json(&file, "mcpServers", NAME, json!({"command": "jenever"})).unwrap();
        // Adding again replaces the entry rather than failing.
        add_to_json(&file, "mcpServers", NAME, json!({"command": "jenever2"})).unwrap();
        let v: Value = serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
        assert_eq!(v["theme"], "dark");
        assert_eq!(v["mcpServers"]["other"]["command"], "x");
        assert_eq!(v["mcpServers"][NAME]["command"], "jenever2");
        let keys: Vec<_> = v.as_object().unwrap().keys().collect();
        assert_eq!(keys, ["theme", "mcpServers"]);
    }

    #[test]
    fn missing_file_is_created() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("sub/mcp.json");
        add_to_json(&file, "mcp", NAME, json!({"type": "local"})).unwrap();
        let v: Value = serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
        assert_eq!(v["mcp"][NAME]["type"], "local");
    }

    #[test]
    fn json_with_comments_is_left_alone() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("opencode.json");
        let text = "{\n  // mine\n  \"mcp\": {}\n}\n";
        std::fs::write(&file, text).unwrap();
        assert!(add_to_json(&file, "mcp", NAME, json!({})).is_err());
        assert_eq!(std::fs::read_to_string(&file).unwrap(), text);
    }

    #[test]
    fn quoting() {
        assert_eq!(shell_quote("/usr/bin/jenever"), "/usr/bin/jenever");
        assert_eq!(shell_quote("/a b/it's"), r"'/a b/it'\''s'");
    }
}
