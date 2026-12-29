//! Running as a Flatpak.
//!
//! Every `flatpak run` gets a sandbox with its own process IDs, while Wine
//! needs all the programs in a prefix to see each other: a second sandbox
//! would find the first one's `wineserver` through the shared `/tmp`, but
//! neither could make sense of the other's processes. So the first Jenever
//! leaves a small agent behind in its sandbox, and later ones (a sign-in
//! link, an MCP client, `jenever stop`) hand it their arguments and their
//! stdin, stdout and stderr instead of running themselves.
//!
//! The agent listens on a socket in `$XDG_RUNTIME_DIR/app/<app ID>`, which
//! the sandboxes of one app share, and leaves once nothing else runs in its
//! sandbox.

use std::ffi::OsString;
use std::io::{self, IoSlice, IoSliceMut, Read, Write};
use std::mem::MaybeUninit;
use std::os::fd::{AsFd, OwnedFd};
use std::os::unix::net::{UnixListener, UnixStream};
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use rustix::net::{
    RecvAncillaryBuffer, RecvAncillaryMessage, RecvFlags, SendAncillaryBuffer,
    SendAncillaryMessage, SendFlags,
};
use serde::{Deserialize, Serialize};

/// The hidden command that runs the agent, with the listening socket as its
/// stdin.
pub const AGENT_COMMAND: &str = "flatpak-agent";
/// Set for commands the agent runs, which are already in the right sandbox.
const FORWARDED: &str = "JENEVER_FORWARDED";
/// Variables that belong to one invocation rather than to the sandbox.
const FORWARDED_ENV: [&str; 4] = [
    "XDG_ACTIVATION_TOKEN",
    "DESKTOP_STARTUP_ID",
    "RUST_LOG",
    "WINEDEBUG",
];
/// How often the agent looks whether it is still needed, and whether a
/// command it runs has ended.
const POLL: Duration = Duration::from_millis(100);
/// Far more than any command line; guards against garbage.
const MAX_REQUEST: u32 = 16 << 20;

/// The app ID, when running as a Flatpak.
pub fn app_id() -> Option<&'static str> {
    static ID: OnceLock<Option<String>> = OnceLock::new();
    ID.get_or_init(|| {
        Path::new("/.flatpak-info")
            .exists()
            .then(|| std::env::var("FLATPAK_ID").ok())
            .flatten()
    })
    .as_deref()
}

/// A command for the sandbox that is already running.
#[derive(Debug, PartialEq, Serialize, Deserialize)]
struct Request {
    args: Vec<OsString>,
    dir: Option<PathBuf>,
    env: Vec<(String, OsString)>,
}

/// Runs this command in the app's running sandbox, if there is one, and
/// returns its exit code. Otherwise this becomes the sandbox others use, and
/// the caller carries on. Does nothing outside Flatpak.
pub fn forward() -> io::Result<Option<u8>> {
    let Some(id) = app_id() else {
        return Ok(None);
    };
    if std::env::var_os(FORWARDED).is_some() {
        return Ok(None);
    }
    let dir = std::env::var_os("XDG_RUNTIME_DIR")
        .map(PathBuf::from)
        .ok_or_else(|| io::Error::other("XDG_RUNTIME_DIR is not set"))?
        .join("app")
        .join(id);
    std::fs::create_dir_all(&dir)?;

    // Held while finding out who is first, so two started together agree,
    // and by an agent about to leave.
    let lock = lock(&dir)?;
    match UnixStream::connect(socket_path(&dir)) {
        Ok(stream) => {
            drop(lock);
            let request = Request {
                args: std::env::args_os().skip(1).collect(),
                dir: std::env::current_dir().ok(),
                env: FORWARDED_ENV
                    .iter()
                    .filter_map(|&k| Some((k.to_owned(), std::env::var_os(k)?)))
                    .collect(),
            };
            send(&stream, &request)?;
            let mut code = [0; 1];
            (&stream).read_exact(&mut code)?;
            Ok(Some(code[0]))
        }
        Err(_) => {
            let listener = listen(&dir)?;
            // Its own process group and no stdio, so it outlives this
            // command and keeps nobody's pipes open.
            Command::new(std::env::current_exe()?)
                .arg(AGENT_COMMAND)
                .arg(&dir)
                .stdin(OwnedFd::from(listener))
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .process_group(0)
                .spawn()?;
            Ok(None)
        }
    }
}

fn socket_path(dir: &Path) -> PathBuf {
    dir.join("jenever.sock")
}

fn lock(dir: &Path) -> io::Result<std::fs::File> {
    let file = std::fs::File::create(dir.join("jenever.lock"))?;
    file.lock()?;
    Ok(file)
}

/// Listens in place of any socket a killed sandbox left behind.
fn listen(dir: &Path) -> io::Result<UnixListener> {
    let path = socket_path(dir);
    match std::fs::remove_file(&path) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e),
        _ => {}
    }
    UnixListener::bind(path)
}

/// Runs the agent on the socket at stdin until the sandbox is otherwise
/// empty.
pub fn agent(dir: &Path) -> io::Result<()> {
    let listener = UnixListener::from(io::stdin().as_fd().try_clone_to_owned()?);
    let exe = std::env::current_exe()?;
    serve(&listener, dir, exe, others_running)
}

fn serve(
    listener: &UnixListener,
    dir: &Path,
    exe: PathBuf,
    needed: impl Fn() -> bool,
) -> io::Result<()> {
    listener.set_nonblocking(true)?;
    // Each command being answered holds a clone: between being accepted and
    // being started, it has no process to show for itself.
    let answering = Arc::new(());
    let accept = || match listener.accept() {
        Ok((stream, _)) => {
            let exe = exe.clone();
            let guard = answering.clone();
            std::thread::spawn(move || {
                let _guard = guard;
                if let Err(e) = answer(stream, &exe) {
                    tracing::warn!("a forwarded command: {e}");
                }
            });
            Ok(true)
        }
        Err(e) if e.kind() == io::ErrorKind::WouldBlock => Ok(false),
        Err(e) => Err(e),
    };
    loop {
        if accept()? {
            continue;
        }
        if Arc::strong_count(&answering) == 1 && !needed() {
            // Whoever connected before this has the lock is still waiting to
            // be accepted; whoever comes after finds no socket.
            let _lock = lock(dir)?;
            if !accept()? {
                return std::fs::remove_file(socket_path(dir));
            }
        }
        std::thread::sleep(POLL);
    }
}

/// Whether the sandbox has processes besides its init and this one.
fn others_running() -> bool {
    let Ok(entries) = std::fs::read_dir("/proc") else {
        return false;
    };
    entries
        .flatten()
        .filter_map(|e| e.file_name().to_str()?.parse::<u32>().ok())
        .any(|pid| pid != 1 && pid != std::process::id() && !is_zombie(pid))
}

fn is_zombie(pid: u32) -> bool {
    // The state follows the name, which is in brackets and may hold any
    // character. A process that has gone counts as well.
    std::fs::read_to_string(format!("/proc/{pid}/stat")).map_or(true, |stat| {
        stat.rsplit_once(") ")
            .is_some_and(|(_, rest)| rest.starts_with('Z'))
    })
}

/// Runs one forwarded command and reports its exit code. If the other end
/// goes first, the command is asked to stop, as closing a terminal would.
fn answer(mut stream: UnixStream, exe: &Path) -> io::Result<()> {
    stream.set_nonblocking(false)?;
    let (request, [stdin, stdout, stderr]) = receive(&stream)?;
    let mut command = Command::new(exe);
    command
        .args(&request.args)
        .envs(request.env)
        .env(FORWARDED, "1")
        .stdin(stdin)
        .stdout(stdout)
        .stderr(stderr)
        .process_group(0);
    if let Some(dir) = request.dir.filter(|d| d.is_dir()) {
        command.current_dir(dir);
    }
    let mut child = command.spawn()?;
    // Lets go of the caller's stdio.
    drop(command);

    stream.set_read_timeout(Some(POLL))?;
    let mut buf = [0; 1];
    let status = loop {
        if let Some(status) = child.try_wait()? {
            break status;
        }
        match stream.read(&mut buf) {
            Err(e)
                if matches!(
                    e.kind(),
                    io::ErrorKind::WouldBlock
                        | io::ErrorKind::TimedOut
                        | io::ErrorKind::Interrupted
                ) => {}
            _ => {
                let pid = rustix::process::Pid::from_child(&child);
                rustix::process::kill_process(pid, rustix::process::Signal::TERM)?;
                child.wait()?;
                return Ok(());
            }
        }
    };
    let code = status
        .code()
        .unwrap_or_else(|| 128 + status.signal().unwrap_or(0));
    stream.write_all(&[code as u8])
}

/// Sends a request, with this process's stdin, stdout and stderr attached to
/// its length.
fn send(mut stream: &UnixStream, request: &Request) -> io::Result<()> {
    let body = serde_json::to_vec(request)?;
    let length = u32::try_from(body.len())
        .map_err(io::Error::other)?
        .to_le_bytes();
    let (stdin, stdout, stderr) = (io::stdin(), io::stdout(), io::stderr());
    let fds = [stdin.as_fd(), stdout.as_fd(), stderr.as_fd()];
    let mut space = [MaybeUninit::uninit(); rustix::cmsg_space!(ScmRights(3))];
    let mut control = SendAncillaryBuffer::new(&mut space);
    control.push(SendAncillaryMessage::ScmRights(&fds));
    let sent = rustix::net::sendmsg(
        stream,
        &[IoSlice::new(&length)],
        &mut control,
        SendFlags::empty(),
    )?;
    stream.write_all(&length[sent..])?;
    stream.write_all(&body)
}

fn receive(mut stream: &UnixStream) -> io::Result<(Request, [OwnedFd; 3])> {
    let mut length = [0; 4];
    let mut space = [MaybeUninit::uninit(); rustix::cmsg_space!(ScmRights(3))];
    let mut control = RecvAncillaryBuffer::new(&mut space);
    let received = rustix::net::recvmsg(
        stream,
        &mut [IoSliceMut::new(&mut length)],
        &mut control,
        RecvFlags::CMSG_CLOEXEC,
    )?
    .bytes;
    let fds: Vec<OwnedFd> = control
        .drain()
        .filter_map(|message| match message {
            RecvAncillaryMessage::ScmRights(fds) => Some(fds),
            _ => None,
        })
        .flatten()
        .collect();
    let fds = fds
        .try_into()
        .map_err(|_| io::Error::other("a request without its stdio"))?;
    stream.read_exact(&mut length[received..])?;
    let length = u32::from_le_bytes(length);
    if length > MAX_REQUEST {
        return Err(io::Error::other("a request that is too long"));
    }
    let mut body = vec![0; length as usize];
    stream.read_exact(&mut body)?;
    Ok((serde_json::from_slice(&body)?, fds))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicBool, Ordering};

    fn shell(script: &str) -> Request {
        Request {
            args: vec!["-c".into(), script.into()],
            dir: Some("/usr".into()),
            env: vec![("RUST_LOG".into(), "forwarded".into())],
        }
    }

    #[test]
    fn requests_carry_arguments_and_stdio() {
        let (a, b) = UnixStream::pair().unwrap();
        let request = shell("true");
        send(&a, &request).unwrap();
        let (received, _fds) = receive(&b).unwrap();
        assert_eq!(received, request);
    }

    #[test]
    fn serves_commands_until_it_is_not_needed() {
        let dir = tempfile::tempdir().unwrap();
        let listener = listen(dir.path()).unwrap();
        let needed = Arc::new(AtomicBool::new(true));
        let agent = std::thread::spawn({
            let (needed, dir) = (needed.clone(), dir.path().to_owned());
            move || {
                serve(&listener, &dir, "/bin/sh".into(), || {
                    needed.load(Ordering::Relaxed)
                })
            }
        });

        let run = |script: &str| {
            let stream = UnixStream::connect(socket_path(dir.path())).unwrap();
            send(&stream, &shell(script)).unwrap();
            let mut code = [0; 1];
            (&stream).read_exact(&mut code).unwrap();
            code[0]
        };
        assert_eq!(run("exit 7"), 7);
        assert_eq!(run(r#"test "$PWD $RUST_LOG" = "/usr forwarded""#), 0);
        assert_eq!(run("kill -TERM $$"), 128 + 15);

        // A caller that goes away takes its command with it.
        let marker = dir.path().join("stopped");
        let stream = UnixStream::connect(socket_path(dir.path())).unwrap();
        let script = format!(
            "trap 'touch {0}; exit' TERM; touch {0}.ready; while :; do sleep 0.05; done",
            marker.display()
        );
        send(&stream, &shell(&script)).unwrap();
        let wait_for = |path: &Path| {
            for _ in 0..200 {
                if path.exists() {
                    return true;
                }
                std::thread::sleep(Duration::from_millis(25));
            }
            false
        };
        assert!(wait_for(&dir.path().join("stopped.ready")));
        drop(stream);
        assert!(wait_for(&marker));

        needed.store(false, Ordering::Relaxed);
        agent.join().unwrap().unwrap();
        assert!(!socket_path(dir.path()).exists());
    }

    #[test]
    fn accepted_commands_are_finished_first() {
        let dir = tempfile::tempdir().unwrap();
        let listener = listen(dir.path()).unwrap();
        let stream = UnixStream::connect(socket_path(dir.path())).unwrap();
        // Nothing else keeps the agent, and the request comes late.
        let agent = std::thread::spawn({
            let dir = dir.path().to_owned();
            move || serve(&listener, &dir, "/bin/sh".into(), || false)
        });
        std::thread::sleep(3 * POLL);
        send(&stream, &shell("sleep 0.3; exit 3")).unwrap();
        let mut code = [0; 1];
        (&stream).read_exact(&mut code).unwrap();
        assert_eq!(code[0], 3);
        agent.join().unwrap().unwrap();
    }

    #[test]
    fn a_stale_socket_is_replaced() {
        let dir = tempfile::tempdir().unwrap();
        drop(listen(dir.path()).unwrap());
        assert!(UnixStream::connect(socket_path(dir.path())).is_err());
        let _listener = listen(dir.path()).unwrap();
        assert!(UnixStream::connect(socket_path(dir.path())).is_ok());
    }
}
