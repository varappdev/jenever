//! Building `.reg` files for `wine reg import`.

use std::fmt::Write as _;

use super::Value;

/// A `.reg` file (`Windows Registry Editor Version 5.00`), built up one
/// key at a time and imported with [`Prefix::import_registry`].
///
/// [`Prefix::import_registry`]: crate::Prefix::import_registry
///
/// ```
/// use jenever_wine::registry::{RegFile, Value};
///
/// let mut reg = RegFile::new();
/// reg.key(r"HKEY_CURRENT_USER\Software\Wine\DllOverrides")
///     .set("d3d11", &Value::String("native,builtin".into()))
///     .delete_value("dxgi");
/// reg.delete_key(r"HKEY_CURRENT_USER\Software\Old");
/// ```
#[derive(Debug, Clone)]
pub struct RegFile {
    text: String,
}

impl Default for RegFile {
    fn default() -> Self {
        Self::new()
    }
}

impl RegFile {
    pub fn new() -> Self {
        Self {
            text: "Windows Registry Editor Version 5.00\r\n".into(),
        }
    }

    /// Starts a key, creating it if needed. Use full root names such as
    /// `HKEY_CURRENT_USER`; `reg import` does not accept `HKCU`.
    pub fn key(&mut self, path: &str) -> &mut Self {
        let _ = write!(self.text, "\r\n[{path}]\r\n");
        self
    }

    /// Deletes a key and everything under it.
    pub fn delete_key(&mut self, path: &str) -> &mut Self {
        let _ = write!(self.text, "\r\n[-{path}]\r\n");
        self
    }

    /// Sets a value in the current key. `""` names the default value.
    pub fn set(&mut self, name: &str, value: &Value) -> &mut Self {
        let data = match value {
            Value::String(s) if !s.chars().any(char::is_control) => {
                format!("\"{}\"", escape(s))
            }
            Value::Dword(v) => format!("dword:{v:08x}"),
            Value::Binary(b) => format!("hex:{}", hex(b)),
            other => format!("hex({:x}):{}", other.kind(), hex(&other.to_raw())),
        };
        let _ = write!(self.text, "{}={data}\r\n", value_name(name));
        self
    }

    /// Deletes a value from the current key.
    pub fn delete_value(&mut self, name: &str) -> &mut Self {
        let _ = write!(self.text, "{}=-\r\n", value_name(name));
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

fn value_name(name: &str) -> String {
    if name.is_empty() {
        "@".into()
    } else {
        format!("\"{}\"", escape(name))
    }
}

fn escape(s: &str) -> String {
    s.replace('\\', "\\\\").replace('"', "\\\"")
}

fn hex(bytes: &[u8]) -> String {
    bytes
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect::<Vec<_>>()
        .join(",")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_reg_file() {
        let mut r = RegFile::new();
        r.key(r"HKEY_CURRENT_USER\Software\Test")
            .set("", &Value::String(r#""C:\a.exe" %1"#.into()))
            .set("NoModify", &Value::Dword(1))
            .set("X", &Value::ExpandString("a".into()))
            .set("Lines", &Value::String("a\nb".into()))
            .set("Q", &Value::Qword(1))
            .delete_value("Gone");
        r.delete_key(r"HKEY_CURRENT_USER\Software\Old");
        assert_eq!(
            r.as_str(),
            "Windows Registry Editor Version 5.00\r\n\
             \r\n[HKEY_CURRENT_USER\\Software\\Test]\r\n\
             @=\"\\\"C:\\\\a.exe\\\" %1\"\r\n\
             \"NoModify\"=dword:00000001\r\n\
             \"X\"=hex(2):61,00,00,00\r\n\
             \"Lines\"=hex(1):61,00,0a,00,62,00,00,00\r\n\
             \"Q\"=hex(b):01,00,00,00,00,00,00,00\r\n\
             \"Gone\"=-\r\n\
             \r\n[-HKEY_CURRENT_USER\\Software\\Old]\r\n"
        );
    }
}
