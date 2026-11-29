//! The latest GitHub release and the archive built for this system.

use std::time::Duration;

use anyhow::{bail, Context, Result};
use reqwest::blocking::Client;
use serde_json::Value;

use super::hash::SUMS;
use super::version;

const REPO: &str = "junioroo/goodagent";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Asset {
    pub name: String,
    pub url: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Release {
    /// Without the leading `v`, e.g. "0.2.0".
    pub version: String,
    pub archive: Asset,
    pub sums: Asset,
}

/// The latest release when it's newer than this app; None when there's nothing newer.
pub fn latest() -> Result<Option<Release>> {
    let url = format!("https://api.github.com/repos/{REPO}/releases/latest");
    let response = client()?
        .get(url)
        .header("Accept", "application/vnd.github+json")
        .send()?;
    if response.status() == reqwest::StatusCode::NOT_FOUND {
        return Ok(None);
    }
    let json: Value = response.error_for_status()?.json()?;
    newer(&json, super::CURRENT, target())
}

/// The release in GitHub's `json` when it's newer than `current`, with the archive for
/// `target`.
pub fn newer(json: &Value, current: &str, target: Option<&str>) -> Result<Option<Release>> {
    let tag = json["tag_name"].as_str().unwrap_or_default();
    if !version::is_newer(tag, current) {
        return Ok(None);
    }
    let target = target.context("GoodAgent isn't built for this system")?;
    let name = format!("goodagent-{tag}-{target}.{}", extension(target));
    Ok(Some(Release {
        version: tag.trim_start_matches('v').to_string(),
        archive: asset(json, &name)?,
        sums: asset(json, SUMS)?,
    }))
}

fn asset(json: &Value, name: &str) -> Result<Asset> {
    let found = json["assets"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|asset| asset["name"].as_str() == Some(name));
    let Some(url) = found.and_then(|asset| asset["browser_download_url"].as_str()) else {
        bail!("the release has no {name}");
    };
    Ok(Asset {
        name: name.to_string(),
        url: url.to_string(),
    })
}

/// The build target the release workflow uses for this system.
pub fn target() -> Option<&'static str> {
    match (std::env::consts::OS, std::env::consts::ARCH) {
        ("windows", "x86_64") => Some("x86_64-pc-windows-msvc"),
        ("macos", "aarch64") => Some("aarch64-apple-darwin"),
        ("macos", "x86_64") => Some("x86_64-apple-darwin"),
        ("linux", "x86_64") => Some("x86_64-unknown-linux-gnu"),
        _ => None,
    }
}

fn extension(target: &str) -> &'static str {
    if target.contains("windows") {
        "zip"
    } else {
        "tar.gz"
    }
}

pub fn client() -> reqwest::Result<Client> {
    Client::builder()
        .user_agent("GoodAgent")
        .connect_timeout(Duration::from_secs(15))
        .timeout(Duration::from_secs(600))
        .build()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn github(tag: &str) -> Value {
        let file = |name: &str| json!({ "name": name, "browser_download_url": format!("https://dl/{name}") });
        json!({
            "tag_name": tag,
            "html_url": "https://github.com/r/releases/v1",
            "assets": [
                file(&format!("goodagent-{tag}-x86_64-pc-windows-msvc.zip")),
                file(&format!("goodagent-{tag}-aarch64-apple-darwin.tar.gz")),
                file(SUMS),
            ]
        })
    }

    #[test]
    fn a_newer_release_gives_this_systems_archive_and_checksums() {
        let release = newer(&github("v0.2.0"), "0.1.2", Some("aarch64-apple-darwin"))
            .unwrap()
            .unwrap();
        assert_eq!(release.version, "0.2.0");
        assert_eq!(
            release.archive.name,
            "goodagent-v0.2.0-aarch64-apple-darwin.tar.gz"
        );
        assert_eq!(release.sums.url, "https://dl/SHA256SUMS");
        let windows = newer(&github("v0.2.0"), "0.1.2", Some("x86_64-pc-windows-msvc"));
        assert!(windows.unwrap().unwrap().archive.name.ends_with(".zip"));
    }

    #[test]
    fn same_version_is_nothing_and_a_missing_build_is_an_error() {
        let same = newer(&github("v0.1.2"), "0.1.2", Some("aarch64-apple-darwin"));
        assert_eq!(same.unwrap(), None);
        let linux = newer(&github("v0.2.0"), "0.1.2", Some("x86_64-unknown-linux-gnu"));
        assert!(linux.is_err(), "no Linux archive in this release");
        assert!(newer(&github("v0.2.0"), "0.1.2", None).is_err());
    }
}
