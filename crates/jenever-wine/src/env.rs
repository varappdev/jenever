//! The Windows environment variables a program in the prefix starts with.

use crate::Arch;
use crate::registry::{Key, Registry, Value};

const PROFILE_LIST: &str = r"HKLM\Software\Microsoft\Windows NT\CurrentVersion\ProfileList";
const CURRENT_VERSION: &str = r"HKLM\Software\Microsoft\Windows\CurrentVersion";
const COMPUTER_NAME: &str = r"HKLM\System\CurrentControlSet\Control\ComputerName\ComputerName";
const SYSTEM_ENV: &str = r"HKLM\System\CurrentControlSet\Control\Session Manager\Environment";
const USER_ENV: &str = r"HKCU\Environment";
const VOLATILE_ENV: &str = r"HKCU\Volatile Environment";

/// Windows environment variables. Names ignore case, as on Windows.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Environment {
    vars: Vec<(String, String)>,
}

impl Environment {
    pub fn new() -> Self {
        Self::default()
    }

    /// The environment Wine gives a 64-bit program, built from the registry
    /// the way Wine's `ntdll` builds it.
    ///
    /// Wine adds a few variables of its own at run time (`WINECONFIGDIR`,
    /// `WINEUSERNAME` and others), and passes through the Unix environment;
    /// those are not included. A 32-bit program in a 64-bit prefix sees
    /// `ProgramFiles` and `CommonProgramFiles` pointing at the `(x86)`
    /// folders instead.
    pub fn from_registry(reg: &Registry) -> Self {
        let mut env = Self::new();
        env.set("SystemDrive", "C:");
        env.set("SystemRoot", r"C:\windows");

        if let Some(key) = reg.key(PROFILE_LIST) {
            if let Some(dir) = key.string("ProgramData").map(|v| env.expand(v)) {
                env.set("ALLUSERSPROFILE", dir.clone());
                env.set("ProgramData", dir);
            }
            if let Some(dir) = key.string("Public").map(|v| env.expand(v)) {
                env.set("PUBLIC", dir);
            }
        }
        if let Some(sid) = reg.user_sid()
            && let Some(dir) = reg.string(&format!(r"{PROFILE_LIST}\{sid}"), "ProfileImagePath")
        {
            env.set("USERPROFILE", env.expand(dir));
        }

        if let Some(key) = reg.key(CURRENT_VERSION) {
            let mut folders = vec![
                ("ProgramFiles", "ProgramFilesDir"),
                ("CommonProgramFiles", "CommonFilesDir"),
            ];
            if reg.arch() != Some(Arch::Win32) {
                folders.extend([
                    ("ProgramFiles(x86)", "ProgramFilesDir (x86)"),
                    ("CommonProgramFiles(x86)", "CommonFilesDir (x86)"),
                    ("ProgramW6432", "ProgramFilesDir"),
                    ("CommonProgramW6432", "CommonFilesDir"),
                ]);
            }
            for (var, value) in folders {
                if let Some(dir) = key.string(value) {
                    env.set(var, env.expand(dir));
                }
            }
        }

        if let Some(name) = reg.string(COMPUTER_NAME, "ComputerName") {
            env.set("COMPUTERNAME", name);
        }

        env.load_key(reg.key(SYSTEM_ENV), false);
        env.load_key(reg.key(USER_ENV), true);
        env.load_key(reg.key(VOLATILE_ENV), true);
        env
    }

    /// Plain strings first, then expandable ones, so that expandable values
    /// can use plain ones from the same key. A user `PATH` is appended to
    /// the system one.
    fn load_key(&mut self, key: Option<&Key>, append_path: bool) {
        let Some(key) = key else { return };
        for expand in [false, true] {
            for (name, value) in key.values() {
                let text = match (value, expand) {
                    (Value::String(s), false) => s.clone(),
                    (Value::ExpandString(s), true) => self.expand(s),
                    _ => continue,
                };
                if name.is_empty() {
                    continue;
                }
                // Setting a variable to nothing removes it on Windows.
                if text.is_empty() {
                    self.remove(name);
                    continue;
                }
                match self.get(name) {
                    Some(old) if append_path && name.eq_ignore_ascii_case("PATH") => {
                        let joined = format!("{old};{text}");
                        self.set(name, joined);
                    }
                    _ => self.set(name, text),
                }
            }
        }
    }

    /// A variable's value, ignoring the case of `name`.
    pub fn get(&self, name: &str) -> Option<&str> {
        self.position(name).map(|i| self.vars[i].1.as_str())
    }

    /// Sets a variable. An existing variable keeps the case of its name.
    pub fn set(&mut self, name: impl Into<String>, value: impl Into<String>) {
        let name = name.into();
        let value = value.into();
        match self.position(&name) {
            Some(i) => self.vars[i].1 = value,
            None => self.vars.push((name, value)),
        }
    }

    /// Removes a variable, returning its value.
    pub fn remove(&mut self, name: &str) -> Option<String> {
        self.position(name).map(|i| self.vars.remove(i).1)
    }

    /// Every variable, in the order it was first set.
    pub fn iter(&self) -> impl Iterator<Item = (&str, &str)> {
        self.vars.iter().map(|(n, v)| (n.as_str(), v.as_str()))
    }

    fn position(&self, name: &str) -> Option<usize> {
        self.vars
            .iter()
            .position(|(n, _)| n.eq_ignore_ascii_case(name))
    }

    /// Replaces `%NAME%` with each variable's value, as Windows'
    /// `ExpandEnvironmentStrings` does. Unknown variables are left as they
    /// are.
    pub fn expand(&self, s: &str) -> String {
        let mut out = String::with_capacity(s.len());
        let mut rest = s;
        while let Some(start) = rest.find('%') {
            out.push_str(&rest[..start]);
            let after = &rest[start + 1..];
            let Some(end) = after.find('%') else {
                rest = &rest[start..];
                break;
            };
            match self.get(&after[..end]).filter(|_| end > 0) {
                Some(value) => out.push_str(value),
                None => out.push_str(&rest[start..start + end + 2]),
            }
            rest = &after[end + 1..];
        }
        out.push_str(rest);
        out
    }
}

impl<K: Into<String>, V: Into<String>> FromIterator<(K, V)> for Environment {
    fn from_iter<I: IntoIterator<Item = (K, V)>>(iter: I) -> Self {
        let mut env = Self::new();
        for (k, v) in iter {
            env.set(k, v);
        }
        env
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn expands() {
        let env: Environment = [("SystemRoot", r"C:\windows"), ("A", "1")]
            .into_iter()
            .collect();
        assert_eq!(env.expand(r"%SYSTEMROOT%\system32"), r"C:\windows\system32");
        assert_eq!(env.expand("%a%%A%"), "11");
        assert_eq!(env.expand("%missing%-%A%"), "%missing%-1");
        assert_eq!(env.expand("100% sure %A%"), "100% sure %A%");
        assert_eq!(env.expand("50%%A%"), "50%%A%");
        assert_eq!(env.expand("trailing %"), "trailing %");
        assert_eq!(env.expand("%%"), "%%");
    }

    #[test]
    fn names_ignore_case() {
        let mut env = Environment::new();
        env.set("Path", "a");
        env.set("PATH", "b");
        assert_eq!(env.iter().collect::<Vec<_>>(), [("Path", "b")]);
        assert_eq!(env.remove("path").as_deref(), Some("b"));
        assert_eq!(env.get("Path"), None);
    }
}
