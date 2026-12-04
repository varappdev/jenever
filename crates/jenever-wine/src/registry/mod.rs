//! Reading a prefix's registry straight from its files, and writing changes
//! through `wine reg import`.
//!
//! Reading needs no Wine process, so it is fast and safe while programs run.
//! The catch: `wineserver` keeps the registry in memory and saves it every
//! 30 seconds or so and when it exits. A [`Registry`] is a snapshot of the
//! files and can lag behind a running prefix by that much. Call
//! [`Prefix::wait`](crate::Prefix::wait) first if you need up-to-date values
//! and nothing else is running.

mod hive;
mod write;

use std::path::Path;

pub use hive::Hive;
pub use write::RegFile;

use crate::Arch;
use crate::error::Result;

/// A registry value.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Value {
    /// `REG_SZ`
    String(String),
    /// `REG_EXPAND_SZ`: a string with `%VARIABLES%` in it.
    ExpandString(String),
    /// `REG_BINARY`
    Binary(Vec<u8>),
    /// `REG_DWORD`
    Dword(u32),
    /// `REG_MULTI_SZ`
    MultiString(Vec<String>),
    /// `REG_QWORD`
    Qword(u64),
    /// Any other type, such as `REG_LINK` (6) or `REG_NONE` (0).
    Other { kind: u32, data: Vec<u8> },
}

impl Value {
    pub const REG_NONE: u32 = 0;
    pub const REG_SZ: u32 = 1;
    pub const REG_EXPAND_SZ: u32 = 2;
    pub const REG_BINARY: u32 = 3;
    pub const REG_DWORD: u32 = 4;
    pub const REG_LINK: u32 = 6;
    pub const REG_MULTI_SZ: u32 = 7;
    pub const REG_QWORD: u32 = 11;

    /// The registry type number.
    pub fn kind(&self) -> u32 {
        match self {
            Value::String(_) => Self::REG_SZ,
            Value::ExpandString(_) => Self::REG_EXPAND_SZ,
            Value::Binary(_) => Self::REG_BINARY,
            Value::Dword(_) => Self::REG_DWORD,
            Value::MultiString(_) => Self::REG_MULTI_SZ,
            Value::Qword(_) => Self::REG_QWORD,
            Value::Other { kind, .. } => *kind,
        }
    }

    /// The text of a `REG_SZ` or `REG_EXPAND_SZ`, unexpanded.
    pub fn as_str(&self) -> Option<&str> {
        match self {
            Value::String(s) | Value::ExpandString(s) => Some(s),
            _ => None,
        }
    }

    pub fn as_u32(&self) -> Option<u32> {
        match self {
            Value::Dword(v) => Some(*v),
            _ => None,
        }
    }

    pub fn as_u64(&self) -> Option<u64> {
        match self {
            Value::Dword(v) => Some(u64::from(*v)),
            Value::Qword(v) => Some(*v),
            _ => None,
        }
    }

    /// The target of a registry symlink (`SymbolicLinkValue`).
    pub fn as_link(&self) -> Option<String> {
        match self {
            Value::Other {
                kind: Self::REG_LINK,
                data,
            } => Some(utf16le(data)),
            _ => None,
        }
    }

    /// Builds a value from its type number and raw bytes, the way the
    /// registry stores it.
    pub fn from_raw(kind: u32, data: Vec<u8>) -> Self {
        match kind {
            Self::REG_SZ => Value::String(utf16le(&data)),
            Self::REG_EXPAND_SZ => Value::ExpandString(utf16le(&data)),
            Self::REG_MULTI_SZ => Value::MultiString(hive::split_multi(
                String::from_utf16_lossy(&utf16_units(&data)).trim_end_matches('\0'),
            )),
            Self::REG_BINARY => Value::Binary(data),
            Self::REG_DWORD if data.len() == 4 => {
                Value::Dword(u32::from_le_bytes(data.try_into().unwrap()))
            }
            Self::REG_QWORD if data.len() == 8 => {
                Value::Qword(u64::from_le_bytes(data.try_into().unwrap()))
            }
            kind => Value::Other { kind, data },
        }
    }

    /// The raw bytes the registry stores for this value.
    pub fn to_raw(&self) -> Vec<u8> {
        fn wide(s: &str) -> Vec<u8> {
            s.encode_utf16()
                .chain([0])
                .flat_map(u16::to_le_bytes)
                .collect()
        }
        match self {
            Value::String(s) | Value::ExpandString(s) => wide(s),
            Value::Binary(b) | Value::Other { data: b, .. } => b.clone(),
            Value::Dword(v) => v.to_le_bytes().to_vec(),
            Value::Qword(v) => v.to_le_bytes().to_vec(),
            Value::MultiString(items) => {
                let mut out: Vec<u8> = items.iter().flat_map(|s| wide(s)).collect();
                out.extend([0, 0]);
                out
            }
        }
    }
}

/// UTF-16LE bytes to code units. A trailing odd byte is dropped.
pub(crate) fn utf16_units(data: &[u8]) -> Vec<u16> {
    data.as_chunks::<2>()
        .0
        .iter()
        .map(|c| u16::from_le_bytes(*c))
        .collect()
}

/// UTF-16LE bytes to a string, without trailing NULs.
fn utf16le(data: &[u8]) -> String {
    String::from_utf16_lossy(&utf16_units(data))
        .trim_end_matches('\0')
        .to_owned()
}

/// A registry key and its values.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Key {
    path: String,
    values: Vec<(String, Value)>,
    link: bool,
}

impl Key {
    /// The path relative to its hive, such as `Software\Wine\DllOverrides`.
    pub fn path(&self) -> &str {
        &self.path
    }

    /// The last part of the path.
    pub fn name(&self) -> &str {
        self.path.rsplit('\\').next().unwrap_or("")
    }

    /// Every value, by name. The default value's name is `""`.
    pub fn values(&self) -> impl Iterator<Item = (&str, &Value)> {
        self.values.iter().map(|(n, v)| (n.as_str(), v))
    }

    /// A value by name, ignoring case. `""` is the default value.
    pub fn value(&self, name: &str) -> Option<&Value> {
        self.values
            .iter()
            .find(|(n, _)| {
                n.eq_ignore_ascii_case(name)
                    || (!n.is_ascii() && n.to_lowercase() == name.to_lowercase())
            })
            .map(|(_, v)| v)
    }

    /// A `REG_SZ` or `REG_EXPAND_SZ` value, unexpanded.
    pub fn string(&self, name: &str) -> Option<&str> {
        self.value(name).and_then(Value::as_str)
    }

    /// A `REG_DWORD` value.
    pub fn dword(&self, name: &str) -> Option<u32> {
        self.value(name).and_then(Value::as_u32)
    }

    /// Whether the key is a symlink to another key.
    pub fn is_link(&self) -> bool {
        self.link
    }
}

/// A prefix's registry: `HKEY_LOCAL_MACHINE` from `system.reg`,
/// `HKEY_CURRENT_USER` from `user.reg`, and `HKEY_USERS\.Default` from
/// `userdef.reg`.
///
/// Paths start with a root key, written in full or short:
/// `HKEY_LOCAL_MACHINE`/`HKLM`, `HKEY_CURRENT_USER`/`HKCU`,
/// `HKEY_CLASSES_ROOT`/`HKCR` (the user's classes, then the machine's) or
/// `HKEY_USERS`/`HKU`. Native paths such as `\Registry\Machine\…` work too.
/// Case is ignored and registry symlinks (`CurrentControlSet`,
/// `Wow6432Node` redirections) are followed.
#[derive(Debug, Clone)]
pub struct Registry {
    hives: Vec<Hive>,
}

impl Registry {
    /// Loads the registry files of the prefix at `root`. `userdef.reg` is
    /// optional; the others must exist.
    pub fn load(root: &Path) -> Result<Self> {
        let mut hives = vec![
            Hive::load(&root.join("system.reg"))?,
            Hive::load(&root.join("user.reg"))?,
        ];
        let userdef = root.join("userdef.reg");
        if userdef.is_file() {
            hives.push(Hive::load(&userdef)?);
        }
        Ok(Self::from_hives(hives))
    }

    /// A registry made of already parsed hives. The first hive whose root is
    /// a `\REGISTRY\User\…` key, other than `.Default`, is `HKEY_CURRENT_USER`.
    pub fn from_hives(mut hives: Vec<Hive>) -> Self {
        // Wine writes roots as `\Machine` and `\User\…`; spell them the way
        // link targets do.
        for hive in &mut hives {
            if !hive.root().to_lowercase().starts_with(r"\registry\") {
                let root = format!(r"\REGISTRY{}", hive.root());
                hive.set_root(root);
            }
        }
        Self { hives }
    }

    /// The architecture recorded in `system.reg`.
    pub fn arch(&self) -> Option<Arch> {
        self.hives.iter().find_map(Hive::arch)
    }

    pub fn hives(&self) -> &[Hive] {
        &self.hives
    }

    /// The SID of the user whose hive is `HKEY_CURRENT_USER`.
    pub fn user_sid(&self) -> Option<&str> {
        self.current_user()
            .map(|h| &h.root()[r"\REGISTRY\User\".len()..])
    }

    fn current_user(&self) -> Option<&Hive> {
        self.hives.iter().find(|h| {
            let root = h.root().to_lowercase();
            root.starts_with(r"\registry\user\") && root != r"\registry\user\.default"
        })
    }

    /// A key, following links. See [`Registry`] for the path syntax.
    pub fn key(&self, path: &str) -> Option<&Key> {
        self.native_paths(path)
            .into_iter()
            .find_map(|p| self.locate(&p).and_then(|(h, rel)| h.key_lower(&rel)))
    }

    /// A value of a key. `""` names the default value.
    pub fn value(&self, path: &str, name: &str) -> Option<&Value> {
        self.key(path)?.value(name)
    }

    /// A `REG_SZ` or `REG_EXPAND_SZ` value, unexpanded.
    pub fn string(&self, path: &str, name: &str) -> Option<&str> {
        self.value(path, name)?.as_str()
    }

    /// Names of the keys directly under `path`.
    pub fn subkeys(&self, path: &str) -> Vec<String> {
        let mut names: Vec<String> = Vec::new();
        for native in self.native_paths(path) {
            if let Some((hive, rel)) = self.locate(&native) {
                for name in hive.child_names(&rel) {
                    if !names.iter().any(|n| n.eq_ignore_ascii_case(&name)) {
                        names.push(name);
                    }
                }
            }
        }
        names
    }

    /// Native (`\REGISTRY\…`) paths to try for a user-facing path.
    fn native_paths(&self, path: &str) -> Vec<String> {
        let path = path.trim_matches('\\');
        let (root, rest) = path.split_once('\\').unwrap_or((path, ""));
        let join = |base: &str| {
            if rest.is_empty() {
                base.to_owned()
            } else {
                format!(r"{base}\{rest}")
            }
        };
        let user = self.current_user().map(Hive::root);
        match root.to_uppercase().as_str() {
            "HKEY_LOCAL_MACHINE" | "HKLM" => vec![join(r"\REGISTRY\Machine")],
            "HKEY_CURRENT_USER" | "HKCU" => user.map(join).into_iter().collect(),
            "HKEY_CLASSES_ROOT" | "HKCR" => user
                .map(|u| join(&format!(r"{u}\Software\Classes")))
                .into_iter()
                .chain([join(r"\REGISTRY\Machine\Software\Classes")])
                .collect(),
            "HKEY_USERS" | "HKU" => vec![join(r"\REGISTRY\User")],
            "REGISTRY" => vec![format!(r"\{path}")],
            _ => Vec::new(),
        }
    }

    /// Finds the hive holding a native path and the lower-case path inside
    /// it, following registry symlinks along the way.
    fn locate(&self, native: &str) -> Option<(&Hive, String)> {
        let mut path = native.to_owned();
        for _ in 0..16 {
            let lower = path.to_lowercase();
            let hive = self
                .hives
                .iter()
                .filter(|h| {
                    let root = h.root().to_lowercase();
                    lower == root || lower.starts_with(&format!(r"{root}\"))
                })
                .max_by_key(|h| h.root().len())?;
            let rel = lower[hive.root().len()..].trim_start_matches('\\');
            let parts: Vec<&str> = rel.split('\\').filter(|p| !p.is_empty()).collect();
            let original: Vec<&str> = path[hive.root().len()..]
                .split('\\')
                .filter(|p| !p.is_empty())
                .collect();

            let mut prefix = String::new();
            let mut redirect = None;
            for (i, part) in parts.iter().enumerate() {
                if i > 0 {
                    prefix.push('\\');
                }
                prefix.push_str(part);
                if let Some(key) = hive.key_lower(&prefix)
                    && key.is_link()
                    && let Some(target) = key.value("SymbolicLinkValue").and_then(Value::as_link)
                {
                    let rest = original[i + 1..].join("\\");
                    redirect = Some(if rest.is_empty() {
                        target
                    } else {
                        format!(r"{target}\{rest}")
                    });
                    break;
                }
            }
            match redirect {
                Some(target) => path = target,
                None => return Some((hive, prefix)),
            }
        }
        tracing::warn!(path = native, "registry symlinks nest too deeply");
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SYSTEM: &str = r#"WINE REGISTRY Version 2
;; All keys relative to \\Machine

#arch=win64

[Software\\Classes\\.txt] 1
@="txtfile"

[Software\\Classes\\txtfile] 1
@="Text Document"

[Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\App1] 1
"DisplayName"="App 1"

[Software\\Wow6432Node\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\App2] 1
"DisplayName"="App 2"

[System\\ControlSet001\\Control\\Session Manager\\Environment] 1
"OS"="Windows_NT"

[System\\CurrentControlSet] 1
#link
"SymbolicLinkValue"=hex(6):5c,00,52,00,65,00,67,00,69,00,73,00,74,00,72,00,79,\
  00,5c,00,4d,00,61,00,63,00,68,00,69,00,6e,00,65,00,5c,00,53,00,79,00,73,00,\
  74,00,65,00,6d,00,5c,00,43,00,6f,00,6e,00,74,00,72,00,6f,00,6c,00,53,00,65,\
  00,74,00,30,00,30,00,31,00
"#;

    const USER: &str = r#"WINE REGISTRY Version 2
;; All keys relative to \\User\\S-1-5-21-0-0-0-1000

#arch=win64

[Software\\Classes\\.txt] 1
@="mytxt"

[Environment] 1
"TEMP"="C:\\temp"
"#;

    fn registry() -> Registry {
        Registry::from_hives(vec![
            Hive::parse(SYSTEM).unwrap(),
            Hive::parse(USER).unwrap(),
        ])
    }

    #[test]
    fn roots() {
        let reg = registry();
        assert_eq!(reg.arch(), Some(Arch::Win64));
        assert_eq!(reg.user_sid(), Some("S-1-5-21-0-0-0-1000"));
        assert_eq!(reg.string(r"HKCU\Environment", "temp"), Some(r"C:\temp"));
        assert_eq!(
            reg.string(r"HKEY_USERS\S-1-5-21-0-0-0-1000\Environment", "TEMP"),
            Some(r"C:\temp")
        );
        assert_eq!(
            reg.string(r"\Registry\Machine\Software\Classes\txtfile", ""),
            Some("Text Document")
        );
    }

    #[test]
    fn classes_root_prefers_user() {
        let reg = registry();
        assert_eq!(reg.string(r"HKCR\.txt", ""), Some("mytxt"));
        assert_eq!(reg.string(r"HKCR\txtfile", ""), Some("Text Document"));
        assert_eq!(reg.subkeys("HKCR"), [".txt", "txtfile"]);
    }

    #[test]
    fn follows_links() {
        let reg = registry();
        let path = r"HKLM\System\CurrentControlSet\Control\Session Manager\Environment";
        assert_eq!(reg.string(path, "OS"), Some("Windows_NT"));
        assert_eq!(
            reg.subkeys(r"hklm\system\currentcontrolset\control"),
            ["Session Manager"]
        );
    }

    #[test]
    fn subkeys() {
        let reg = registry();
        assert_eq!(
            reg.subkeys(r"HKLM\Software\Microsoft\Windows\CurrentVersion\Uninstall"),
            ["App1"]
        );
        assert_eq!(
            reg.subkeys(r"HKLM\System"),
            ["ControlSet001", "CurrentControlSet"]
        );
        assert!(reg.key(r"HKLM\Software\Nope").is_none());
    }

    #[test]
    fn raw_round_trip() {
        for v in [
            Value::String("héllo".into()),
            Value::ExpandString("%A%".into()),
            Value::MultiString(vec!["a".into(), "b".into()]),
            Value::Dword(7),
            Value::Qword(1 << 40),
            Value::Binary(vec![1, 2]),
        ] {
            assert_eq!(Value::from_raw(v.kind(), v.to_raw()), v);
        }
    }
}
