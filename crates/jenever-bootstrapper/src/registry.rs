//! The registry keys the Windows installer writes, all under
//! `HKEY_CURRENT_USER`. Recorded from the official installer under Wine.

use jenever_wine::registry::{RegFile, Value};

const HKCU: &str = "HKEY_CURRENT_USER";

/// What the registry entries point at.
#[derive(Debug, Clone)]
pub struct RegistryTarget<'a> {
    /// Deployment GUID, e.g. `version-7f4fdf0456f844a4`.
    pub version_guid: &'a str,
    /// Windows path of the deployment folder.
    pub deployment_dir: &'a str,
    /// Windows path of `RobloxStudioBeta.exe`.
    pub studio_exe: &'a str,
    /// Windows path of `RobloxStudioInstaller.exe`, if it was installed.
    pub installer_exe: Option<&'a str>,
    /// Windows user name, for the uninstall entry's display name.
    pub user: &'a str,
    /// Install date as `YYYY-MM-DD`.
    pub install_date: &'a str,
    /// Website host, `www.roblox.com`.
    pub base_host: &'a str,
}

/// Builds the `.reg` file for a deployment.
pub fn studio_keys(t: &RegistryTarget<'_>) -> RegFile {
    use Value::{Dword, ExpandString, String as Str};
    let s = |v: &str| Str(v.to_owned());
    let exe = t.studio_exe;
    let mut reg = RegFile::new();

    // Place files.
    for ext in [".rbxl", ".rbxlx"] {
        reg.key(&format!(r"{HKCU}\Software\Classes\{ext}"))
            .set("", &s("Roblox.Place"));
        reg.key(&format!(
            r"{HKCU}\Software\Classes\{ext}\Roblox.Place\ShellNew"
        ));
    }
    reg.key(&format!(r"{HKCU}\Software\Classes\Roblox.Place"))
        .set("", &s("Roblox Place"));
    reg.key(&format!(
        r"{HKCU}\Software\Classes\Roblox.Place\DefaultIcon"
    ))
    .set("", &Str(format!("{exe},0")));
    reg.key(&format!(r"{HKCU}\Software\Classes\Roblox.Place\shell\Open"))
        .set("", &s("Open"));
    reg.key(&format!(
        r"{HKCU}\Software\Classes\Roblox.Place\shell\Open\command"
    ))
    .set("", &Str(format!(r#""{exe}" "%1""#)));

    // URL protocols used for launching from the website and for sign-in.
    for protocol in ["roblox-studio", "roblox-studio-auth"] {
        let base = format!(r"{HKCU}\Software\Classes\{protocol}");
        reg.key(&base)
            .set("", &s("URL: Roblox Protocol"))
            .set("URL Protocol", &s(""));
        reg.key(&format!(r"{base}\DefaultIcon")).set("", &s(exe));
        reg.key(&format!(r"{base}\shell\open\command"))
            .set("", &Str(format!(r#""{exe}" %1"#)))
            .set("version", &s(t.version_guid));
        reg.key(&format!(
            r"{HKCU}\Software\Microsoft\Internet Explorer\ProtocolExecute\{protocol}"
        ))
        .set("WarnOnOpen", &Dword(0));
    }

    // Environment record that Studio and the installer read back.
    let env = format!(r"{HKCU}\Software\ROBLOX Corporation\Environments\roblox-studio");
    reg.key(&env);
    if let Some(installer) = t.installer_exe {
        reg.set("", &s(installer));
    }
    reg.set("baseHost", &s(t.base_host))
        .set("clientExe", &s(exe))
        .set("version", &s(t.version_guid));
    reg.key(&format!(r"{env}\Capabilities"))
        .set("ApplicationDescription", &s("Roblox Studio"))
        .set("ApplicationIcon", &ExpandString(format!(r#""{exe}",0"#)))
        .set("ApplicationName", &s("Roblox Studio"));
    reg.key(&format!(r"{env}\Capabilities\UrlAssociations"))
        .set("roblox-studio", &s("roblox-studio"))
        .set("roblox-studio-auth", &s("roblox-studio-auth"));
    reg.key(&format!(r"{HKCU}\Software\RegisteredApplications"))
        .set(
            "roblox-studio",
            &s(r"SOFTWARE\ROBLOX Corporation\Environments\roblox-studio\Capabilities"),
        );

    // Add/Remove Programs entry. It needs the installer, which does the uninstall.
    if let Some(installer) = t.installer_exe {
        reg.key(&format!(
            r"{HKCU}\Software\Microsoft\Windows\CurrentVersion\Uninstall\roblox-studio"
        ))
        .set("Comments", &s(t.version_guid))
        .set("DisplayIcon", &Str(format!("{installer},0")))
        .set("DisplayName", &Str(format!("Roblox Studio for {}", t.user)))
        .set("InstallDate", &s(t.install_date))
        .set("InstallLocation", &s(t.deployment_dir))
        .set("NoModify", &Dword(1))
        .set("NoRepair", &Dword(1))
        .set("Publisher", &s("Roblox Corporation"))
        .set(
            "UninstallString",
            &ExpandString(format!(r#""{installer}" -uninstall"#)),
        )
        .set("URLInfoAbout", &Str(format!("http://{}", t.base_host)));
    }
    reg
}

/// Today's date (UTC) as `YYYY-MM-DD`.
pub fn today() -> String {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let (y, m, d) = civil_from_days((secs / 86_400) as i64);
    format!("{y:04}-{m:02}-{d:02}")
}

/// Days since 1970-01-01 to a calendar date (Howard Hinnant's algorithm).
fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (yoe + era * 400 + i64::from(m <= 2), m, d)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates() {
        assert_eq!(civil_from_days(0), (1970, 1, 1));
        assert_eq!(civil_from_days(20_791), (2026, 12, 4));
    }

    #[test]
    fn keys_point_at_studio() {
        let reg = studio_keys(&RegistryTarget {
            version_guid: "version-abc",
            deployment_dir: r"C:\R\Versions\version-abc",
            studio_exe: r"C:\R\Versions\version-abc\RobloxStudioBeta.exe",
            installer_exe: None,
            user: "u",
            install_date: "2026-12-04",
            base_host: "www.roblox.com",
        });
        let text = reg.as_str();
        assert!(text.contains(
            r#"[HKEY_CURRENT_USER\Software\Classes\roblox-studio-auth\shell\open\command]"#
        ));
        assert!(text.contains(r#"@="\"C:\\R\\Versions\\version-abc\\RobloxStudioBeta.exe\" %1""#));
        assert!(!text.contains("Uninstall"));
    }
}
