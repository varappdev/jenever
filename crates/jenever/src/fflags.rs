//! Studio's fast flags: Roblox's feature switches, which Studio reads from
//! `ClientSettings/ClientAppSettings.json` in its version folder when it
//! starts.
//!
//! Jenever keeps its own list in `fflags.json` beside its settings, with
//! flags that are switched off, and writes the ones that are on into
//! Studio's folder whenever it changes and after every Studio update (an
//! update installs into a new folder). Until that list exists, Jenever
//! leaves Studio's file alone.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::config::{Dirs, write_atomic};
use crate::error::{Error, IoContext, Result};

/// What a flag holds, from the part of its name after the scope.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// `FFlag…`: True or False.
    Bool,
    /// `FInt…`: a 32-bit whole number.
    Int,
    /// `FString…`: any text.
    String,
    /// `FLog…`: a log level, a whole number.
    Log,
}

impl Kind {
    pub fn label(self) -> &'static str {
        match self {
            Kind::Bool => "bool",
            Kind::Int => "int",
            Kind::String => "string",
            Kind::Log => "log",
        }
    }

    /// A value to start a new flag of this kind with.
    pub fn default_value(self) -> &'static str {
        match self {
            Kind::Bool => "True",
            Kind::Int | Kind::Log => "0",
            Kind::String => "",
        }
    }
}

/// When Roblox reads a flag, from the start of its name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scope {
    /// `F…`: read once, when Studio starts.
    Fast,
    /// `DF…`: can change while Studio runs.
    Dynamic,
    /// `SF…`: kept in step with the server.
    Synchronised,
}

impl Scope {
    pub fn label(self) -> &'static str {
        match self {
            Scope::Fast => "static",
            Scope::Dynamic => "dynamic",
            Scope::Synchronised => "synchronised",
        }
    }
}

/// Reads a flag's scope and kind from its name, as Roblox does:
/// `[D|S]F{Flag|Int|String|Log}Name`.
pub fn parse_name(name: &str) -> Result<(Scope, Kind), String> {
    let (scope, rest) = if let Some(rest) = name.strip_prefix("DF") {
        (Scope::Dynamic, rest)
    } else if let Some(rest) = name.strip_prefix("SF") {
        (Scope::Synchronised, rest)
    } else if let Some(rest) = name.strip_prefix('F') {
        (Scope::Fast, rest)
    } else {
        return Err("A flag's name starts with F, DF or SF".into());
    };
    let (kind, base) = [
        ("Flag", Kind::Bool),
        ("Int", Kind::Int),
        ("String", Kind::String),
        ("Log", Kind::Log),
    ]
    .into_iter()
    .find_map(|(prefix, kind)| rest.strip_prefix(prefix).map(|base| (kind, base)))
    .ok_or("After F, DF or SF comes Flag, Int, String or Log")?;
    if base.is_empty() {
        return Err("The name needs something after its type".into());
    }
    if !base.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
        return Err("Names have only letters, digits and _".into());
    }
    Ok((scope, kind))
}

/// Checks that a value suits the kind of flag.
pub fn check_value(kind: Kind, value: &str) -> Result<(), String> {
    match kind {
        Kind::Bool if parse_bool(value).is_none() => Err("Must be True or False".into()),
        Kind::Int if value.trim().parse::<i32>().is_err() => {
            Err("Must be a whole number (32-bit)".into())
        }
        Kind::Log if value.trim().parse::<i64>().is_err() => Err("Must be a whole number".into()),
        _ => Ok(()),
    }
}

pub fn parse_bool(value: &str) -> Option<bool> {
    match value.trim() {
        v if v.eq_ignore_ascii_case("true") => Some(true),
        v if v.eq_ignore_ascii_case("false") => Some(false),
        _ => None,
    }
}

/// What is wrong with a flag, if anything: its name, then its value.
pub fn problem(name: &str, value: &str) -> Option<String> {
    match parse_name(name) {
        Ok((_, kind)) => check_value(kind, value).err(),
        Err(e) => Some(e),
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Flag {
    pub name: String,
    /// Kept as text, as Studio's file has it.
    pub value: String,
    /// Off flags stay in the list but are not given to Studio.
    #[serde(default = "yes")]
    pub enabled: bool,
}

fn yes() -> bool {
    true
}

impl Flag {
    pub fn new(name: impl Into<String>, value: impl Into<String>) -> Self {
        Flag {
            name: name.into(),
            value: value.into(),
            enabled: true,
        }
    }

    pub fn kind(&self) -> Option<Kind> {
        parse_name(&self.name).ok().map(|(_, kind)| kind)
    }

    pub fn problem(&self) -> Option<String> {
        problem(&self.name, &self.value)
    }
}

/// Jenever's list of flags, in the order they were added.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct FlagSet {
    pub flags: Vec<Flag>,
}

impl FlagSet {
    pub fn path() -> PathBuf {
        Dirs::get().config.join("fflags.json")
    }

    /// The saved list, or `None` if Jenever has never managed flags.
    pub fn load() -> Result<Option<Self>> {
        let path = Self::path();
        match std::fs::read_to_string(&path) {
            Ok(text) => serde_json::from_str(&text)
                .map(Some)
                .map_err(|source| Error::InvalidFlagsFile { path, source }),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e).at(path),
        }
    }

    pub fn save(&self) -> Result<()> {
        let mut text =
            serde_json::to_string_pretty(self).expect("a list of flags always serialises");
        text.push('\n');
        write_atomic(&Self::path(), text.as_bytes())
    }

    pub fn get(&self, name: &str) -> Option<&Flag> {
        self.flags.iter().find(|f| f.name == name)
    }

    pub fn get_mut(&mut self, name: &str) -> Option<&mut Flag> {
        self.flags.iter_mut().find(|f| f.name == name)
    }

    /// Sets a flag and turns it on, adding it at the end if it is new.
    pub fn set(&mut self, name: &str, value: &str) {
        match self.get_mut(name) {
            Some(flag) => {
                flag.value = value.to_owned();
                flag.enabled = true;
            }
            None => self.flags.push(Flag::new(name, value)),
        }
    }

    pub fn remove(&mut self, name: &str) -> Option<Flag> {
        let i = self.flags.iter().position(|f| f.name == name)?;
        Some(self.flags.remove(i))
    }

    pub fn enabled(&self) -> impl Iterator<Item = &Flag> {
        self.flags.iter().filter(|f| f.enabled)
    }

    /// Adds or updates every flag of `other`, keeping the rest.
    /// Returns how many were new and how many were changed.
    pub fn merge(&mut self, other: Vec<Flag>) -> (usize, usize) {
        let (mut added, mut changed) = (0, 0);
        for flag in other {
            match self.get_mut(&flag.name) {
                Some(old) if *old == flag => {}
                Some(old) => {
                    *old = flag;
                    changed += 1;
                }
                None => {
                    self.flags.push(flag);
                    added += 1;
                }
            }
        }
        (added, changed)
    }

    /// The flags that are on, as Studio's JSON.
    pub fn to_json(&self) -> String {
        let map: Map<String, Value> = self
            .enabled()
            .map(|f| (f.name.clone(), Value::String(f.value.clone())))
            .collect();
        let mut text = serde_json::to_string_pretty(&Value::Object(map))
            .expect("a map of strings always serialises");
        text.push('\n');
        text
    }

    /// Writes the flags that are on into a Studio version folder.
    pub fn write_to(&self, deployment_dir: &Path) -> Result<()> {
        write_atomic(&studio_file(deployment_dir), self.to_json().as_bytes())
    }
}

/// Where Studio reads its flags in a version folder.
pub fn studio_file(deployment_dir: &Path) -> PathBuf {
    deployment_dir
        .join("ClientSettings")
        .join("ClientAppSettings.json")
}

/// Reads Studio's JSON (or any `{"Name": value}` object). True and false
/// become `True` and `False`, numbers their digits; anything else that is
/// not text is refused, as Studio would ignore it.
pub fn parse_json(text: &str) -> Result<Vec<Flag>> {
    let text = text.trim_start_matches('\u{feff}');
    let value: Value = serde_json::from_str(text).map_err(Error::NotJson)?;
    let Value::Object(map) = value else {
        return Err(Error::FlagsNotObject);
    };
    map.into_iter()
        .map(|(name, value)| {
            let value = match value {
                Value::String(s) => s,
                Value::Bool(true) => "True".into(),
                Value::Bool(false) => "False".into(),
                Value::Number(n) => n.to_string(),
                other => {
                    return Err(Error::BadFlagValue {
                        name,
                        value: other.to_string(),
                    });
                }
            };
            Ok(Flag::new(name.trim(), value))
        })
        .collect()
}

/// The flags in an installed Studio's folder, if it has any.
pub fn read_studio(deployment_dir: &Path) -> Option<Vec<Flag>> {
    let text = std::fs::read_to_string(studio_file(deployment_dir)).ok()?;
    match parse_json(&text) {
        Ok(flags) => Some(flags),
        Err(e) => {
            tracing::warn!("ignoring Studio's ClientAppSettings.json: {e:#}");
            None
        }
    }
}

/// Gives a Studio version folder Jenever's flags, when Jenever has a list.
pub fn sync(deployment_dir: &Path) -> Result<()> {
    if let Some(set) = FlagSet::load()? {
        set.write_to(deployment_dir)?;
    }
    Ok(())
}

/// A common setting made of fast flags, picked from a list of choices.
pub struct Preset {
    pub title: &'static str,
    pub description: &'static str,
    /// The first choice sets nothing: Roblox's default.
    pub choices: &'static [Choice],
}

pub struct Choice {
    pub label: &'static str,
    pub flags: &'static [(&'static str, &'static str)],
}

const fn choice(label: &'static str, flags: &'static [(&'static str, &'static str)]) -> Choice {
    Choice { label, flags }
}

const DEFAULT: Choice = choice("Default", &[]);

pub const PRESETS: &[Preset] = &[
    Preset {
        title: "Graphics API",
        description: "Vulkan skips DXVK's translation of Direct3D; try it if the viewport \
                      is slow or glitches",
        choices: &[
            DEFAULT,
            choice("Direct3D 11", &[("FFlagDebugGraphicsPreferD3D11", "True")]),
            choice("Vulkan", &[("FFlagDebugGraphicsPreferVulkan", "True")]),
            choice("OpenGL", &[("FFlagDebugGraphicsPreferOpenGL", "True")]),
        ],
    },
    Preset {
        title: "Frame rate limit",
        description: "The task scheduler's target frame rate",
        choices: &[
            DEFAULT,
            choice("30", &[("DFIntTaskSchedulerTargetFps", "30")]),
            choice("60", &[("DFIntTaskSchedulerTargetFps", "60")]),
            choice("120", &[("DFIntTaskSchedulerTargetFps", "120")]),
            choice("144", &[("DFIntTaskSchedulerTargetFps", "144")]),
            choice("165", &[("DFIntTaskSchedulerTargetFps", "165")]),
            choice("240", &[("DFIntTaskSchedulerTargetFps", "240")]),
        ],
    },
    Preset {
        title: "Anti-aliasing",
        description: "Force a number of MSAA samples",
        choices: &[
            DEFAULT,
            choice("Off", &[("FIntDebugForceMSAASamples", "0")]),
            choice("2×", &[("FIntDebugForceMSAASamples", "2")]),
            choice("4×", &[("FIntDebugForceMSAASamples", "4")]),
            choice("8×", &[("FIntDebugForceMSAASamples", "8")]),
        ],
    },
];

impl Preset {
    /// Every flag any choice sets.
    pub fn flag_names(&self) -> impl Iterator<Item = &'static str> + '_ {
        let mut seen = Vec::new();
        self.choices
            .iter()
            .flat_map(|c| c.flags.iter().map(|(name, _)| *name))
            .filter(move |name| {
                let new = !seen.contains(name);
                seen.push(name);
                new
            })
    }

    /// The choice the flags match: `Some(i)`, or `None` when they are set
    /// in a way none of the choices is.
    pub fn current(&self, set: &FlagSet) -> Option<usize> {
        let on: Vec<&Flag> = self
            .flag_names()
            .filter_map(|name| set.get(name).filter(|f| f.enabled))
            .collect();
        self.choices.iter().position(|choice| {
            choice.flags.len() == on.len()
                && choice.flags.iter().all(|(name, value)| {
                    on.iter()
                        .any(|f| f.name == *name && f.value.trim().eq_ignore_ascii_case(value))
                })
        })
    }

    /// Makes the flags match a choice, removing this preset's other flags.
    pub fn apply(&self, set: &mut FlagSet, choice: usize) {
        for name in self.flag_names().collect::<Vec<_>>() {
            set.remove(name);
        }
        for (name, value) in self.choices[choice].flags {
            set.set(name, value);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names() {
        assert_eq!(parse_name("FFlagFoo"), Ok((Scope::Fast, Kind::Bool)));
        assert_eq!(
            parse_name("DFIntTaskSchedulerTargetFps"),
            Ok((Scope::Dynamic, Kind::Int))
        );
        assert_eq!(parse_name("SFFlagX"), Ok((Scope::Synchronised, Kind::Bool)));
        assert_eq!(parse_name("FStringA_b"), Ok((Scope::Fast, Kind::String)));
        assert_eq!(parse_name("DFLogNetwork"), Ok((Scope::Dynamic, Kind::Log)));
        assert!(parse_name("FFlag").is_err());
        assert!(parse_name("Flag").is_err());
        assert!(parse_name("FBoolX").is_err());
        assert!(parse_name("FFlag Foo").is_err());
    }

    #[test]
    fn values() {
        assert!(problem("FFlagA", "true").is_none());
        assert!(problem("FFlagA", "False").is_none());
        assert!(problem("FFlagA", "1").is_some());
        assert!(problem("FIntA", "-12").is_none());
        assert!(problem("FIntA", "3000000000").is_some());
        assert!(problem("FIntA", "1.5").is_some());
        assert!(problem("FStringA", "anything").is_none());
    }

    #[test]
    fn json_round_trip() {
        let flags =
            parse_json(r#"{"FFlagA": true, "DFIntB": 60, "FStringC": "x", "FFlagD": "False"}"#)
                .unwrap();
        let values: Vec<_> = flags.iter().map(|f| f.value.as_str()).collect();
        assert_eq!(values, ["True", "60", "x", "False"]);
        let mut set = FlagSet { flags };
        set.get_mut("FStringC").unwrap().enabled = false;
        let back = parse_json(&set.to_json()).unwrap();
        let names: Vec<_> = back.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(names, ["FFlagA", "DFIntB", "FFlagD"]);
        assert!(parse_json("[1]").is_err());
        assert!(parse_json(r#"{"FFlagA": null}"#).is_err());
    }

    #[test]
    fn merge() {
        let mut set = FlagSet {
            flags: vec![Flag::new("FFlagA", "True"), Flag::new("FIntB", "1")],
        };
        let counts = set.merge(vec![Flag::new("FIntB", "2"), Flag::new("FFlagC", "False")]);
        assert_eq!(counts, (1, 1));
        assert_eq!(set.get("FIntB").unwrap().value, "2");
        assert_eq!(set.flags.len(), 3);
    }

    #[test]
    fn presets() {
        let fps = PRESETS
            .iter()
            .find(|p| p.title == "Frame rate limit")
            .unwrap();
        let mut set = FlagSet::default();
        assert_eq!(fps.current(&set), Some(0));
        fps.apply(&mut set, 2);
        assert_eq!(set.flags.len(), 1);
        assert_eq!(fps.current(&set), Some(2));
        fps.apply(&mut set, 4);
        assert_eq!(fps.current(&set), Some(4));
        assert_eq!(set.get("DFIntTaskSchedulerTargetFps").unwrap().value, "144");
        set.get_mut("DFIntTaskSchedulerTargetFps").unwrap().value = "75".into();
        assert_eq!(fps.current(&set), None);
        set.get_mut("DFIntTaskSchedulerTargetFps").unwrap().enabled = false;
        assert_eq!(fps.current(&set), Some(0));
        fps.apply(&mut set, 0);
        assert!(set.flags.is_empty());
        for preset in PRESETS {
            for choice in preset.choices {
                for (name, value) in choice.flags {
                    assert_eq!(problem(name, value), None, "{name}");
                }
            }
        }
    }
}
