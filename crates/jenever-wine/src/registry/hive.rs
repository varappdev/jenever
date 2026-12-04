//! Wine's own registry file format, as `wineserver` saves `system.reg`,
//! `user.reg` and `userdef.reg`.
//!
//! ```text
//! WINE REGISTRY Version 2
//! ;; All keys relative to \\Machine
//!
//! #arch=win64
//!
//! [Software\\Wine\\DllOverrides] 1796398908
//! #time=1dd8405f959405e
//! "d3d11"="native,builtin"
//! "Path"=str(2):"%SystemRoot%\\system32"
//! "Data"=hex:00,ff,\
//!   10
//! ```
//!
//! Strings use C-like escapes: `\\`, `\"`, `\n` and friends, `\xNNNN` for a
//! UTF-16 code unit and `\NNN` in octal. Key names also escape `]`.

use std::borrow::Cow;
use std::collections::BTreeMap;
use std::path::Path;

use super::{Key, Value};
use crate::Arch;
use crate::error::{Error, IoContext, Result};

const HEADER: &str = "WINE REGISTRY Version 2";
const ROOT_PREFIX: &str = ";; All keys relative to ";

/// One registry file: every key in it, by lower-case path.
#[derive(Debug, Clone, Default)]
pub struct Hive {
    root: String,
    arch: Option<Arch>,
    keys: BTreeMap<String, Key>,
}

impl Hive {
    /// Reads and parses a registry file.
    pub fn load(path: &Path) -> Result<Self> {
        let bytes = std::fs::read(path).at(path)?;
        Self::parse(&String::from_utf8_lossy(&bytes)).map_err(|(line, reason)| Error::Registry {
            path: path.to_owned(),
            line,
            reason,
        })
    }

    /// Parses the text of a registry file. On failure, returns the line
    /// number and the reason.
    pub fn parse(text: &str) -> Result<Self, (usize, String)> {
        let mut lines = text.lines().enumerate();
        match lines.next() {
            Some((_, first)) if first.trim_end() == HEADER => {}
            _ => return Err((1, format!("missing {HEADER:?} header"))),
        }

        let mut hive = Hive::default();
        let mut current: Option<String> = None;

        while let Some((i, line)) = lines.next() {
            let lineno = i + 1;
            // Long hex values continue on the next line after a backslash.
            let mut line = Cow::Borrowed(line.trim_end());
            while line.ends_with('\\') {
                let Some((_, next)) = lines.next() else { break };
                let mut joined = line.into_owned();
                joined.pop();
                joined.push_str(next.trim());
                line = Cow::Owned(joined);
            }

            if let Some(rest) = line.strip_prefix(ROOT_PREFIX) {
                let (root, _) = unescape(rest, None);
                hive.root = format!("\\{}", root.trim_start_matches('\\'));
            } else if let Some(rest) = line.strip_prefix('[') {
                let (path, end) = unescape(rest, Some(']'));
                if end.is_none() {
                    return Err((lineno, "unterminated key name".into()));
                }
                let lower = path.to_lowercase();
                hive.keys.entry(lower.clone()).or_insert_with(|| Key {
                    path,
                    values: Vec::new(),
                    link: false,
                });
                current = Some(lower);
            } else if let Some(option) = line.strip_prefix('#') {
                match (&current, option) {
                    (None, arch) if arch.starts_with("arch=") => {
                        hive.arch = match &arch[5..] {
                            "win32" => Some(Arch::Win32),
                            "win64" => Some(Arch::Win64),
                            _ => None,
                        };
                    }
                    (Some(key), "link") => hive.keys.get_mut(key).unwrap().link = true,
                    _ => {}
                }
            } else if line.starts_with('"') || line.starts_with('@') {
                let Some(key) = &current else {
                    return Err((lineno, "value outside a key".into()));
                };
                let (name, value) = parse_value_line(&line).map_err(|r| (lineno, r))?;
                hive.keys.get_mut(key).unwrap().values.push((name, value));
            } else if !line.is_empty() && !line.starts_with(';') {
                tracing::debug!(lineno, line = %line, "skipping unrecognised registry line");
            }
        }
        Ok(hive)
    }

    /// The hive's place in the registry, such as `\REGISTRY\Machine` or
    /// `\REGISTRY\User\S-1-5-21-0-0-0-1000`.
    pub fn root(&self) -> &str {
        &self.root
    }

    pub(crate) fn set_root(&mut self, root: String) {
        self.root = root;
    }

    /// The prefix architecture recorded in the file (`#arch=`).
    pub fn arch(&self) -> Option<Arch> {
        self.arch
    }

    /// A key by its path relative to [`root`](Self::root), ignoring case and
    /// without following links.
    pub fn key(&self, path: &str) -> Option<&Key> {
        self.keys.get(&path.trim_matches('\\').to_lowercase())
    }

    /// Every key stored in the file.
    pub fn keys(&self) -> impl Iterator<Item = &Key> {
        self.keys.values()
    }

    pub(crate) fn key_lower(&self, lower: &str) -> Option<&Key> {
        self.keys.get(lower)
    }

    /// Names of the keys directly under `lower` (a lower-case relative
    /// path). Keys the file only implies, by storing a deeper key, count too.
    pub(crate) fn child_names(&self, lower: &str) -> Vec<String> {
        let depth = if lower.is_empty() {
            0
        } else {
            lower.split('\\').count()
        };
        let start = if lower.is_empty() {
            String::new()
        } else {
            format!("{lower}\\")
        };
        let mut names: Vec<String> = Vec::new();
        for (k, key) in self.keys.range(start.clone()..) {
            if !k.starts_with(&start) {
                break;
            }
            if let Some(name) = key.path.split('\\').nth(depth)
                && !names.last().is_some_and(|n| n.eq_ignore_ascii_case(name))
            {
                names.push(name.to_owned());
            }
        }
        names
    }
}

/// Parses `"name"=data` or `@=data`.
fn parse_value_line(line: &str) -> Result<(String, Value), String> {
    let (name, rest) = if let Some(rest) = line.strip_prefix('@') {
        (String::new(), rest)
    } else {
        let (name, end) = unescape(&line[1..], Some('"'));
        let end = end.ok_or("unterminated value name")?;
        (name, &line[1 + end..])
    };
    let data = rest
        .strip_prefix('=')
        .ok_or("expected `=` after value name")?;
    Ok((name, parse_data(data)?))
}

fn parse_data(data: &str) -> Result<Value, String> {
    if let Some(s) = data.strip_prefix('"') {
        let (s, end) = unescape(s, Some('"'));
        end.ok_or("unterminated string")?;
        return Ok(Value::String(s));
    }
    if let Some(rest) = data.strip_prefix("str(") {
        let (kind, rest) = rest.split_once("):").ok_or("malformed str(…)")?;
        let kind = u32::from_str_radix(kind, 16).map_err(|e| e.to_string())?;
        let s = rest
            .strip_prefix('"')
            .ok_or("expected a string after str(…):")?;
        let (s, end) = unescape(s, Some('"'));
        end.ok_or("unterminated string")?;
        return Ok(match kind {
            1 => Value::String(s),
            2 => Value::ExpandString(s),
            7 => Value::MultiString(split_multi(&s)),
            _ => Value::from_raw(kind, s.encode_utf16().flat_map(u16::to_le_bytes).collect()),
        });
    }
    if let Some(rest) = data.strip_prefix("dword:") {
        return u32::from_str_radix(rest.trim(), 16)
            .map(Value::Dword)
            .map_err(|e| format!("bad dword: {e}"));
    }
    if let Some(rest) = data.strip_prefix("hex:") {
        return Ok(Value::Binary(parse_hex(rest)?));
    }
    if let Some(rest) = data.strip_prefix("hex(") {
        let (kind, rest) = rest.split_once("):").ok_or("malformed hex(…)")?;
        let kind = u32::from_str_radix(kind, 16).map_err(|e| e.to_string())?;
        return Ok(Value::from_raw(kind, parse_hex(rest)?));
    }
    Err(format!("unrecognised value data {data:?}"))
}

fn parse_hex(s: &str) -> Result<Vec<u8>, String> {
    s.split(',')
        .map(str::trim)
        .filter(|b| !b.is_empty())
        .map(|b| u8::from_str_radix(b, 16).map_err(|_| format!("bad hex byte {b:?}")))
        .collect()
}

/// Splits a `REG_MULTI_SZ` on its NUL separators, dropping the terminator.
pub(crate) fn split_multi(s: &str) -> Vec<String> {
    let s = s.strip_suffix('\0').unwrap_or(s);
    if s.is_empty() {
        return Vec::new();
    }
    s.split('\0').map(str::to_owned).collect()
}

/// Undoes Wine's string escapes up to an unescaped `end`. Returns the text
/// and the byte offset just past `end`, or `None` if `end` never came.
fn unescape(s: &str, end: Option<char>) -> (String, Option<usize>) {
    let mut out: Vec<u16> = Vec::with_capacity(s.len());
    let mut chars = s.char_indices().peekable();
    let mut buf = [0u16; 2];

    while let Some((i, c)) = chars.next() {
        if Some(c) == end {
            return (String::from_utf16_lossy(&out), Some(i + 1));
        }
        if c != '\\' {
            out.extend_from_slice(c.encode_utf16(&mut buf));
            continue;
        }
        let Some((_, e)) = chars.next() else { break };
        let unit = match e {
            'a' => 0x07,
            'b' => 0x08,
            'e' => 0x1b,
            'f' => 0x0c,
            'n' => 0x0a,
            'r' => 0x0d,
            't' => 0x09,
            'v' => 0x0b,
            'x' => {
                let mut v = 0u32;
                let mut n = 0;
                while n < 4
                    && let Some(d) = chars.peek().and_then(|(_, d)| d.to_digit(16))
                {
                    v = v * 16 + d;
                    n += 1;
                    chars.next();
                }
                if n == 0 { 'x' as u32 } else { v }
            }
            '0'..='7' => {
                let mut v = e.to_digit(8).unwrap();
                let mut n = 1;
                while n < 3
                    && let Some(d) = chars.peek().and_then(|(_, d)| d.to_digit(8))
                {
                    v = v * 8 + d;
                    n += 1;
                    chars.next();
                }
                v
            }
            other => {
                out.extend_from_slice(other.encode_utf16(&mut buf));
                continue;
            }
        };
        out.push(unit as u16);
    }
    (String::from_utf16_lossy(&out), None)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Lines copied from a Wine 11.23 prefix, including what `wine reg add`
    /// wrote for awkward names and values.
    const SAMPLE: &str = r##"WINE REGISTRY Version 2
;; All keys relative to \\User\\S-1-5-21-0-0-0-1000

#arch=win64

[Software\\JTest\\Odd\]Key] 1796398942
#time=1dd84060d6f2554
@="dflt"
"bin"=hex:00,ff,10
"multi"=str(7):"a\0b\0"
"na\"me"="h\xe9llo \"q\" \\ tab\tend \x2713 \x65e5\x672c"
"q"=hex(b):55,44,33,22,11,00,00,00

[Software\\Wine\\DllOverrides] 1796398908
#time=1dd8405f959405e
"d3d11"="native,builtin"

[System\\CurrentControlSet] 1796398908
#time=1dd8405f94f98ec
#link
"SymbolicLinkValue"=hex(6):5c,00,52,00,65,00,67,00,69,00,73,00,74,00,72,00,79,\
  00,5c,00,4d,00,61,00,63,00,68,00,69,00,6e,00,65,00,5c,00,53,00,79,00,73,00,\
  74,00,65,00,6d,00,5c,00,43,00,6f,00,6e,00,74,00,72,00,6f,00,6c,00,53,00,65,\
  00,74,00,30,00,30,00,31,00

[System\\ControlSet001\\Control\\Session Manager\\Environment] 1796398909
"ComSpec"=str(2):"%SystemRoot%\\system32\\cmd.exe"
"Count"=dword:0000001f
"#notcomment"="x"
"##;

    #[test]
    fn parses_header() {
        let hive = Hive::parse(SAMPLE).unwrap();
        assert_eq!(hive.root(), r"\User\S-1-5-21-0-0-0-1000");
        assert_eq!(hive.arch(), Some(Arch::Win64));
    }

    #[test]
    fn parses_values() {
        let hive = Hive::parse(SAMPLE).unwrap();

        let key = hive.key(r"software\jtest\odd]key").unwrap();
        assert_eq!(key.path(), r"Software\JTest\Odd]Key");
        assert_eq!(key.name(), "Odd]Key");
        assert_eq!(key.string(""), Some("dflt"));
        assert_eq!(key.value("BIN"), Some(&Value::Binary(vec![0, 0xff, 0x10])));
        assert_eq!(
            key.value("multi"),
            Some(&Value::MultiString(vec!["a".into(), "b".into()]))
        );
        assert_eq!(key.string("na\"me"), Some("héllo \"q\" \\ tab\tend ✓ 日本"));
        assert_eq!(key.value("q"), Some(&Value::Qword(0x1122334455)));

        let link = hive.key(r"System\CurrentControlSet").unwrap();
        assert!(link.is_link());
        assert_eq!(
            link.value("SymbolicLinkValue").and_then(Value::as_link),
            Some(r"\Registry\Machine\System\ControlSet001".into())
        );

        let env = hive
            .key(r"System\ControlSet001\Control\Session Manager\Environment")
            .unwrap();
        assert_eq!(
            env.value("comspec"),
            Some(&Value::ExpandString(
                r"%SystemRoot%\system32\cmd.exe".into()
            ))
        );
        assert_eq!(env.dword("Count"), Some(31));
        assert_eq!(env.string("#notcomment"), Some("x"));
    }

    #[test]
    fn reports_bad_lines() {
        let err = Hive::parse(&format!("{SAMPLE}\"unterminated\n")).unwrap_err();
        assert_eq!(err.0, 30);
        assert!(Hive::parse("not a registry").is_err());
    }

    #[test]
    fn children() {
        let hive = Hive::parse(SAMPLE).unwrap();
        assert_eq!(hive.child_names(""), ["Software", "System"]);
        assert_eq!(hive.child_names("software"), ["JTest", "Wine"]);
        assert_eq!(hive.child_names(r"system\controlset001"), ["Control"]);
    }

    #[test]
    fn escapes() {
        assert_eq!(unescape(r"a\x41g", None).0, "aAg");
        // Up to four hex digits are read, which is why Wine pads to four
        // when a hex digit follows.
        assert_eq!(unescape(r"a\x41b", None).0, "a\u{41b}");
        assert_eq!(unescape(r"a\x0041b", None).0, "aAb");
        assert_eq!(unescape(r"\x2713x", None).0, "✓x");
        assert_eq!(unescape(r"\0\101\7", None).0, "\0A\x07");
        assert_eq!(unescape(r"\xzz", None).0, "xzz");
        assert_eq!(unescape(r"ab]cd", Some(']')), ("ab".into(), Some(3)));
        assert_eq!(unescape(r"a\]b]", Some(']')), ("a]b".into(), Some(5)));
        // A surrogate pair, written as two code units.
        assert_eq!(unescape(r"\xd83d\xde00", None).0, "😀");
    }
}
