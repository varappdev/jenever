//! DLL overrides and the Windows version a prefix reports.

use std::fmt;

/// How Wine loads a DLL: its own (builtin) version, a native Windows one
/// found in the prefix, in some order, or not at all.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DllMode {
    Native,
    Builtin,
    NativeThenBuiltin,
    BuiltinThenNative,
    Disabled,
}

impl DllMode {
    /// The form stored in `HKCU\Software\Wine\DllOverrides`.
    pub fn registry_value(self) -> &'static str {
        match self {
            DllMode::Native => "native",
            DllMode::Builtin => "builtin",
            DllMode::NativeThenBuiltin => "native,builtin",
            DllMode::BuiltinThenNative => "builtin,native",
            DllMode::Disabled => "",
        }
    }

    /// The short form used in `WINEDLLOVERRIDES`.
    pub fn env_value(self) -> &'static str {
        match self {
            DllMode::Native => "n",
            DllMode::Builtin => "b",
            DllMode::NativeThenBuiltin => "n,b",
            DllMode::BuiltinThenNative => "b,n",
            DllMode::Disabled => "",
        }
    }

    /// Reads either form. Unknown text gives `None`.
    pub fn parse(s: &str) -> Option<Self> {
        let parts: Vec<String> = s
            .split(',')
            .map(|p| p.trim().to_ascii_lowercase())
            .filter(|p| !p.is_empty())
            .collect();
        let part = |p: &str| match p {
            "n" | "native" => Some('n'),
            "b" | "builtin" => Some('b'),
            _ => None,
        };
        let parts: Option<Vec<char>> = parts.iter().map(|p| part(p)).collect();
        Some(match parts?.as_slice() {
            [] => DllMode::Disabled,
            ['n'] => DllMode::Native,
            ['b'] => DllMode::Builtin,
            ['n', 'b'] => DllMode::NativeThenBuiltin,
            ['b', 'n'] => DllMode::BuiltinThenNative,
            _ => return None,
        })
    }
}

/// Formats overrides for the `WINEDLLOVERRIDES` variable:
/// `d3d11,dxgi=n;winemenubuilder.exe=`.
pub fn dll_overrides_env<'a>(overrides: impl IntoIterator<Item = (&'a str, DllMode)>) -> String {
    overrides
        .into_iter()
        .map(|(name, mode)| format!("{name}={}", mode.env_value()))
        .collect::<Vec<_>>()
        .join(";")
}

/// A Windows version Wine can report, as `winecfg -v` names them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum WindowsVersion {
    WinXP,
    Vista,
    Win7,
    Win8,
    Win81,
    Win10,
    Win11,
}

impl WindowsVersion {
    /// The name `winecfg -v` takes. Windows XP is `winxp64` in a 64-bit prefix.
    pub fn winecfg_name(self, arch: crate::Arch) -> &'static str {
        match self {
            WindowsVersion::WinXP if arch == crate::Arch::Win64 => "winxp64",
            WindowsVersion::WinXP => "winxp",
            WindowsVersion::Vista => "vista",
            WindowsVersion::Win7 => "win7",
            WindowsVersion::Win8 => "win8",
            WindowsVersion::Win81 => "win81",
            WindowsVersion::Win10 => "win10",
            WindowsVersion::Win11 => "win11",
        }
    }

    /// The version with this build number (`CurrentBuild` in the registry).
    pub fn from_build(build: u32) -> Option<Self> {
        Some(match build {
            22000.. => WindowsVersion::Win11,
            10240.. => WindowsVersion::Win10,
            9600.. => WindowsVersion::Win81,
            9200.. => WindowsVersion::Win8,
            7600.. => WindowsVersion::Win7,
            6000.. => WindowsVersion::Vista,
            2600.. => WindowsVersion::WinXP,
            _ => return None,
        })
    }
}

impl fmt::Display for WindowsVersion {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            WindowsVersion::WinXP => "Windows XP",
            WindowsVersion::Vista => "Windows Vista",
            WindowsVersion::Win7 => "Windows 7",
            WindowsVersion::Win8 => "Windows 8",
            WindowsVersion::Win81 => "Windows 8.1",
            WindowsVersion::Win10 => "Windows 10",
            WindowsVersion::Win11 => "Windows 11",
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dll_modes() {
        for mode in [
            DllMode::Native,
            DllMode::Builtin,
            DllMode::NativeThenBuiltin,
            DllMode::BuiltinThenNative,
            DllMode::Disabled,
        ] {
            assert_eq!(DllMode::parse(mode.registry_value()), Some(mode));
            assert_eq!(DllMode::parse(mode.env_value()), Some(mode));
        }
        assert_eq!(
            DllMode::parse(" Native , Builtin"),
            Some(DllMode::NativeThenBuiltin)
        );
        assert_eq!(DllMode::parse("nope"), None);
        assert_eq!(
            dll_overrides_env([
                ("d3d11", DllMode::Native),
                ("winemenubuilder.exe", DllMode::Disabled)
            ]),
            "d3d11=n;winemenubuilder.exe="
        );
    }

    #[test]
    fn builds() {
        assert_eq!(
            WindowsVersion::from_build(19045),
            Some(WindowsVersion::Win10)
        );
        assert_eq!(
            WindowsVersion::from_build(22631),
            Some(WindowsVersion::Win11)
        );
        assert_eq!(WindowsVersion::from_build(7601), Some(WindowsVersion::Win7));
        assert_eq!(WindowsVersion::from_build(100), None);
    }
}
