use serde::Serialize;
use std::fs;
use std::process::Command;
use std::time::Duration;

#[cfg(windows)]
use std::os::windows::process::CommandExt;

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

pub const APP_VERSION: &str = "1.0.1";
pub const DEFAULT_REPO: &str = "omar-elsaghir/fetcher-rust";

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateInfo {
    pub current_version: String,
    pub latest_version: String,
    pub release_url: String,
    pub exe_download_url: Option<String>,
    pub notes: String,
    pub update_available: bool,
    pub ytdlp_latest: Option<String>,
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

async fn fetch_latest_ytdlp_tag(client: &reqwest::Client) -> Option<String> {
    let resp = client
        .get("https://api.github.com/repos/yt-dlp/yt-dlp/releases/latest")
        .header("Accept", "application/vnd.github+json")
        .send()
        .await
        .ok()?;
    if !resp.status().is_success() {
        return None;
    }
    let val: serde_json::Value = resp.json().await.ok()?;
    val.get("tag_name")
        .and_then(|v| v.as_str())
        .map(str::to_string)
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
        .map_err(|e| format!("GitHub check failed: {}", crate::tools::err_chain(&e)))?;

    if !resp.status().is_success() {
        return Err(format!("GitHub returned HTTP {}", resp.status()));
    }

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

    let exe_download_url = val
        .get("assets")
        .and_then(|a| a.as_array())
        .and_then(|assets| {
            assets.iter().find_map(|asset| {
                let name = asset.get("name")?.as_str()?;
                if name.eq_ignore_ascii_case("fetcher-rust.exe") {
                    asset
                        .get("browser_download_url")
                        .and_then(|u| u.as_str())
                        .map(str::to_string)
                } else {
                    None
                }
            })
        });

    let latest = normalize_version(tag);
    let update_available = is_newer_version(&latest, APP_VERSION);
    let ytdlp_latest = fetch_latest_ytdlp_tag(&client).await;

    Ok(UpdateInfo {
        current_version: APP_VERSION.to_string(),
        latest_version: latest,
        release_url,
        exe_download_url,
        notes,
        update_available,
        ytdlp_latest,
    })
}

pub async fn download_and_apply_app_update(exe_url: &str) -> Result<(), String> {
    let current_exe =
        std::env::current_exe().map_err(|e| format!("Cannot locate current exe: {e}"))?;
    let staged_exe = current_exe.with_extension("exe.new");

    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(120))
        .user_agent(format!("Fetcher/{APP_VERSION}"))
        .build()
        .map_err(|e| format!("HTTP client error: {e}"))?;

    let resp = client
        .get(exe_url)
        .send()
        .await
        .map_err(|e| format!("Update download failed: {e}"))?;
    if !resp.status().is_success() {
        return Err(format!("Update download returned HTTP {}", resp.status()));
    }
    let bytes = resp
        .bytes()
        .await
        .map_err(|e| format!("Failed reading update binary: {e}"))?;
    fs::write(&staged_exe, &bytes).map_err(|e| format!("Could not write staged update: {e}"))?;

    #[cfg(windows)]
    {
        let cmd_str = format!(
            "timeout /t 2 /nobreak >nul & move /y \"{}\" \"{}\" & start \"\" \"{}\"",
            staged_exe.to_string_lossy(),
            current_exe.to_string_lossy(),
            current_exe.to_string_lossy()
        );
        Command::new("cmd")
            .args(["/c", &cmd_str])
            .creation_flags(CREATE_NO_WINDOW)
            .spawn()
            .map_err(|e| format!("Could not launch updater swap: {e}"))?;
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_semver_comparison() {
        assert!(is_newer_version("v1.0.2", "1.0.1"));
        assert!(is_newer_version("1.1.0", "1.0.9"));
        assert!(!is_newer_version("v1.0.1", "1.0.1"));
        assert!(!is_newer_version("0.9.9", "1.0.1"));
    }
}
