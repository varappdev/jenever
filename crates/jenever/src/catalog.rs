//! Every fast flag Studio has, from MaximumADHD's Roblox Client Tracker,
//! which lists the flags compiled into each production Studio build.
//!
//! Roblox's own client settings API is no use for this: it only lists the
//! flags Roblox sets from its servers, and leaves out most of the ones
//! people set themselves.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use crate::config::{Dirs, write_atomic};
use crate::error::{Error, HttpContext, Result};

const BASE: &str = "https://raw.githubusercontent.com/MaximumADHD/Roblox-Client-Tracker/roblox";
/// The tracker's page, for people who want to look a flag up.
pub const TRACKER_URL: &str = "https://github.com/MaximumADHD/Roblox-Client-Tracker";
/// How long a downloaded list is trusted before it is fetched again.
const MAX_AGE: Duration = Duration::from_secs(6 * 60 * 60);

#[derive(Default)]
pub struct Catalog {
    names: HashSet<String>,
    /// Lowercased names, for case-insensitive lookups and suggestions.
    lower: HashMap<String, String>,
    /// Lowercased names without their scope and type, for names written
    /// with the wrong prefix.
    by_base: HashMap<String, Vec<String>>,
    /// The Studio build the list comes from (`version-…`).
    pub version: Option<String>,
    pub fetched: Option<SystemTime>,
}

impl std::fmt::Debug for Catalog {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Catalog")
            .field("flags", &self.names.len())
            .field("version", &self.version)
            .finish()
    }
}

/// What the list says about a flag's name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Lookup {
    Known,
    /// Not in Studio. `suggestion` is a flag with the same name but a
    /// different prefix or capitalisation.
    Unknown {
        suggestion: Option<String>,
    },
}

impl Catalog {
    /// Reads the tracker's `FVariables.txt`: one `[C++] DFFlagName` a line.
    pub fn parse(text: &str, version: Option<String>) -> Self {
        let mut catalog = Catalog {
            version,
            ..Catalog::default()
        };
        for line in text.lines() {
            let name = match line.split_once("] ") {
                Some((_, name)) => name.trim(),
                None => line.trim(),
            };
            if crate::fflags::parse_name(name).is_err() {
                continue;
            }
            let lower = name.to_ascii_lowercase();
            catalog
                .by_base
                .entry(base_name(&lower).to_owned())
                .or_default()
                .push(name.to_owned());
            catalog.lower.insert(lower, name.to_owned());
            catalog.names.insert(name.to_owned());
        }
        catalog
    }

    pub fn len(&self) -> usize {
        self.names.len()
    }

    pub fn lookup(&self, name: &str) -> Lookup {
        if self.names.contains(name) {
            return Lookup::Known;
        }
        let lower = name.to_ascii_lowercase();
        let suggestion = self.lower.get(&lower).cloned().or_else(|| {
            self.by_base
                .get(base_name(&lower))
                .and_then(|names| names.first().cloned())
        });
        Lookup::Unknown { suggestion }
    }

    /// Up to `limit` flags whose names contain every word of `query`,
    /// those starting with it first, then the shortest.
    pub fn suggest(&self, query: &str, limit: usize) -> Vec<String> {
        let query = query.trim().to_ascii_lowercase();
        if query.len() < 3 {
            return Vec::new();
        }
        let words: Vec<&str> = query.split_whitespace().collect();
        let mut hits: Vec<(&String, &String)> = self
            .lower
            .iter()
            .filter(|(lower, _)| words.iter().all(|w| lower.contains(w)))
            .collect();
        hits.sort_by_key(|(lower, name)| {
            let starts = lower.starts_with(&query) || base_name(lower).starts_with(&query);
            (!starts, name.len(), (*name).clone())
        });
        hits.into_iter()
            .take(limit)
            .map(|(_, name)| name.clone())
            .collect()
    }

    /// Whether the list should be fetched again: it is old, or for another
    /// Studio than the one installed.
    pub fn is_stale(&self, installed: Option<&str>) -> bool {
        let old = self
            .fetched
            .and_then(|t| t.elapsed().ok())
            .is_none_or(|age| age > MAX_AGE);
        let other_build = matches!((installed, &self.version), (Some(i), Some(v)) if i != v);
        old || other_build
    }
}

/// A lowercased name without `DF`/`SF`/`F` and its type.
fn base_name(lower: &str) -> &str {
    ["df", "sf", "f"]
        .iter()
        .find_map(|p| lower.strip_prefix(p))
        .and_then(|rest| {
            ["flag", "int", "string", "log"]
                .iter()
                .find_map(|t| rest.strip_prefix(t))
        })
        .unwrap_or(lower)
}

fn cache_dir() -> PathBuf {
    Dirs::get().cache.join("flag-list")
}

/// The list downloaded last time, if any.
pub fn cached() -> Option<Catalog> {
    let dir = cache_dir();
    let list = dir.join("FVariables.txt");
    let text = std::fs::read_to_string(&list).ok()?;
    let version = std::fs::read_to_string(dir.join("version-guid.txt"))
        .ok()
        .map(|v| v.trim().to_owned())
        .filter(|v| !v.is_empty());
    let mut catalog = Catalog::parse(&text, version);
    catalog.fetched = std::fs::metadata(&list).and_then(|m| m.modified()).ok();
    (catalog.len() > 0).then_some(catalog)
}

/// Downloads the newest list and keeps it for next time.
pub async fn fetch(client: &reqwest::Client) -> Result<Catalog> {
    let get = |file: &'static str| async move {
        let url = format!("{BASE}/{file}");
        client
            .get(&url)
            .send()
            .await
            .and_then(|r| r.error_for_status())
            .for_url(&url)?
            .text()
            .await
            .for_url(url)
    };
    let (list, version) = futures::join!(get("FVariables.txt"), get("version-guid.txt"));
    let list = list?;
    let version = version
        .ok()
        .map(|v| v.trim().to_owned())
        .filter(|v| v.starts_with("version-"));
    let mut catalog = Catalog::parse(&list, version.clone());
    if catalog.len() < 1000 {
        return Err(Error::BrokenCatalog(catalog.len()));
    }
    let dir = cache_dir();
    write_atomic(&dir.join("FVariables.txt"), list.as_bytes())?;
    write_atomic(
        &dir.join("version-guid.txt"),
        version.unwrap_or_default().as_bytes(),
    )?;
    catalog.fetched = Some(SystemTime::now());
    Ok(catalog)
}

/// What the page gets: the list to use, and why a fresh one could not be
/// had.
#[derive(Debug, Clone)]
pub struct Loaded {
    pub catalog: Option<Arc<Catalog>>,
    pub error: Option<String>,
}

/// The cached list if it is fresh for `installed`, or else a new one,
/// falling back to the cache when the download fails.
pub async fn load(installed: Option<String>, force: bool) -> Loaded {
    let cached = tokio::task::spawn_blocking(cached).await.ok().flatten();
    if let Some(c) = &cached
        && !force
        && !c.is_stale(installed.as_deref())
    {
        return Loaded {
            catalog: cached.map(Arc::new),
            error: None,
        };
    }
    match fetch(&crate::gin::client()).await {
        Ok(c) => Loaded {
            catalog: Some(Arc::new(c)),
            error: None,
        },
        Err(e) => {
            tracing::warn!("{e:#}");
            Loaded {
                catalog: cached.map(Arc::new),
                error: Some(format!("{e:#}")),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LIST: &str = "[C++] DFIntTaskSchedulerTargetFps\n[C++] FFlagDebugGraphicsPreferVulkan\n\
                        [Lua] FFlagAlwaysShowVRToggleV3\n[Com] FFlagRtMessaging\nnot a flag\n";

    #[test]
    fn parses_and_looks_up() {
        let c = Catalog::parse(LIST, Some("version-1".into()));
        assert_eq!(c.len(), 4);
        assert_eq!(c.lookup("FFlagRtMessaging"), Lookup::Known);
        // Wrong prefix: DFInt, not FInt.
        assert_eq!(
            c.lookup("FIntTaskSchedulerTargetFps"),
            Lookup::Unknown {
                suggestion: Some("DFIntTaskSchedulerTargetFps".into())
            }
        );
        // Wrong capitalisation.
        assert_eq!(
            c.lookup("FFlagDebugGraphicsPreferVULKAN"),
            Lookup::Unknown {
                suggestion: Some("FFlagDebugGraphicsPreferVulkan".into())
            }
        );
        assert_eq!(
            c.lookup("FFlagDisablePostFx"),
            Lookup::Unknown { suggestion: None }
        );
    }

    #[test]
    fn suggests() {
        let c = Catalog::parse(LIST, None);
        assert_eq!(c.suggest("vulkan", 5), ["FFlagDebugGraphicsPreferVulkan"]);
        assert_eq!(
            c.suggest("taskscheduler", 5),
            ["DFIntTaskSchedulerTargetFps"]
        );
        assert_eq!(
            c.suggest("prefer vulkan", 5),
            ["FFlagDebugGraphicsPreferVulkan"]
        );
        assert!(c.suggest("vu", 5).is_empty());
    }

    #[test]
    fn staleness() {
        let mut c = Catalog::parse(LIST, Some("version-a".into()));
        assert!(c.is_stale(None));
        c.fetched = Some(SystemTime::now());
        assert!(!c.is_stale(None));
        assert!(!c.is_stale(Some("version-a")));
        assert!(c.is_stale(Some("version-b")));
    }
}
