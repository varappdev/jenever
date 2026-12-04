//! Runs against a real Wine. Ignored by default; run with
//! `cargo test -p jenever-wine -- --ignored`. Uses `wine` from PATH, or the
//! build named by `JENEVER_TEST_WINE`.

use std::process::Stdio;

use jenever_wine::{
    Arch, CreateOptions, DllMode, InstallScope, KnownFolder, Prefix, WindowsVersion, WineRuntime,
};

fn runtime() -> WineRuntime {
    match std::env::var_os("JENEVER_TEST_WINE") {
        Some(path) => WineRuntime::from_path(path).unwrap(),
        None => WineRuntime::system().unwrap(),
    }
}

/// Runs a Windows command line in the prefix and returns its output. The
/// output goes through a file: Wine's background processes inherit pipes
/// and would hold them open.
async fn output(prefix: &Prefix, args: &[&str]) -> String {
    let file = prefix.root().join("out.txt");
    let status = prefix
        .command()
        .args(args)
        .stdin(Stdio::null())
        .stdout(std::fs::File::create(&file).unwrap())
        .stderr(Stdio::null())
        .status()
        .await
        .unwrap();
    assert!(status.success());
    std::fs::read_to_string(&file).unwrap()
}

#[tokio::test]
#[ignore = "needs Wine"]
async fn full_cycle() {
    let dir = tempfile::tempdir().unwrap();
    let prefix = Prefix::new(dir.path().join("pfx"), runtime());
    assert!(!prefix.is_initialised());

    prefix.create(&CreateOptions::default()).await.unwrap();
    assert!(prefix.is_initialised());
    assert!(!prefix.is_running(), "create waits for wineserver to exit");
    assert_eq!(prefix.arch().unwrap(), Some(Arch::Win64));

    // The environment built from the registry matches what Wine gives a
    // 64-bit program, for every variable it includes.
    let snap = prefix.snapshot().unwrap();
    let set = output(&prefix, &["cmd", "/c", "set"]).await;
    let real: Vec<(&str, &str)> = set
        .lines()
        .filter_map(|l| l.trim_end_matches('\r').split_once('='))
        .collect();
    let mut checked = 0;
    for (name, value) in snap.environment().iter() {
        let real = real
            .iter()
            .find(|(n, _)| n.eq_ignore_ascii_case(name))
            .unwrap_or_else(|| panic!("{name} is not in the real environment"));
        assert_eq!(value, real.1, "{name}");
        checked += 1;
    }
    assert!(checked > 25, "only {checked} variables");

    // Paths, with and without variables.
    let user = snap.user().unwrap().to_owned();
    let local = snap.to_unix(r"%LOCALAPPDATA%\Roblox").unwrap();
    assert_eq!(
        local,
        prefix
            .drive_c()
            .join(format!("users/{user}/AppData/Local/Roblox"))
    );
    assert_eq!(
        snap.known_folder(KnownFolder::LocalAppData).unwrap(),
        local.parent().unwrap()
    );
    assert_eq!(
        snap.to_windows(&local).unwrap(),
        format!(r"C:\users\{user}\AppData\Local\Roblox")
    );
    assert_eq!(
        snap.known_folder(KnownFolder::System).unwrap(),
        prefix.drive_c().join("windows/system32")
    );
    assert!(snap.known_folder(KnownFolder::Programs).unwrap().is_dir());
    assert_eq!(
        prefix.to_unix(r"c:\WINDOWS\SYSTEM32\NOTEPAD.EXE").unwrap(),
        prefix.drive_c().join("windows/system32/notepad.exe")
    );

    // Settings round-trip through the registry.
    prefix
        .set_dll_overrides(&[
            ("d3d11", Some(DllMode::Native)),
            ("dxgi", Some(DllMode::Disabled)),
        ])
        .await
        .unwrap();
    prefix
        .set_windows_version(WindowsVersion::Win7)
        .await
        .unwrap();
    prefix.wait().await.unwrap();
    let snap = prefix.snapshot().unwrap();
    let overrides = snap.dll_overrides();
    assert!(
        overrides.contains(&("d3d11".into(), DllMode::Native)),
        "{overrides:?}"
    );
    assert!(
        overrides.contains(&("dxgi".into(), DllMode::Disabled)),
        "{overrides:?}"
    );
    assert_eq!(snap.windows_version(), Some(WindowsVersion::Win7));

    prefix.set_dll_overrides(&[("dxgi", None)]).await.unwrap();
    prefix
        .set_windows_version(WindowsVersion::Win10)
        .await
        .unwrap();
    prefix.wait().await.unwrap();
    let snap = prefix.snapshot().unwrap();
    assert!(!snap.dll_overrides().iter().any(|(d, _)| d == "dxgi"));
    assert_eq!(snap.windows_version(), Some(WindowsVersion::Win10));

    // An uninstall entry and a shortcut, made the way an installer would.
    let app_dir = prefix.drive_c().join("Program Files/Fake App");
    std::fs::create_dir_all(&app_dir).unwrap();
    std::fs::copy(
        prefix.drive_c().join("windows/system32/notepad.exe"),
        app_dir.join("FakeApp.exe"),
    )
    .unwrap();
    let mut reg = jenever_wine::registry::RegFile::new();
    reg.key(r"HKEY_CURRENT_USER\Software\Microsoft\Windows\CurrentVersion\Uninstall\fake-app")
        .set(
            "DisplayName",
            &jenever_wine::registry::Value::String("Fake App".into()),
        )
        .set(
            "DisplayVersion",
            &jenever_wine::registry::Value::String("1.2".into()),
        )
        .set(
            "DisplayIcon",
            &jenever_wine::registry::Value::String(
                r#""C:\Program Files\Fake App\FakeApp.exe",0"#.into(),
            ),
        )
        .set(
            "InstallLocation",
            &jenever_wine::registry::Value::ExpandString(r"%ProgramFiles%\Fake App".into()),
        );
    prefix.import_registry(&reg).await.unwrap();
    let programs_dir = snap.known_folder_windows(KnownFolder::Programs).unwrap();
    let vbs = prefix.drive_c().join("mk.vbs");
    std::fs::write(
        &vbs,
        format!(
            r#"Set sh = CreateObject("WScript.Shell")
Set lnk = sh.CreateShortcut("{programs_dir}\Fake App.lnk")
lnk.TargetPath = "C:\Program Files\Fake App\FakeApp.exe"
lnk.Arguments = "--flag"
lnk.WorkingDirectory = "C:\Program Files\Fake App"
lnk.Save
"#
        ),
    )
    .unwrap();
    prefix
        .run(["cscript", "//nologo", r"C:\mk.vbs"])
        .await
        .unwrap();
    prefix.wait().await.unwrap();

    let snap = prefix.snapshot().unwrap();
    let programs = snap.installed_programs();
    let fake = programs
        .iter()
        .find(|p| p.id == "fake-app")
        .expect("uninstall entry");
    assert_eq!(fake.name, "Fake App");
    assert_eq!(fake.version.as_deref(), Some("1.2"));
    assert_eq!(fake.scope, InstallScope::User);
    assert_eq!(fake.install_location.as_deref(), Some(app_dir.as_path()));
    assert_eq!(
        fake.icon.as_deref(),
        Some(app_dir.join("FakeApp.exe").as_path())
    );

    let shortcuts = snap.shortcuts();
    let link = shortcuts
        .iter()
        .find(|s| s.name == "Fake App")
        .expect("shortcut");
    assert_eq!(
        link.target.as_deref(),
        Some(app_dir.join("FakeApp.exe").as_path())
    );
    assert_eq!(link.working_dir.as_deref(), Some(app_dir.as_path()));
    assert_eq!(link.arguments.as_deref(), Some("--flag"));

    // Nothing leaked onto the Linux desktop.
    let leaked = std::fs::read_dir(dirs_data_home().join("applications"))
        .map(|d| {
            d.filter_map(|e| e.ok())
                .filter(|e| {
                    std::fs::read_to_string(e.path())
                        .is_ok_and(|s| s.contains(&*prefix.root().to_string_lossy()))
                })
                .count()
        })
        .unwrap_or(0);
    assert_eq!(leaked, 0, "winemenubuilder wrote desktop entries");

    // Lifecycle.
    let mut child = prefix
        .command()
        .args(["cmd", "/c", "ping", "-n", "30", "127.0.0.1"])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    for _ in 0..50 {
        if prefix.is_running() {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
    assert!(prefix.is_running());
    prefix.kill().await.unwrap();
    assert!(!prefix.is_running());
    let _ = child.wait().await;

    let root = prefix.root().to_owned();
    prefix.delete().await.unwrap();
    assert!(!root.exists());
}

fn dirs_data_home() -> std::path::PathBuf {
    std::env::var_os("XDG_DATA_HOME")
        .map(Into::into)
        .unwrap_or_else(|| {
            std::path::PathBuf::from(std::env::var_os("HOME").unwrap()).join(".local/share")
        })
}
