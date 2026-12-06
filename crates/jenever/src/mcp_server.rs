//! Jenever's own MCP server (`jenever mcp self`), for AI clients that
//! debug Wine builds against Roblox Studio: start Studio under any build
//! with extra environment variables or a launch command, read the logs,
//! list processes, attach winedbg or a gdb server, run Wine commands, and
//! change Jenever's settings.
//!
//! Built on `rmcp`, over stdio. Nothing else may write to stdout: Wine's
//! output goes to log files.

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use futures::StreamExt;
use rmcp::handler::server::router::tool::ToolRouter;
use rmcp::handler::server::wrapper::Parameters;
use rmcp::model::{Implementation, ServerCapabilities, ServerConfig};
use rmcp::{ServerHandler, ServiceExt, tool, tool_handler, tool_router};
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::config::{Config, Dirs, WineChoice};
use crate::debug::{self, STUDIO_PROCESS};
use crate::error::{Error, Result};
use crate::jobs::{self, Event, Job};
use crate::{gin, launcher};

const INSTRUCTIONS: &str = "\
Jenever runs Roblox Studio on Linux in a Wine prefix. Use these tools to run Studio under a Wine \
build and find out why it misbehaves:
- `status` shows the Wine build, the prefix, Studio, the settings and the last launch.
- `launch_studio` starts Studio, optionally under another Wine build, with extra environment \
variables (such as WINEDEBUG channels) or a launch command (such as `strace -f -o out.log \
%command%`). Wine's and Studio's output goes to the log `studio.log`.
- `read_log` reads logs: the tail, a filtered tail, or onwards from an offset to follow them.
- `processes` lists Windows and Linux processes in the prefix.
- `winedbg` attaches winedbg to a process (Studio by default), runs commands such as `bt all`, \
and detaches: the way to see where a hung or misbehaving Studio is.
- `gdb_server` serves a process to gdb; `run_wine` runs any Wine command in the prefix; \
`stop` kills everything in the prefix; `change_settings` changes Jenever's saved settings.
Studio's own MCP server, for editing places, is separate (`jenever mcp`).";

/// The longest a tool's text may be by default, to fit a client's context.
const DEFAULT_MAX_BYTES: u64 = 50_000;

/// Runs the server on stdin and stdout until the client goes.
pub fn serve() -> Result<()> {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(Error::Runtime)?;
    let result = runtime.block_on(async {
        let service = JeneverServer::new()
            .serve(rmcp::transport::stdio())
            .await
            .map_err(|e| Error::Mcp(e.to_string()))?;
        service
            .waiting()
            .await
            .map_err(|e| Error::Mcp(e.to_string()))?;
        Ok(())
    });
    // A launch still watching Studio is dropped; Studio itself carries on.
    runtime.shutdown_background();
    result
}

/// The last Studio this server started.
#[derive(Debug, Clone, serde::Serialize)]
struct Launch {
    /// The Linux pid of the launched program (the launch command's, if any).
    pid: Option<u32>,
    /// Seconds since the Unix epoch.
    started: u64,
    wine: String,
    launch_command: String,
    env: BTreeMap<String, String>,
    /// Studio's exit code once it has exited; `null` inside when it was
    /// killed by a signal.
    #[serde(skip_serializing_if = "Option::is_none")]
    exited: Option<Option<i32>>,
}

#[derive(Clone)]
pub struct JeneverServer {
    launch: Arc<Mutex<Option<Launch>>>,
    tool_router: ToolRouter<Self>,
}

#[tool_handler(router = self.tool_router)]
impl ServerHandler for JeneverServer {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(ServerCapabilities::builder().enable_tools().build())
            .with_server_info(
                Implementation::new("jenever", env!("CARGO_PKG_VERSION")).with_title("Jenever"),
            )
            .with_instructions(INSTRUCTIONS)
    }
}

// Tool parameters. Doc comments become the descriptions clients see.

/// Environment variables, such as {"WINEDEBUG": "+seh,+tid,+timestamp"};
/// null removes one set in Jenever's settings.
type EnvVars = BTreeMap<String, Option<String>>;

#[derive(Debug, Default, Deserialize, JsonSchema)]
struct LaunchParams {
    /// Arguments for Studio: a roblox-studio: link, or the Unix path of a
    /// place file to open.
    #[serde(default)]
    args: Vec<String>,
    /// The Wine build for this launch: a path (a build tree such as
    /// ~/src/wine/build, an installed build's root, a Proton folder or a
    /// wine binary), "gin" for the newest Gin build Jenever downloaded,
    /// "gin:<name>" for a given one, or "system" for wine on PATH.
    wine: Option<String>,
    /// Extra environment variables for this launch, such as
    /// {"WINEDEBUG": "+seh,+tid,+timestamp"}; null removes one set in
    /// Jenever's settings.
    env: Option<EnvVars>,
    /// Replaces the saved launch command for this launch, as in Steam:
    /// %command% stands for Wine's command line and leading NAME=value
    /// words set variables, e.g. "strace -f -o /tmp/studio.strace
    /// %command%". An empty string runs Wine directly.
    launch_command: Option<String>,
    /// Check for a newer Studio first. Off by default, so the Wine build is
    /// the only thing that changes.
    #[serde(default)]
    update: bool,
    /// Kill everything in the prefix first if Studio is running.
    #[serde(default)]
    restart: bool,
    /// How long to watch Studio after starting it, in seconds; 5 by
    /// default, at most 300.
    wait_seconds: Option<u64>,
}

#[derive(Debug, Default, Deserialize, JsonSchema)]
struct WinedbgParams {
    /// winedbg commands, run in order; ["bt all"] by default.
    commands: Option<Vec<String>>,
    /// The Windows process id, as `processes` lists it. Takes precedence
    /// over `process`.
    pid: Option<u32>,
    /// The executable to find when no pid is given; RobloxStudioBeta.exe by
    /// default.
    process: Option<String>,
    /// Attach to a process; true by default. Without, the commands run on
    /// their own (e.g. "info proc").
    attach: Option<bool>,
    /// Seconds to wait for winedbg; 180 by default (loading symbols for a
    /// big process takes a while). On timeout winedbg is killed, which
    /// also ends the process it is attached to.
    timeout_seconds: Option<u64>,
    /// The most output to return, in bytes; 50000 by default. Longer output
    /// loses its middle.
    max_bytes: Option<u64>,
}

#[derive(Debug, Default, Deserialize, JsonSchema)]
struct ProcessParams {
    /// The Windows process id, as `processes` lists it. Takes precedence
    /// over `process`.
    pid: Option<u32>,
    /// The executable to find when no pid is given; RobloxStudioBeta.exe by
    /// default.
    process: Option<String>,
}

#[derive(Debug, Default, Deserialize, JsonSchema)]
struct RunWineParams {
    /// Arguments to wine, e.g. ["reg", "query", "HKCU\\Software\\Wine"] or
    /// ["C:\\path\\test.exe"].
    args: Vec<String>,
    /// Extra environment variables for this command; null removes one set
    /// in Jenever's settings.
    env: Option<EnvVars>,
    /// Seconds to wait before killing it; 60 by default.
    timeout_seconds: Option<u64>,
    /// The most output to return, in bytes; 50000 by default. Longer output
    /// loses its middle.
    max_bytes: Option<u64>,
}

#[derive(Debug, Default, Deserialize, JsonSchema)]
struct ReadLogParams {
    /// The log's file name, as list_logs gives it; studio.log by default.
    name: Option<String>,
    /// Lines to return from the end; 200 by default.
    tail_lines: Option<usize>,
    /// Read onwards from this byte offset instead of the tail.
    offset: Option<u64>,
    /// Only lines containing this text (case-sensitive), such as "err:" or
    /// "Unhandled".
    contains: Option<String>,
    /// The most text to return, in bytes; 50000 by default.
    max_bytes: Option<u64>,
}

#[derive(Debug, Default, Deserialize, JsonSchema)]
struct SettingsParams {
    /// The Wine build: a path (a build tree, an installed build's root, a
    /// Proton folder or a wine binary), "gin" for the newest downloaded Gin
    /// build, "gin:<name>" for a given one, or "system".
    wine: Option<String>,
    /// Variables to set for every Wine command in the prefix (null removes
    /// one); the others are kept.
    env: Option<EnvVars>,
    /// How Studio is started; see launch_studio. An empty string removes
    /// it.
    launch_command: Option<String>,
}

type ToolResult = std::result::Result<String, String>;

fn err(e: Error) -> String {
    format!("{e:#}")
}

fn max_bytes(given: Option<u64>) -> u64 {
    given.unwrap_or(DEFAULT_MAX_BYTES).clamp(1000, 1_000_000)
}

fn pretty(value: &Value) -> String {
    serde_json::to_string_pretty(value).expect("JSON values always serialise")
}

#[tool_router(router = tool_router)]
impl JeneverServer {
    pub fn new() -> Self {
        Self {
            launch: Arc::new(Mutex::new(None)),
            tool_router: Self::tool_router(),
        }
    }

    /// The Wine build and its version, the prefix, the installed Studio
    /// and whether it is running, the settings (launch command and
    /// environment included), the logs folder, and the last Studio this
    /// server launched, with its exit code once it has exited.
    #[tool(annotations(read_only_hint = true, open_world_hint = false))]
    async fn status(&self) -> ToolResult {
        let config = Config::load().map_err(err)?;
        let mut out = json!({ "settings": settings_json(&config) });
        match launcher::prefix(&config) {
            Ok(prefix) => {
                let version = match prefix.runtime().version().await {
                    Ok(v) => v,
                    Err(e) => format!("unknown: {e}"),
                };
                out["wine"] = json!({
                    "wine": prefix.runtime().wine(),
                    "wineserver": prefix.runtime().wineserver(),
                    "version": version,
                });
                let config = config.clone();
                let (ready, running, deployment, studio_running) =
                    tokio::task::spawn_blocking(move || {
                        (
                            prefix.is_initialised(),
                            prefix.is_running(),
                            launcher::current_deployment(&config, &prefix),
                            debug::studio_running(prefix.root()),
                        )
                    })
                    .await
                    .map_err(|e| e.to_string())?;
                out["prefix"] = json!({ "ready": ready, "running": running });
                out["studio"] = json!({
                    "version": deployment
                        .as_ref()
                        .and_then(|d| d.file_name())
                        .map(|n| n.to_string_lossy().into_owned()),
                    "folder": deployment,
                    "running": studio_running,
                });
            }
            Err(e) => out["wine"] = json!({ "error": err(e) }),
        }
        out["logs"] = json!(Dirs::get().logs());
        if let Some(launch) = self.launch.lock().unwrap().clone() {
            out["last_launch"] = json!(launch);
        }
        Ok(pretty(&out))
    }

    /// Starts Roblox Studio the way Jenever's Launch button does (setting
    /// the prefix up first if needed), with optional changes for this
    /// launch only. Waits `wait_seconds` and reports whether Studio is
    /// still running, with the end of its log, where a crash at startup
    /// shows. studio.log starts afresh on every launch; the one before is
    /// kept as studio.prev.log. Fails if Studio is already running, unless
    /// `restart` is set.
    #[tool(annotations(destructive_hint = false, open_world_hint = false))]
    async fn launch_studio(&self, Parameters(p): Parameters<LaunchParams>) -> ToolResult {
        let wait = Duration::from_secs(p.wait_seconds.unwrap_or(5).min(300));
        let mut config = Config::load().map_err(err)?;
        let wine_override = p.wine.as_deref().map(parse_wine).transpose()?;
        if let Some(wine) = wine_override.clone() {
            config.wine = wine;
        }
        apply_env(&mut config, p.env.unwrap_or_default())?;
        if let Some(command) = p.launch_command {
            config.launch_command = command;
        }
        config.update_on_launch = p.update;

        // A second Studio would hand its arguments to the first and exit,
        // so kill or refuse a running one.
        if let Ok(prefix) = launcher::prefix(&config) {
            let root = prefix.root().to_owned();
            let running = tokio::task::spawn_blocking(move || debug::studio_running(&root))
                .await
                .unwrap_or(false);
            if running && !p.restart {
                return Err(
                    "Studio is already running in the prefix; pass restart: true \
                            to kill it first"
                        .into(),
                );
            }
            if p.restart && prefix.is_running() {
                prefix.kill().await.map_err(|e| e.to_string())?;
            }
        }

        let mut launch = Launch {
            pid: None,
            started: now(),
            wine: launcher::runtime(&config)
                .map(|r| r.wine().display().to_string())
                .unwrap_or_default(),
            launch_command: config.launch_command.clone(),
            env: config.env.clone(),
            exited: None,
        };
        let job = Job::Prepare {
            launch: Some(p.args.into_iter().map(OsString::from).collect()),
            register: false,
        };
        let mut events = Box::pin(jobs::run(job, config, None));

        // Follow the job until Studio starts or it fails.
        let mut steps = Vec::new();
        let pid = loop {
            match events.next().await {
                Some(Event::Step(step)) => steps.push(step),
                Some(Event::GinInstalled(name)) if wine_override.is_none() => {
                    // As the window does: a downloaded Gin is the one used.
                    if let Ok(mut saved) = Config::load() {
                        saved.wine = WineChoice::Gin {
                            version: Some(name),
                        };
                        let _ = saved.save();
                    }
                }
                Some(Event::Finished(Err(e))) => {
                    return Err(format!(
                        "Studio could not start: {e}\n\nSteps:\n{}",
                        steps.join("\n")
                    ));
                }
                Some(Event::StudioStarted(pid)) => break pid,
                Some(_) => {}
                None => return Err("the launch stopped without saying why".into()),
            }
        };
        launch.pid = pid;
        *self.launch.lock().unwrap() = Some(launch.clone());

        // Watch it for a while, then record its exit in the background.
        let (exit_tx, mut exit_rx) = tokio::sync::oneshot::channel();
        let slot = self.launch.clone();
        let started = launch.started;
        tokio::spawn(async move {
            let mut code = None;
            while let Some(event) = events.next().await {
                if let Event::StudioExited(c) = event {
                    code = c;
                    break;
                }
            }
            if let Some(l) = slot.lock().unwrap().as_mut()
                && l.started == started
            {
                l.exited = Some(code);
            }
            let _ = exit_tx.send(code);
        });

        let mut out = match tokio::time::timeout(wait, &mut exit_rx).await {
            Ok(code) => format!(
                "Studio exited within {} s, with code {}.\n",
                wait.as_secs(),
                match code.ok().flatten() {
                    Some(c) => c.to_string(),
                    None => "none (killed by a signal)".into(),
                }
            ),
            Err(_) => format!(
                "Studio is running (Linux pid {}).\n",
                pid.map_or("unknown".into(), |p| p.to_string())
            ),
        };
        let log = launcher::studio_log();
        out.push_str(&format!(
            "Wine: {}\nLaunch command: {}\nExtra environment: {}\nLog: {}\n",
            launch.wine,
            if launch.launch_command.is_empty() {
                "none"
            } else {
                &launch.launch_command
            },
            if launch.env.is_empty() {
                "none".into()
            } else {
                debug::format_env(&launch.env)
                    .trim_end()
                    .replace('\n', ", ")
            },
            log.display()
        ));
        let tail =
            tokio::task::spawn_blocking(move || debug::read_log(&log, None, 40, 8000, None)).await;
        if let Ok(Ok(chunk)) = tail {
            out.push_str(&format!(
                "\nThe log so far (read_log from offset {} follows it):\n{}",
                chunk.end, chunk.text
            ));
        }
        Ok(out)
    }

    /// Kills every Windows program in the prefix, Studio included, and its
    /// wineserver (wineserver -k).
    #[tool(annotations(
        destructive_hint = true,
        idempotent_hint = true,
        open_world_hint = false
    ))]
    async fn stop(&self) -> ToolResult {
        let config = Config::load().map_err(err)?;
        let prefix = launcher::prefix(&config).map_err(err)?;
        if !prefix.is_running() {
            return Ok("Nothing was running in the prefix.".into());
        }
        prefix.kill().await.map_err(|e| e.to_string())?;
        Ok("Stopped everything in the prefix.".into())
    }

    /// The prefix's Windows processes (pid, threads, executable, parent),
    /// from winedbg's `info proc`, and its Linux processes (pid and command
    /// line) from /proc. Linux pids suit gdb -p, perf or strace -p; Windows
    /// pids suit `winedbg` and `gdb_server`. Windows processes are only
    /// listed while the prefix is running.
    #[tool(annotations(read_only_hint = true, open_world_hint = false))]
    async fn processes(&self) -> ToolResult {
        let config = Config::load().map_err(err)?;
        let prefix = launcher::prefix(&config).map_err(err)?;
        let root = prefix.root().to_owned();
        let unix = tokio::task::spawn_blocking(move || debug::unix_processes(&root))
            .await
            .map_err(|e| e.to_string())?;
        // Listing Windows processes would start Wine; not worth it.
        let windows = if prefix.is_running() {
            debug::windows_processes(&prefix).await.map_err(err)?
        } else {
            Vec::new()
        };
        let windows: Vec<Value> = windows
            .iter()
            .map(|p| {
                json!({
                    "pid": p.pid,
                    "pid_hex": format!("{:#x}", p.pid),
                    "threads": p.threads,
                    "exe": p.exe,
                    "parent": p.parent,
                })
            })
            .collect();
        Ok(pretty(&json!({
            "prefix_running": prefix.is_running(),
            "windows": windows,
            "linux": unix,
        })))
    }

    /// Attaches winedbg to a Windows process (Studio by default), runs
    /// commands, then detaches, leaving it running. Useful commands:
    /// `bt all` (every thread's stack; the default), `info thread`,
    /// `info share` (loaded modules), `info reg`, `info maps`, `bt <tid>`,
    /// `x /20x <addr>`. The process is paused while winedbg is attached. If
    /// winedbg runs past the timeout it is killed and, as it has not
    /// detached, that ends the process too.
    #[tool(annotations(destructive_hint = false, open_world_hint = false))]
    async fn winedbg(&self, Parameters(p): Parameters<WinedbgParams>) -> ToolResult {
        let config = Config::load().map_err(err)?;
        let prefix = launcher::prefix(&config).map_err(err)?;
        let commands = p.commands.unwrap_or_else(|| vec!["bt all".into()]);
        let pid = if p.attach.unwrap_or(true) {
            Some(resolve_pid(&prefix, p.pid, p.process.as_deref()).await?)
        } else {
            None
        };
        let timeout = Duration::from_secs(p.timeout_seconds.unwrap_or(180).clamp(1, 3600));
        let out = debug::winedbg(&prefix, pid, &commands, timeout, max_bytes(p.max_bytes))
            .await
            .map_err(err)?;
        let mut text = match pid {
            Some(pid) => format!("winedbg on process {pid:#x}"),
            None => "winedbg".to_owned(),
        };
        text.push_str(&match out.status {
            None => format!(
                ": stopped after {} s, which ended the process it was attached to.\n",
                timeout.as_secs()
            ),
            Some(s) if !s.success() => format!(" exited with {s}.\n"),
            Some(_) => ":\n".into(),
        });
        text.push_str(&out.output);
        match out.status {
            Some(s) if s.success() => Ok(text),
            _ => Err(text),
        }
    }

    /// Starts `winedbg --gdb --no-start` on a Windows process (Studio by
    /// default) and returns the port it listens on, for
    /// `gdb -ex 'target remote localhost:PORT'`. It serves one connection.
    /// The process stays paused while gdb has it stopped, and ends if the
    /// server is killed while attached; detach in gdb to let it carry on.
    /// For Wine's Unix side, gdb -p with a Linux pid from `processes` may
    /// suit better.
    #[tool(annotations(destructive_hint = false, open_world_hint = false))]
    async fn gdb_server(&self, Parameters(p): Parameters<ProcessParams>) -> ToolResult {
        let config = Config::load().map_err(err)?;
        let prefix = launcher::prefix(&config).map_err(err)?;
        let pid = resolve_pid(&prefix, p.pid, p.process.as_deref()).await?;
        let server = debug::gdb_server(&prefix, pid).await.map_err(err)?;
        Ok(format!(
            "winedbg serves process {pid:#x} to gdb on localhost:{port} (server Linux pid {}).\n\
             Connect with: gdb -ex 'target remote localhost:{port}'\n\
             Batch backtrace: gdb -batch -ex 'target remote localhost:{port}' -ex 'thread apply all bt' -ex detach\n\
             Server log: {}",
            server
                .server_pid
                .map_or("unknown".into(), |p| p.to_string()),
            server.log.display(),
            port = server.port,
        ))
    }

    /// Runs `wine <args>` in the prefix with Jenever's environment, waits
    /// for it and returns its exit code and output. Examples:
    /// ["reg", "query", "HKCU\\Software\\Wine\\Drivers"], ["cmd", "/c",
    /// "ver"], ["C:\\path\\test.exe"]. It is killed after the timeout.
    #[tool(annotations(destructive_hint = true, open_world_hint = false))]
    async fn run_wine(&self, Parameters(p): Parameters<RunWineParams>) -> ToolResult {
        if p.args.is_empty() {
            return Err("args must name what to run".into());
        }
        let mut config = Config::load().map_err(err)?;
        apply_env(&mut config, p.env.unwrap_or_default())?;
        let prefix = launcher::prefix(&config).map_err(err)?;
        if !prefix.is_initialised() {
            return Err(err(Error::PrefixNotSetUp));
        }
        let mut cmd = prefix.command();
        cmd.args(&p.args);
        let timeout = Duration::from_secs(p.timeout_seconds.unwrap_or(60).clamp(1, 3600));
        let out = debug::capture(cmd, timeout, max_bytes(p.max_bytes))
            .await
            .map_err(err)?;
        let head = match out.status {
            None => format!("Killed after {} s.", timeout.as_secs()),
            Some(s) => match s.code() {
                Some(code) => format!("Exit code {code}."),
                None => format!("Ended by {s}."),
            },
        };
        let text = format!("{head}\n{}", out.output);
        match out.status {
            Some(s) if s.success() => Ok(text),
            _ => Err(text),
        }
    }

    /// The files in Jenever's logs folder, newest first: studio.log
    /// (Studio's and Wine's output, WINEDEBUG traces included),
    /// studio.prev.log (the launch before), DXVK's logs, and logs of
    /// WebView2's setup, Wine's tools and gdb servers.
    #[tool(annotations(read_only_hint = true, open_world_hint = false))]
    async fn list_logs(&self) -> ToolResult {
        Ok(pretty(&json!({
            "folder": Dirs::get().logs(),
            "logs": debug::list_logs(),
        })))
    }

    /// Reads a log in Jenever's logs folder. Without `offset`, returns its
    /// last `tail_lines` lines (only those containing `contains`, if
    /// given). With `offset`, returns what follows that byte offset. Each
    /// result names its `end`: pass it as the next offset to follow the log
    /// as it grows.
    #[tool(annotations(read_only_hint = true, open_world_hint = false))]
    async fn read_log(&self, Parameters(p): Parameters<ReadLogParams>) -> ToolResult {
        let name = p.name.unwrap_or_else(|| "studio.log".into());
        let path = debug::log_path(&name).map_err(err)?;
        let max = max_bytes(p.max_bytes) as usize;
        let chunk = tokio::task::spawn_blocking(move || {
            debug::read_log(
                &path,
                p.offset,
                p.tail_lines.unwrap_or(200).max(1),
                max,
                p.contains.as_deref(),
            )
        })
        .await
        .map_err(|e| e.to_string())?
        .map_err(err)?;
        let mut head = match chunk.start {
            Some(start) => format!("{name}, bytes {start} to {}", chunk.end),
            None => format!("The end of {name}"),
        };
        head.push_str(&format!(
            " of {}; read on from offset {}.",
            chunk.size, chunk.end
        ));
        if chunk.omitted_lines > 0 {
            head.push_str(&format!(
                " {} earlier matching lines not shown.",
                chunk.omitted_lines
            ));
        }
        if chunk.text.is_empty() {
            head.push_str(" Nothing to show.");
        }
        Ok(format!("{head}\n{}", chunk.text))
    }

    /// Changes Jenever's saved settings, used by every later launch,
    /// Jenever's window and `jenever run` included. Returns the new
    /// settings.
    #[tool(annotations(
        destructive_hint = false,
        idempotent_hint = true,
        open_world_hint = false
    ))]
    async fn change_settings(&self, Parameters(p): Parameters<SettingsParams>) -> ToolResult {
        let mut config = Config::load().map_err(err)?;
        if let Some(wine) = p.wine.as_deref() {
            config.wine = parse_wine(wine)?;
        }
        apply_env(&mut config, p.env.unwrap_or_default())?;
        if let Some(command) = p.launch_command {
            if !command.trim().is_empty() {
                // Refuse what would fail at launch.
                debug::wrap(&command, tokio::process::Command::new("wine")).map_err(err)?;
            }
            config.launch_command = command.trim().to_owned();
        }
        config.save().map_err(err)?;
        Ok(pretty(&settings_json(&config)))
    }
}

impl Default for JeneverServer {
    fn default() -> Self {
        Self::new()
    }
}

/// The Windows pid to debug: the one given, or that of a running
/// executable (Studio's by default).
async fn resolve_pid(
    prefix: &jenever_wine::Prefix,
    pid: Option<u32>,
    process: Option<&str>,
) -> std::result::Result<u32, String> {
    if let Some(pid) = pid {
        return Ok(pid);
    }
    if !prefix.is_running() {
        return Err(format!(
            "nothing is running in the prefix, so there is no {}",
            process.unwrap_or(STUDIO_PROCESS)
        ));
    }
    debug::find_process(prefix, process)
        .await
        .map(|p| p.pid)
        .map_err(err)
}

fn settings_json(config: &Config) -> Value {
    json!({
        "wine": match &config.wine {
            WineChoice::Gin { version } => json!({ "gin": version }),
            WineChoice::Custom { path } => json!({ "path": path }),
            WineChoice::System => json!("system"),
        },
        "prefix": config.prefix,
        "channel": config.channel,
        "launch_command": config.launch_command,
        "env": config.env,
        "update_on_launch": config.update_on_launch,
        "wayland": config.wayland,
        "dxvk": config.dxvk,
        "dedicated_gpu": config.dedicated_gpu,
        "scale": config.scale,
        "settings_file": Dirs::get().config_file(),
    })
}

/// Reads a Wine choice as the tools take it.
fn parse_wine(text: &str) -> std::result::Result<WineChoice, String> {
    let text = text.trim();
    match text {
        "system" => return Ok(WineChoice::System),
        "gin" => {
            let version = gin::installed().pop();
            if version.is_none() {
                return Err("no Gin build has been downloaded yet".into());
            }
            return Ok(WineChoice::Gin { version });
        }
        _ => {}
    }
    if let Some(name) = text.strip_prefix("gin:") {
        let installed = gin::installed();
        if !installed.iter().any(|n| n == name) {
            return Err(format!(
                "Gin build {name:?} is not downloaded; these are: {}",
                installed.join(", ")
            ));
        }
        return Ok(WineChoice::Gin {
            version: Some(name.to_owned()),
        });
    }
    let path = match (text.strip_prefix('~'), std::env::var_os("HOME")) {
        (Some(rest), Some(home)) if rest.is_empty() || rest.starts_with('/') => {
            PathBuf::from(home).join(rest.trim_start_matches('/'))
        }
        _ => PathBuf::from(text),
    };
    let path = std::path::absolute(&path).map_err(|e| e.to_string())?;
    jenever_wine::WineRuntime::from_path(&path).map_err(|e| e.to_string())?;
    Ok(WineChoice::Custom { path })
}

fn apply_env(config: &mut Config, vars: EnvVars) -> std::result::Result<(), String> {
    for (name, value) in vars {
        if !debug::valid_name(&name) {
            return Err(format!("{name:?} is not a variable name"));
        }
        match value {
            Some(value) => config.env.insert(name, value),
            None => config.env.remove(&name),
        };
    }
    Ok(())
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tools_are_listed_with_schemas() {
        let server = JeneverServer::new();
        let tools = server.tool_router.list_all();
        let names: Vec<&str> = tools.iter().map(|t| t.name.as_ref()).collect();
        for name in [
            "status",
            "launch_studio",
            "stop",
            "processes",
            "winedbg",
            "gdb_server",
            "run_wine",
            "list_logs",
            "read_log",
            "change_settings",
        ] {
            assert!(names.contains(&name), "{name} missing from {names:?}");
        }
        let launch = tools.iter().find(|t| t.name == "launch_studio").unwrap();
        let schema = serde_json::to_value(&launch.input_schema).unwrap();
        assert!(schema["properties"]["env"].is_object(), "{schema}");
        assert!(launch.description.as_deref().unwrap().contains("restart"));
    }

    #[test]
    fn env_changes() {
        let mut config = Config::default();
        config.env.insert("KEEP".into(), "1".into());
        config.env.insert("DROP".into(), "1".into());
        let vars = EnvVars::from([
            ("DROP".into(), None),
            ("WINEDEBUG".into(), Some("+seh".into())),
        ]);
        apply_env(&mut config, vars).unwrap();
        assert_eq!(
            config.env,
            BTreeMap::from([
                ("KEEP".into(), "1".into()),
                ("WINEDEBUG".into(), "+seh".into())
            ])
        );
        let bad = EnvVars::from([("1X".into(), Some("y".into()))]);
        assert!(apply_env(&mut config, bad).is_err());
    }
}
