use serde::Serialize;
use std::time::Duration;

pub const APP_VERSION: &str = "1.0.0";
pub const DEFAULT_REPO: &str = "omar-elsaghir/fetcher-rust";

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateInfo {
    pub current_version: String,
    pub latest_version: String,
    pub release_url: String,
    pub notes: String,
    pub update_available: bool,
}

pub fn normalize_version(raw: &str) -> String {
    let trimmed = raw.trim().trim_start_matches(['v', 'V']).trim();
    if trimmed.is_empty() {
        "0.0.0".to_string()
    } else {
        trimmed.to_string()
    }
}

pub fn is_newer_version(latest: &str, current: &str) -> bool {
    let a = parse_semver(&normalize_version(latest));
    let b = parse_semver(&normalize_version(current));
    a > b
}

fn parse_semver(v: &str) -> (u32, u32, u32) {
    let clean = v.split(['-', '+']).next().unwrap_or("0.0.0");
    let mut parts = [0_u32; 3];
    for (i, tok) in clean.split('.').take(3).enumerate() {
        let digits: String = tok.chars().filter(char::is_ascii_digit).collect();
        parts[i] = digits.parse().unwrap_or(0);
    }
    (parts[0], parts[1], parts[2])
}

pub async fn check_for_updates(repo: Option<&str>) -> Result<UpdateInfo, String> {
    let slug = repo
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(DEFAULT_REPO);

    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(15))
        .user_agent(format!("Fetcher/{APP_VERSION}"))
        .build()
        .map_err(|e| format!("HTTP client error: {e}"))?;

    let api_url = format!("https://api.github.com/repos/{slug}/releases/latest");
    let resp = client
        .get(&api_url)
        .header("Accept", "application/vnd.github+json")
        .send()
        .await
        .map_err(|e| format!("GitHub check failed: {e}"))?;

    if resp.status().is_success() {
        let val: serde_json::Value = resp
            .json()
            .await
            .map_err(|e| format!("Invalid GitHub JSON: {e}"))?;
        let tag = val
            .get("tag_name")
            .and_then(|v| v.as_str())
            .ok_or_else(|| "Release tag_name missing".to_string())?;
        let release_url = val
            .get("html_url")
            .and_then(|v| v.as_str())
            .unwrap_or(&format!("https://github.com/{slug}/releases"))
            .to_string();
        let notes = val
            .get("body")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        let latest = normalize_version(tag);
        let update_available = is_newer_version(&latest, APP_VERSION);
        return Ok(UpdateInfo {
            current_version: APP_VERSION.to_string(),
            latest_version: latest,
            release_url,
            notes,
            update_available,
        });
    }

    Err(format!("GitHub returned HTTP {}", resp.status()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_semver_comparison() {
        assert!(is_newer_version("v1.0.1", "1.0.0"));
        assert!(is_newer_version("1.1.0", "1.0.9"));
        assert!(!is_newer_version("v1.0.0", "1.0.0"));
        assert!(!is_newer_version("0.9.9", "1.0.0"));
    }
}
