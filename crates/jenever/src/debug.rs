//! Tools for debugging the Wine build Studio runs on: launch commands,
//! extra environment variables, the prefix's processes, winedbg and logs.
//!
//! winedbg is run in batch mode (`winedbg --command <script> <pid>`): it
//! attaches, runs the script, then quits, which detaches and leaves the
//! process running. winedbg does not turn off "kill on exit", though, so
//! killing winedbg while it is attached also ends the process.

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::process::{ExitStatus, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use jenever_wine::Prefix;
use tokio::process::Command;

use crate::config::Dirs;
use crate::error::{Error, IoContext, Result};

/// Studio's executable, as process lists show it.
pub const STUDIO_PROCESS: &str = "RobloxStudioBeta.exe";

// Launch commands and environment variables.

/// Wraps `cmd` in a launch command, as Steam's launch options do:
/// `%command%` stands for the command's program and arguments, which go at
/// the end when it is missing; leading `NAME=value` words set environment
/// variables. The command's environment and folder carry over; its stdio
/// does not, so set that afterwards.
pub fn wrap(template: &str, cmd: Command) -> Result<Command> {
    let template = template.trim();
    if template.is_empty() {
        return Ok(cmd);
    }
    let words =
        shlex::split(template).ok_or_else(|| Error::BadLaunchCommand(template.to_owned()))?;
    let std = cmd.as_std();
    let inner: Vec<OsString> = std::iter::once(std.get_program())
        .chain(std.get_args())
        .map(ToOwned::to_owned)
        .collect();

    let mut env = Vec::new();
    let mut argv: Vec<OsString> = Vec::new();
    let mut replaced = false;
    for word in words {
        if argv.is_empty()
            && !replaced
            && let Some((name, value)) = assignment(&word)
        {
            env.push((name.to_owned(), value.to_owned()));
        } else if word == "%command%" {
            argv.extend(inner.iter().cloned());
            replaced = true;
        } else {
            argv.push(word.into());
        }
    }
    if !replaced {
        argv.extend(inner);
    }

    let mut out = Command::new(&argv[0]);
    out.args(&argv[1..]);
    for (key, value) in std.get_envs() {
        match value {
            Some(value) => out.env(key, value),
            None => out.env_remove(key),
        };
    }
    for (key, value) in env {
        out.env(key, value);
    }
    if let Some(dir) = std.get_current_dir() {
        out.current_dir(dir);
    }
    Ok(out)
}

/// Splits `NAME=value` when NAME is a valid variable name.
fn assignment(word: &str) -> Option<(&str, &str)> {
    let (name, value) = word.split_once('=')?;
    valid_name(name).then_some((name, value))
}

pub fn valid_name(name: &str) -> bool {
    let mut chars = name.chars();
    chars
        .next()
        .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// Reads `NAME=value` lines; blank lines and `#` comments are skipped.
pub fn parse_env(text: &str) -> Result<BTreeMap<String, String>> {
    let mut env = BTreeMap::new();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let line = line.strip_prefix("export ").unwrap_or(line).trim_start();
        let (name, value) = line
            .split_once('=')
            .filter(|(name, _)| valid_name(name))
            .ok_or_else(|| Error::BadEnvLine(line.to_owned()))?;
        env.insert(name.to_owned(), value.to_owned());
    }
    Ok(env)
}

pub fn format_env(env: &BTreeMap<String, String>) -> String {
    env.iter().map(|(k, v)| format!("{k}={v}\n")).collect()
}

// Running Wine commands and capturing what they print.

/// What a command printed, and how it ended.
#[derive(Debug, Clone)]
pub struct Captured {
    /// `None` if it was stopped for taking too long.
    pub status: Option<ExitStatus>,
    /// The output, with a note where its middle was left out to keep it
    /// short.
    pub output: String,
}

impl Captured {
    pub fn timed_out(&self) -> bool {
        self.status.is_none()
    }
}

/// Runs a command with its output going to a file, never a pipe: Wine's
/// background processes inherit the pipe and reading it would wait for
/// them too. A command still running after `timeout` is killed. Output past
/// `max_bytes` loses its middle.
pub async fn capture(mut cmd: Command, timeout: Duration, max_bytes: u64) -> Result<Captured> {
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let dir = Dirs::get().cache.join("capture");
    std::fs::create_dir_all(&dir).at(&dir)?;
    let path = dir.join(format!(
        "{}-{}.log",
        std::process::id(),
        COUNTER.fetch_add(1, Ordering::Relaxed)
    ));
    let file = std::fs::File::create(&path).at(&path)?;
    let program = PathBuf::from(cmd.as_std().get_program());
    let spawned = cmd
        .stdin(Stdio::null())
        .stdout(file.try_clone().at(&path)?)
        .stderr(file)
        .kill_on_drop(true)
        .spawn();
    let result = async {
        let mut child = spawned.map_err(|source| Error::Spawn { program, source })?;
        let status = match tokio::time::timeout(timeout, child.wait()).await {
            Ok(status) => Some(status.at(&path)?),
            Err(_) => {
                let _ = child.kill().await;
                None
            }
        };
        let output = read_capped(&path, max_bytes)?;
        Ok(Captured { status, output })
    }
    .await;
    let _ = std::fs::remove_file(&path);
    result
}

/// A file's text, with its middle left out if it is over `max` bytes.
fn read_capped(path: &Path, max: u64) -> Result<String> {
    let mut file = std::fs::File::open(path).at(path)?;
    let len = file.metadata().at(path)?.len();
    let text = |bytes: &[u8]| String::from_utf8_lossy(bytes).replace('\r', "");
    if len <= max {
        let mut bytes = Vec::new();
        file.read_to_end(&mut bytes).at(path)?;
        return Ok(text(&bytes));
    }
    let half = max / 2;
    let mut head = vec![0; half as usize];
    file.read_exact(&mut head).at(path)?;
    file.seek(SeekFrom::End(-(half as i64))).at(path)?;
    let mut tail = Vec::new();
    file.read_to_end(&mut tail).at(path)?;
    let cut = len - 2 * half;
    Ok(format!(
        "{}\n[… {cut} bytes left out …]\n{}",
        text(&head),
        text(&tail)
    ))
}

/// A `wine` command in the prefix whose own tracing is off, whatever the
/// settings say, so it prints only what the program does.
fn quiet(prefix: &Prefix) -> Command {
    let mut cmd = prefix.command();
    cmd.env("WINEDEBUG", "-all");
    cmd
}

// Processes.

/// A Windows process, as winedbg lists them.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct WinProcess {
    pub pid: u32,
    pub threads: u32,
    pub exe: String,
    /// The process that started it, if it is still running.
    pub parent: Option<u32>,
}

/// The Windows processes in the prefix, with `winedbg`'s `info proc`.
/// Starts Wine if the prefix is not running.
pub async fn windows_processes(prefix: &Prefix) -> Result<Vec<WinProcess>> {
    let mut cmd = quiet(prefix);
    cmd.args(["winedbg", "--command", "info proc"]);
    let out = capture(cmd, Duration::from_secs(60), 1 << 20).await?;
    if out.timed_out() {
        return Err(Error::Timeout("winedbg's process list"));
    }
    Ok(parse_info_proc(&out.output))
}

/// Parses lines like ` 00000120 34       \_ 'RobloxStudioBeta.exe'`, where
/// the `\_` is indented three spaces a level under its parent. winedbg's
/// own line, marked with `=`, is left out.
fn parse_info_proc(output: &str) -> Vec<WinProcess> {
    // Column where a top-level `\_` would start: flag, 8 digits, space,
    // 8 columns of threads, space.
    const TREE: usize = 19;
    let mut out = Vec::new();
    let mut parents: Vec<u32> = Vec::new();
    for line in output.lines() {
        let (Some(open), Some(close)) = (line.find('\''), line.rfind('\'')) else {
            continue;
        };
        if open >= close {
            continue;
        }
        let mut words = line[..open].split_whitespace();
        let (Some(pid), Some(threads)) = (words.next(), words.next()) else {
            continue;
        };
        let pid = pid.trim_start_matches(['>', '=']);
        let (Ok(pid), Ok(threads)) = (u32::from_str_radix(pid, 16), threads.parse()) else {
            continue;
        };
        let depth = match line[..open].find("\\_") {
            Some(at) => at.saturating_sub(TREE) / 3 + 1,
            None => 0,
        };
        parents.truncate(depth);
        let parent = depth.checked_sub(1).and_then(|d| parents.get(d).copied());
        parents.push(pid);
        if line.starts_with('=') {
            continue;
        }
        out.push(WinProcess {
            pid,
            threads,
            exe: line[open + 1..close].to_owned(),
            parent,
        });
    }
    out
}

/// The Windows process running `exe` (Studio's by default); the one with
/// the most threads if there are several.
pub async fn find_process(prefix: &Prefix, exe: Option<&str>) -> Result<WinProcess> {
    let exe = exe.unwrap_or(STUDIO_PROCESS);
    windows_processes(prefix)
        .await?
        .into_iter()
        .filter(|p| p.exe.eq_ignore_ascii_case(exe))
        .max_by_key(|p| p.threads)
        .ok_or_else(|| Error::NoSuchProcess(exe.to_owned()))
}

/// A Linux process belonging to the prefix.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct UnixProcess {
    pub pid: u32,
    /// Its command line; Wine sets a Windows program's to its Windows path.
    pub command: String,
}

/// Every process of this user whose `WINEPREFIX` is the prefix: Windows
/// programs, `wineserver`, and wrappers from a launch command. Read from
/// `/proc`, without starting Wine.
pub fn unix_processes(prefix_root: &Path) -> Vec<UnixProcess> {
    let Ok(entries) = std::fs::read_dir("/proc") else {
        return Vec::new();
    };
    let mut wanted = b"WINEPREFIX=".to_vec();
    wanted.extend_from_slice(prefix_root.as_os_str().as_encoded_bytes());
    let mut out: Vec<UnixProcess> = entries
        .flatten()
        .filter_map(|e| {
            let pid: u32 = e.file_name().to_str()?.parse().ok()?;
            let environ = std::fs::read(e.path().join("environ")).ok()?;
            let ours = environ
                .split(|&b| b == 0)
                .any(|var| var.strip_suffix(b"/").unwrap_or(var) == wanted.as_slice());
            if !ours {
                return None;
            }
            let cmdline = std::fs::read(e.path().join("cmdline")).ok()?;
            let command = String::from_utf8_lossy(&cmdline)
                .split('\0')
                .filter(|s| !s.is_empty())
                .collect::<Vec<_>>()
                .join(" ");
            Some(UnixProcess { pid, command })
        })
        .collect();
    out.sort_by_key(|p| p.pid);
    out
}

/// Whether Studio is running in the prefix, from `/proc`.
pub fn studio_running(prefix_root: &Path) -> bool {
    unix_processes(prefix_root).iter().any(|p| {
        p.command
            .to_ascii_lowercase()
            .contains(&STUDIO_PROCESS.to_ascii_lowercase())
    })
}

// winedbg.

/// Attaches winedbg to a process, runs `commands` (such as `bt all` or
/// `info share`), and detaches. With no process, runs them on their own,
/// as for `info proc`.
pub async fn winedbg(
    prefix: &Prefix,
    pid: Option<u32>,
    commands: &[String],
    timeout: Duration,
    max_bytes: u64,
) -> Result<Captured> {
    let mut cmd = quiet(prefix);
    cmd.args(["winedbg", "--command"]).arg(commands.join("\n"));
    if let Some(pid) = pid {
        cmd.arg(format!("{pid:#x}"));
    }
    capture(cmd, timeout, max_bytes).await
}

/// Opens winedbg in a Wine console window for a person to use, attached
/// to `pid` if given. Attaching pauses the process until `cont`.
pub fn winedbg_console(prefix: &Prefix, pid: Option<u32>) -> Result<()> {
    let mut cmd = quiet(prefix);
    cmd.args(["wineconsole", "winedbg"]);
    if let Some(pid) = pid {
        cmd.arg(format!("{pid:#x}"));
    }
    let log = Dirs::get().logs().join("winedbg.log");
    let (stdout, stderr) = crate::launcher::log_files(&log, false)?;
    let mut child = cmd
        .stdin(Stdio::null())
        .stdout(stdout)
        .stderr(stderr)
        .spawn()
        .map_err(|source| Error::Spawn {
            program: prefix.runtime().wine().to_owned(),
            source,
        })?;
    tokio::spawn(async move {
        let _ = child.wait().await;
    });
    Ok(())
}

/// A gdb remote server for a process, started with `winedbg --gdb`.
#[derive(Debug, Clone, serde::Serialize)]
pub struct GdbServer {
    pub port: u16,
    /// The Linux pid of the winedbg serving it.
    pub server_pid: Option<u32>,
    pub log: PathBuf,
}

/// Starts `winedbg --gdb --no-start` on a process and waits until it
/// listens. It serves one gdb connection; the process is paused while gdb
/// has it stopped, and ends if the server is killed while attached.
pub async fn gdb_server(prefix: &Prefix, pid: u32) -> Result<GdbServer> {
    let log = Dirs::get().logs().join(format!("gdbserver-{pid:x}.log"));
    let (stdout, stderr) = crate::launcher::log_files(&log, true)?;
    let mut cmd = quiet(prefix);
    cmd.args(["winedbg", "--gdb", "--no-start"])
        .arg(format!("{pid:#x}"));
    let mut child = cmd
        .stdin(Stdio::null())
        .stdout(stdout)
        .stderr(stderr)
        .kill_on_drop(false)
        .process_group(0)
        .spawn()
        .map_err(|source| Error::Spawn {
            program: prefix.runtime().wine().to_owned(),
            source,
        })?;
    let server_pid = child.id();
    let deadline = tokio::time::Instant::now() + Duration::from_secs(60);
    loop {
        let text = std::fs::read_to_string(&log).unwrap_or_default();
        if let Some(port) = text
            .lines()
            .find_map(|l| l.trim().strip_prefix("target remote localhost:"))
            .and_then(|p| p.trim().parse().ok())
        {
            tokio::spawn(async move {
                let _ = child.wait().await;
            });
            return Ok(GdbServer {
                port,
                server_pid,
                log,
            });
        }
        if let Ok(Some(_)) = child.try_wait() {
            return Err(Error::GdbServer(text.trim().to_owned()));
        }
        if tokio::time::Instant::now() >= deadline {
            let _ = child.kill().await;
            return Err(Error::Timeout("winedbg's gdb server"));
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
}

// Logs.

/// A file in the logs folder.
#[derive(Debug, Clone, serde::Serialize)]
pub struct LogFile {
    pub name: String,
    pub size: u64,
    /// Seconds since the Unix epoch.
    pub modified: Option<u64>,
}

pub fn list_logs() -> Vec<LogFile> {
    let Ok(entries) = std::fs::read_dir(Dirs::get().logs()) else {
        return Vec::new();
    };
    let mut logs: Vec<LogFile> = entries
        .flatten()
        .filter_map(|e| {
            let meta = e.metadata().ok().filter(|m| m.is_file())?;
            Some(LogFile {
                name: e.file_name().into_string().ok()?,
                size: meta.len(),
                modified: meta
                    .modified()
                    .ok()
                    .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                    .map(|d| d.as_secs()),
            })
        })
        .collect();
    logs.sort_by_key(|l| std::cmp::Reverse(l.modified));
    logs
}

/// A log file by name, refusing anything outside the logs folder.
pub fn log_path(name: &str) -> Result<PathBuf> {
    if name.is_empty() || name.contains('/') || name.starts_with('.') {
        return Err(Error::NoSuchLog(name.to_owned()));
    }
    let path = Dirs::get().logs().join(name);
    if !path.is_file() {
        return Err(Error::NoSuchLog(name.to_owned()));
    }
    Ok(path)
}

/// Part of a log.
#[derive(Debug, Clone, serde::Serialize)]
pub struct LogChunk {
    pub text: String,
    /// Where `text` starts in the file, in bytes, when read from an offset.
    pub start: Option<u64>,
    /// Where it ends: pass it as the next `offset` to read what follows.
    pub end: u64,
    pub size: u64,
    /// For a tail, earlier lines that matched but were left out to stay
    /// under the limits. Reads from an offset page with `end` instead.
    pub omitted_lines: usize,
}

/// How far back a tail looks; logs with `WINEDEBUG` traces get huge.
const TAIL_WINDOW: u64 = 32 << 20;

/// Reads a log: from `offset` onwards when given (up to `max_bytes`, ending
/// at a line end), or else its last `tail_lines` lines. With `contains`,
/// only lines containing that text count.
pub fn read_log(
    path: &Path,
    offset: Option<u64>,
    tail_lines: usize,
    max_bytes: usize,
    contains: Option<&str>,
) -> Result<LogChunk> {
    let mut file = std::fs::File::open(path).at(path)?;
    let size = file.metadata().at(path)?.len();
    let keep = |line: &str| contains.is_none_or(|c| line.contains(c));

    if let Some(offset) = offset {
        let start = offset.min(size);
        // Without a filter the window is the output; with one, look further.
        let window = if contains.is_some() {
            TAIL_WINDOW
        } else {
            max_bytes as u64
        };
        file.seek(SeekFrom::Start(start)).at(path)?;
        let mut bytes = Vec::new();
        file.by_ref()
            .take(window)
            .read_to_end(&mut bytes)
            .at(path)?;
        // Stop at the last full line, unless that is all there is.
        let at_eof = start + bytes.len() as u64 >= size;
        if !at_eof && let Some(nl) = bytes.iter().rposition(|&b| b == b'\n') {
            bytes.truncate(nl + 1);
        }
        let mut text = String::new();
        let mut end = start;
        for line in bytes.split_inclusive(|&b| b == b'\n') {
            let line_text = String::from_utf8_lossy(line);
            let kept = keep(&line_text);
            if kept && !text.is_empty() && text.len() + line_text.len() > max_bytes {
                // Full: the next read starts at this line.
                break;
            }
            end += line.len() as u64;
            if kept {
                text.push_str(&line_text);
            }
        }
        return Ok(LogChunk {
            text,
            start: Some(start),
            end,
            size,
            omitted_lines: 0,
        });
    }

    let start = size.saturating_sub(TAIL_WINDOW);
    file.seek(SeekFrom::Start(start)).at(path)?;
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes).at(path)?;
    let mut text = String::from_utf8_lossy(&bytes).into_owned();
    if start > 0
        && let Some(nl) = text.find('\n')
    {
        // The first line is probably cut.
        text.drain(..=nl);
    }
    let matching: Vec<&str> = text.lines().filter(|l| keep(l)).collect();
    let mut shown: Vec<&str> = Vec::new();
    let mut bytes_used = 0;
    for line in matching.iter().rev().take(tail_lines) {
        if bytes_used + line.len() + 1 > max_bytes && !shown.is_empty() {
            break;
        }
        bytes_used += line.len() + 1;
        shown.push(line);
    }
    let omitted = matching.len() - shown.len();
    shown.reverse();
    let mut out = shown.join("\n");
    if !out.is_empty() {
        out.push('\n');
    }
    Ok(LogChunk {
        text: out,
        start: None,
        end: size,
        size,
        omitted_lines: omitted,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn argv(cmd: &Command) -> Vec<String> {
        let std = cmd.as_std();
        std::iter::once(std.get_program())
            .chain(std.get_args())
            .map(|s| s.to_string_lossy().into_owned())
            .collect()
    }

    fn env_of(cmd: &Command, key: &str) -> Option<Option<String>> {
        cmd.as_std()
            .get_envs()
            .find(|(k, _)| *k == key)
            .map(|(_, v)| v.map(|v| v.to_string_lossy().into_owned()))
    }

    fn wine() -> Command {
        let mut cmd = Command::new("/opt/wine/bin/wine");
        cmd.arg("C:\\Studio.exe")
            .arg("-arg")
            .env("WINEPREFIX", "/p")
            .env_remove("DISPLAY")
            .current_dir("/tmp");
        cmd
    }

    #[test]
    fn wrapping() {
        assert_eq!(argv(&wrap("", wine()).unwrap()), argv(&wine()));

        let cmd = wrap("strace -f -o '/tmp/a b.log' %command% --extra", wine()).unwrap();
        assert_eq!(
            argv(&cmd),
            [
                "strace",
                "-f",
                "-o",
                "/tmp/a b.log",
                "/opt/wine/bin/wine",
                "C:\\Studio.exe",
                "-arg",
                "--extra"
            ]
        );
        assert_eq!(env_of(&cmd, "WINEPREFIX"), Some(Some("/p".into())));
        assert_eq!(env_of(&cmd, "DISPLAY"), Some(None));
        assert_eq!(cmd.as_std().get_current_dir(), Some(Path::new("/tmp")));

        let cmd = wrap("WINEDEBUG=+seh,+tid gamemoderun", wine()).unwrap();
        assert_eq!(argv(&cmd)[..2], ["gamemoderun", "/opt/wine/bin/wine"]);
        assert_eq!(env_of(&cmd, "WINEDEBUG"), Some(Some("+seh,+tid".into())));

        // Only assignments: Wine itself, with them.
        let cmd = wrap("A=1 %command%", wine()).unwrap();
        assert_eq!(argv(&cmd), argv(&wine()));
        assert_eq!(env_of(&cmd, "A"), Some(Some("1".into())));

        // An assignment after the program is an argument.
        let cmd = wrap("env A=1", wine()).unwrap();
        assert_eq!(argv(&cmd)[..2], ["env", "A=1"]);

        assert!(wrap("strace 'unclosed", wine()).is_err());
    }

    #[test]
    fn env_text() {
        let env =
            parse_env("# traces\nWINEDEBUG=+seh,+tid\n\nexport DXVK_HUD=fps\nX=a=b\n").unwrap();
        assert_eq!(env["WINEDEBUG"], "+seh,+tid");
        assert_eq!(env["DXVK_HUD"], "fps");
        assert_eq!(env["X"], "a=b");
        assert_eq!(parse_env(&format_env(&env)).unwrap(), env);
        assert!(parse_env("no equals sign").is_err());
        assert!(parse_env("1A=b").is_err());
    }

    #[test]
    fn info_proc() {
        let out = " pid      threads  executable (all id:s are in hex)\n\
                    \x2000000020 4        'services.exe'\n\
                    \x2000000038 7        \\_ 'winedevice.exe'\n\
                    \x2000000060 3           \\_ 'plugplay.exe'\n\
                    \x2000000100 52       \\_ 'RobloxStudioBeta.exe'\n\
                    =00000200 1        'winedbg.exe'\n\
                    >00000300 2        'explorer.exe'\n";
        let procs = parse_info_proc(out);
        let find = |exe: &str| procs.iter().find(|p| p.exe == exe).unwrap();
        assert_eq!(procs.len(), 5);
        assert_eq!(find("services.exe").parent, None);
        assert_eq!(find("winedevice.exe").parent, Some(0x20));
        assert_eq!(find("plugplay.exe").parent, Some(0x38));
        assert_eq!(find("RobloxStudioBeta.exe").parent, Some(0x20));
        assert_eq!(find("RobloxStudioBeta.exe").threads, 52);
        assert_eq!(find("explorer.exe").pid, 0x300);
    }

    #[test]
    fn log_reading() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("studio.log");
        let text: String = (0..100).map(|i| format!("line {i}\n")).collect();
        std::fs::write(&path, &text).unwrap();

        let tail = read_log(&path, None, 3, 1 << 20, None).unwrap();
        assert_eq!(tail.text, "line 97\nline 98\nline 99\n");
        assert_eq!(tail.end, text.len() as u64);
        assert_eq!(tail.omitted_lines, 97);

        let tail = read_log(&path, None, 2, 1 << 20, Some("line 5")).unwrap();
        assert_eq!(tail.text, "line 58\nline 59\n");

        // Paging from an offset stops at a line end and says where.
        let page = read_log(&path, Some(0), 0, 20, None).unwrap();
        assert_eq!(page.text, "line 0\nline 1\n");
        let next = read_log(&path, Some(page.end), 0, 20, None).unwrap();
        assert!(next.text.starts_with("line 2\n"));

        let found = read_log(&path, Some(0), 0, 1 << 20, Some("line 9")).unwrap();
        assert_eq!(found.text.lines().count(), 11);
        assert_eq!(found.end, text.len() as u64);
    }
}
