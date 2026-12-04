//! Resolving which Studio build to bootstrap.
//!
//! The Windows installer asks the client-settings service for the current
//! `WindowsStudio64` build. When a non-production channel is configured it
//! asks for that channel first and falls back to production if that fails.

use serde::Deserialize;

use crate::error::{Error, Result};

/// Base URL of the client-settings service.
pub const CLIENT_SETTINGS_URL: &str = "https://clientsettingscdn.roblox.com";

/// Binary type the Windows Studio installer asks for.
pub const BINARY_TYPE: &str = "WindowsStudio64";

/// Name of the production channel. Both spellings are accepted.
pub const PRODUCTION_CHANNEL: &str = "production";

/// Returns `true` if `channel` refers to the production channel.
pub fn is_production(channel: &str) -> bool {
    channel.is_empty()
        || channel.eq_ignore_ascii_case(PRODUCTION_CHANNEL)
        || channel.eq_ignore_ascii_case("live")
}

/// A Studio build, as returned by `/v2/client-version/WindowsStudio64`.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ClientVersion {
    /// Human-readable version, e.g. `0.749.0.7491426`.
    pub version: String,
    /// Deployment GUID, e.g. `version-7f4fdf0456f844a4`. This names the
    /// files on the CDN and the install folder.
    pub client_version_upload: String,
    #[serde(default)]
    pub bootstrapper_version: String,
}

/// A resolved build together with the channel it actually came from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedVersion {
    pub version: ClientVersion,
    /// The channel the build belongs to; `production` after a fallback.
    pub channel: String,
}

impl ResolvedVersion {
    /// The base URL that packages for this build are downloaded from.
    pub fn cdn_base(&self, cdn_host: &str) -> String {
        cdn_base(cdn_host, &self.channel)
    }
}

/// The installer serves non-production channels from `/channel/common`.
pub fn cdn_base(cdn_host: &str, channel: &str) -> String {
    let host = cdn_host.trim_end_matches('/');
    if is_production(channel) {
        host.to_owned()
    } else {
        format!("{host}/channel/common")
    }
}

/// Fetches the build for `channel`, falling back to production like the
/// Windows installer does.
pub async fn resolve(client: &reqwest::Client, channel: &str) -> Result<ResolvedVersion> {
    if !is_production(channel) {
        match fetch(client, Some(channel)).await {
            Ok(version) => {
                return Ok(ResolvedVersion {
                    version,
                    channel: channel.to_owned(),
                });
            }
            Err(err) => tracing::warn!(
                "Channel {channel} version fetch failed, falling back to production: {err}"
            ),
        }
    }
    Ok(ResolvedVersion {
        version: fetch(client, None).await?,
        channel: PRODUCTION_CHANNEL.to_owned(),
    })
}

/// Fetches the current build for a channel (`None` for production).
pub async fn fetch(client: &reqwest::Client, channel: Option<&str>) -> Result<ClientVersion> {
    let url = match channel {
        Some(channel) => {
            format!("{CLIENT_SETTINGS_URL}/v2/client-version/{BINARY_TYPE}/channel/{channel}")
        }
        None => format!("{CLIENT_SETTINGS_URL}/v2/client-version/{BINARY_TYPE}"),
    };
    let http = |source| Error::Http {
        url: url.clone(),
        source,
    };
    let body = client
        .get(&url)
        .send()
        .await
        .and_then(|r| r.error_for_status())
        .map_err(http)?
        .text()
        .await
        .map_err(http)?;
    let version: ClientVersion =
        serde_json::from_str(&body).map_err(|e| Error::InvalidVersion {
            url: url.clone(),
            reason: e.to_string(),
        })?;
    if !version.client_version_upload.starts_with("version-") {
        return Err(Error::InvalidVersion {
            url,
            reason: format!("unexpected GUID {:?}", version.client_version_upload),
        });
    }
    Ok(version)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_response() {
        let v: ClientVersion = serde_json::from_str(
            r#"{"version":"0.749.0.7491426","clientVersionUpload":"version-7f4fdf0456f844a4","bootstrapperVersion":""}"#,
        )
        .unwrap();
        assert_eq!(v.client_version_upload, "version-7f4fdf0456f844a4");
    }

    #[test]
    fn channel_base() {
        assert_eq!(
            cdn_base("https://setup.rbxcdn.com/", "LIVE"),
            "https://setup.rbxcdn.com"
        );
        assert_eq!(
            cdn_base("https://setup.rbxcdn.com", "zbeta"),
            "https://setup.rbxcdn.com/channel/common"
        );
    }
}
