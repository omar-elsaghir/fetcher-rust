use serde::Serialize;
use sha2::{Digest, Sha256};
use std::fs;
#[cfg(windows)]
use std::process::Command;
use std::time::Duration;

#[cfg(windows)]
use std::os::windows::process::CommandExt;

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

pub const APP_VERSION: &str = env!("CARGO_PKG_VERSION");
pub const DEFAULT_REPO: &str = "omar-elsaghir/fetcher-rust";

fn is_valid_repo_slug(slug: &str) -> bool {
    let mut parts = slug.split('/');
    let (Some(owner), Some(repo), None) = (parts.next(), parts.next(), parts.next()) else {
        return false;
    };
    let valid_part = |p: &str| {
        !p.is_empty()
            && p != "."
            && p != ".."
            && p.chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_' || c == '.')
    };
    valid_part(owner) && valid_part(repo)
}

fn is_allowed_update_url(url: &str) -> bool {
    let Ok(parsed) = reqwest::Url::parse(url) else {
        return false;
    };
    if parsed.scheme() != "https" {
        return false;
    }
    let Some(host) = parsed.host_str() else {
        return false;
    };
    if host.eq_ignore_ascii_case("github.com") {
        let prefix = format!("/{DEFAULT_REPO}/releases/download/");
        return parsed.path().starts_with(&prefix);
    }
    false
}

fn sha256sums_url_for(exe_url: &str) -> Result<String, String> {
    let (base, _) = exe_url
        .rsplit_once('/')
        .ok_or_else(|| "Invalid release asset URL.".to_string())?;
    Ok(format!("{base}/SHA256SUMS.txt"))
}

fn parse_expected_sha256(sums_text: &str, filename: &str) -> Option<String> {
    for line in sums_text.lines() {
        let mut parts = line.split_whitespace();
        let (Some(hash), Some(name)) = (parts.next(), parts.next()) else {
            continue;
        };
        let clean_name = name.trim_start_matches('*');
        if clean_name.eq_ignore_ascii_case(filename)
            && hash.len() == 64
            && hash.chars().all(|c| c.is_ascii_hexdigit())
        {
            return Some(hash.to_ascii_lowercase());
        }
    }
    None
}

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
    if !is_valid_repo_slug(slug) {
        return Err("Invalid GitHub repository slug.".to_string());
    }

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
    if !cfg!(windows) {
        return Err("Self-update is only supported on Windows.".to_string());
    }
    if !is_allowed_update_url(exe_url) {
        return Err("Update URL must be an HTTPS GitHub release URL.".to_string());
    }

    let current_exe =
        std::env::current_exe().map_err(|e| format!("Cannot locate current exe: {e}"))?;
    let staged_exe = current_exe.with_extension("exe.new");
    let backup_exe = current_exe.with_extension("exe.old");
    let log_file = current_exe.with_file_name("updater.log");

    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(120))
        .user_agent(format!("Fetcher/{APP_VERSION}"))
        .redirect(reqwest::redirect::Policy::custom(|attempt| {
            let ok = attempt.url().host_str().is_some_and(|h| {
                h.eq_ignore_ascii_case("github.com")
                    || h.eq_ignore_ascii_case("objects.githubusercontent.com")
                    || h.eq_ignore_ascii_case("release-assets.githubusercontent.com")
            });
            if ok && attempt.previous().len() < 5 {
                attempt.follow()
            } else {
                attempt.stop()
            }
        }))
        .build()
        .map_err(|e| format!("HTTP client error: {e}"))?;

    let sums_url = sha256sums_url_for(exe_url)?;
    let sums_resp = client
        .get(&sums_url)
        .send()
        .await
        .map_err(|e| format!("SHA256SUMS.txt fetch failed: {}", crate::tools::err_chain(&e)))?;
    if !sums_resp.status().is_success() {
        return Err(format!(
            "SHA256SUMS.txt missing or unreadable (HTTP {}); aborting update.",
            sums_resp.status()
        ));
    }
    let sums_text = sums_resp
        .text()
        .await
        .map_err(|e| format!("Failed reading SHA256SUMS.txt: {e}"))?;
    let expected_hash = parse_expected_sha256(&sums_text, "fetcher-rust.exe")
        .ok_or_else(|| "SHA256SUMS.txt does not contain a hash for fetcher-rust.exe.".to_string())?;

    let resp = client
        .get(exe_url)
        .send()
        .await
        .map_err(|e| format!("Update download failed: {}", crate::tools::err_chain(&e)))?;
    if !resp.status().is_success() {
        return Err(format!("Update download returned HTTP {}", resp.status()));
    }
    let bytes = resp
        .bytes()
        .await
        .map_err(|e| format!("Failed reading update binary: {e}"))?;
    if !bytes.starts_with(b"MZ") {
        return Err("Downloaded update is not a valid Windows executable (missing MZ header).".to_string());
    }
    let actual_hash = format!("{:x}", Sha256::digest(&bytes));
    if actual_hash != expected_hash {
        return Err(format!(
            "Update SHA-256 mismatch (expected {expected_hash}, got {actual_hash})."
        ));
    }
    fs::write(&staged_exe, &bytes).map_err(|e| format!("Could not write staged update: {e}"))?;

    #[cfg(windows)]
    {
        let staged = staged_exe.to_string_lossy();
        let current = current_exe.to_string_lossy();
        let backup = backup_exe.to_string_lossy();
        let log = log_file.to_string_lossy();
        let cmd_str = format!(
            "for /L %i in (1,1,15) do (ping -n 2 127.0.0.1 >nul & move /y \"{current}\" \"{backup}\" >nul 2>&1 && (move /y \"{staged}\" \"{current}\" >nul 2>&1 && (start \"\" \"{current}\" & exit /b 0) || move /y \"{backup}\" \"{current}\" >nul 2>&1)) & echo Update swap failed after 15 attempts>> \"{log}\""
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

    #[test]
    fn test_security_validators() {
        assert!(is_valid_repo_slug("omar-elsaghir/fetcher-rust"));
        assert!(!is_valid_repo_slug("omar-elsaghir/fetcher-rust/extra"));
        assert!(!is_valid_repo_slug("../evil"));
        assert!(is_allowed_update_url(
            "https://github.com/omar-elsaghir/fetcher-rust/releases/download/v1.0.2/fetcher-rust.exe"
        ));
        assert!(!is_allowed_update_url(
            "https://objects.githubusercontent.com/some/asset"
        ));
        assert!(!is_allowed_update_url("http://github.com/a/b"));
        assert!(!is_allowed_update_url("https://github.com/other/repo/releases/download/v1.0.0/fetcher-rust.exe"));
        assert!(!is_allowed_update_url("https://evil.example.com/fetcher-rust.exe"));
        assert_eq!(
            parse_expected_sha256(
                "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef  fetcher-rust.exe\n",
                "fetcher-rust.exe"
            ),
            Some("0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef".to_string())
        );
    }
}
