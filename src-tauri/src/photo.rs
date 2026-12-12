use crate::utils::{build_unique_output_file, format_bytes, is_valid_http_url};
use futures_util::StreamExt;
use regex::Regex;
use std::collections::HashSet;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

const CRAWLER_UA: &str =
    "facebookexternalhit/1.1 (+http://www.facebook.com/externalhit_uatext.php)";
const IMAGE_EXTS: &[&str] = &["jpg", "jpeg", "png", "webp", "gif", "bmp", "avif"];

#[derive(Debug, Clone)]
pub struct PhotoInfo {
    pub title: String,
    pub source_host: String,
    pub image_url: String,
    pub size_bytes: i64,
    pub image_urls: Vec<String>,
}

pub fn is_likely_direct_image_url(url: &str) -> bool {
    if !is_valid_http_url(url) {
        return false;
    }
    let path = strip_query_and_fragment(url).to_ascii_lowercase();
    if let Some((_, ext)) = path.rsplit_once('.') {
        IMAGE_EXTS.contains(&ext)
    } else {
        false
    }
}

pub fn is_no_video_error(msg: &str) -> bool {
    let lower = msg.to_ascii_lowercase();
    lower.contains("there is no video in this post")
        || lower.contains("no video formats found")
        || lower.contains("unsupported url")
        || lower.contains("no video could be found")
}

pub fn unescape_html(text: &str) -> String {
    text.replace("\\/", "/")
        .replace("\\u0026", "&")
        .replace("\\u003d", "=")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&#x27;", "'")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&amp;", "&")
}

pub fn extract_all_images(html: &str, page_url: &str) -> Vec<String> {
    let mut seen = HashSet::new();
    let mut urls = Vec::new();
    let lower_page = page_url.to_ascii_lowercase();

    let mut push_unique = |raw: String| {
        let clean = unescape_html(raw.trim());
        if is_valid_http_url(&clean) && seen.insert(clean.clone()) {
            urls.push(clean);
        }
    };

    if lower_page.contains("reddit.com") || lower_page.contains("redd.it") {
        let re = Regex::new(r"(?i)https://i\.redd\.it/[A-Za-z0-9_.-]+\.(?:jpg|jpeg|png|webp|gif)")
            .expect("valid regex");
        for m in re.find_iter(html) {
            push_unique(m.as_str().to_string());
        }
    }

    if lower_page.contains("instagram.com") {
        let re = Regex::new(r#"(?i)"display_url"\s*:\s*"(https:[^"\\]*(?:\\.[^"\\]*)*)""#)
            .expect("valid regex");
        for cap in re.captures_iter(html) {
            if let Some(m) = cap.get(1) {
                push_unique(m.as_str().to_string());
            }
        }
    }

    let meta_re = Regex::new(r"(?i)<meta\b[^>]*>").expect("valid regex");
    for m in meta_re.find_iter(html) {
        let tag = m.as_str();
        let key = extract_attr(tag, "property").or_else(|| extract_attr(tag, "name"));
        if let Some(k) = key {
            if matches!(
                k.to_ascii_lowercase().as_str(),
                "og:image:secure_url" | "og:image" | "twitter:image" | "twitter:image:src"
            ) {
                if let Some(content) = extract_attr(tag, "content") {
                    push_unique(content);
                }
            }
        }
    }

    urls
}

fn extract_attr(tag: &str, attr: &str) -> Option<String> {
    let pat = format!(
        r#"(?i)\b{}\s*=\s*(?:"([^"]*)"|'([^']*)')"#,
        regex::escape(attr)
    );
    let re = Regex::new(&pat).ok()?;
    let cap = re.captures(tag)?;
    cap.get(1)
        .or_else(|| cap.get(2))
        .map(|m| m.as_str().to_string())
}

pub async fn inspect_photo(url: &str) -> Result<PhotoInfo, String> {
    if !is_valid_http_url(url) {
        return Err("Invalid HTTP/HTTPS URL.".to_string());
    }
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(15))
        .user_agent(CRAWLER_UA)
        .build()
        .map_err(|e| format!("HTTP client error: {e}"))?;

    let resp = client
        .get(url)
        .header("Accept", "text/html,application/xhtml+xml,image/*,*/*;q=0.8")
        .send()
        .await
        .map_err(|e| format!("Request failed: {e}"))?;

    if !resp.status().is_success() {
        return Err(format!("HTTP {} while fetching photo.", resp.status()));
    }

    let final_url = resp.url().to_string();
    let host = resp.url().host_str().unwrap_or("web").to_string();
    let content_type = resp
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_ascii_lowercase();
    let content_len = resp
        .headers()
        .get(reqwest::header::CONTENT_LENGTH)
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.parse::<i64>().ok())
        .unwrap_or(-1);

    if content_type.starts_with("image/") {
        let title = derive_base_name(&final_url, &host);
        return Ok(PhotoInfo {
            title,
            source_host: host,
            image_url: final_url.clone(),
            size_bytes: content_len,
            image_urls: vec![final_url],
        });
    }

    let html = resp
        .text()
        .await
        .map_err(|e| format!("Failed reading HTML: {e}"))?;
    let image_urls = extract_all_images(&html, &final_url);
    let first = image_urls
        .first()
        .cloned()
        .ok_or_else(|| "No photo found on this page.".to_string())?;

    let title = extract_meta_title(&html).unwrap_or_else(|| derive_base_name(&first, &host));
    Ok(PhotoInfo {
        title,
        source_host: host,
        image_url: first,
        size_bytes: -1,
        image_urls,
    })
}

fn extract_meta_title(html: &str) -> Option<String> {
    let meta_re = Regex::new(r"(?i)<meta\b[^>]*>").ok()?;
    for m in meta_re.find_iter(html) {
        let tag = m.as_str();
        let key = extract_attr(tag, "property").or_else(|| extract_attr(tag, "name"));
        if let Some(k) = key {
            if matches!(k.to_ascii_lowercase().as_str(), "og:title" | "twitter:title") {
                if let Some(val) = extract_attr(tag, "content") {
                    let clean = unescape_html(val.trim());
                    if !clean.is_empty() {
                        return Some(clean);
                    }
                }
            }
        }
    }
    let title_re = Regex::new(r"(?is)<title[^>]*>([^<]+)</title>").ok()?;
    title_re
        .captures(html)
        .and_then(|c| c.get(1))
        .map(|m| unescape_html(m.as_str().trim()))
        .filter(|s| !s.is_empty())
}

pub async fn download_photo<L, P>(
    url: &str,
    output_dir: &Path,
    cancel: &Arc<AtomicBool>,
    mut on_log: L,
    mut on_progress: P,
) -> Result<Option<PathBuf>, String>
where
    L: FnMut(&str),
    P: FnMut(u8, &str, &str),
{
    on_log("Resolving photo URL...");
    on_progress(10, "Resolving photo...", "");
    let info = inspect_photo(url).await?;
    let total_items = info.image_urls.len().max(1);
    on_log(&format!("Found {total_items} photo(s)."));

    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(60))
        .user_agent("Mozilla/5.0")
        .build()
        .map_err(|e| format!("HTTP client error: {e}"))?;

    let mut last_saved: Option<PathBuf> = None;
    let mut last_error: Option<String> = None;

    for (idx, target) in info.image_urls.iter().enumerate() {
        if cancel.load(Ordering::Relaxed) {
            return Err("Cancelled by user".to_string());
        }
        on_log(&format!("Downloading photo {}/{}: {target}", idx + 1, total_items));
        let resp = match client.get(target).send().await {
            Ok(r) => r,
            Err(e) => {
                let msg = format!("Photo download failed: {e}");
                on_log(&format!("Skipping image {}/{}: {msg}", idx + 1, total_items));
                last_error = Some(msg);
                continue;
            }
        };
        if !resp.status().is_success() {
            let msg = format!("Photo download failed with HTTP {}", resp.status());
            on_log(&format!("Skipping image {}/{}: {msg}", idx + 1, total_items));
            last_error = Some(msg);
            continue;
        }

        let ct = resp
            .headers()
            .get(reqwest::header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .unwrap_or("")
            .to_ascii_lowercase();
        if !ct.is_empty()
            && !ct.starts_with("image/")
            && !ct.contains("application/octet-stream")
        {
            let msg = format!("Expected an image response, got content-type: {ct}");
            on_log(&format!("Skipping image {}/{}: {msg}", idx + 1, total_items));
            last_error = Some(msg);
            continue;
        }
        let ext = ext_from_ct_or_url(&ct, target);
        let stem = if total_items > 1 {
            format!("{}_{}", info.title, idx + 1)
        } else {
            info.title.clone()
        };
        let out_file = build_unique_output_file(output_dir, &stem, &ext);
        let total_bytes = resp.content_length().unwrap_or(0) as i64;
        let mut downloaded = 0_i64;

        let mut file = fs::File::create(&out_file).map_err(|e| format!("File error: {e}"))?;
        let mut stream = resp.bytes_stream();

        while let Some(chunk) = stream.next().await {
            if cancel.load(Ordering::Relaxed) {
                drop(file);
                let _ = fs::remove_file(&out_file);
                return Err("Cancelled by user".to_string());
            }
            let bytes = chunk.map_err(|e| {
                let _ = fs::remove_file(&out_file);
                format!("Stream error: {e}")
            })?;
            file.write_all(&bytes).map_err(|e| {
                let _ = fs::remove_file(&out_file);
                format!("Write error: {e}")
            })?;
            downloaded += bytes.len() as i64;
            let base_pct = (idx * 100) / total_items;
            let item_pct = if total_bytes > 0 {
                ((downloaded as usize * 100) / (total_bytes as usize)).min(99)
            } else {
                50
            };
            let pct = (base_pct + (item_pct / total_items)).clamp(15, 99) as u8;
            let detail = if total_items > 1 {
                format!("({}/{}) {}", idx + 1, total_items, format_bytes(downloaded))
            } else {
                format_bytes(downloaded)
            };
            on_progress(pct, "Downloading photo...", &detail);
        }

        on_log(&format!("Saved photo: {}", out_file.display()));
        last_saved = Some(out_file);
    }

    if last_saved.is_none() {
        return Err(last_error.unwrap_or_else(|| "No photos could be downloaded.".to_string()));
    }

    let name = last_saved
        .as_ref()
        .and_then(|p| p.file_name())
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_default();
    on_progress(100, "Completed", &name);
    Ok(last_saved)
}

fn ext_from_ct_or_url(ct: &str, url: &str) -> String {
    if ct.contains("image/png") {
        return "png".to_string();
    }
    if ct.contains("image/webp") {
        return "webp".to_string();
    }
    if ct.contains("image/gif") {
        return "gif".to_string();
    }
    if ct.contains("image/avif") {
        return "avif".to_string();
    }
    if ct.contains("image/bmp") {
        return "bmp".to_string();
    }
    if ct.contains("image/jpeg") || ct.contains("image/jpg") {
        return "jpg".to_string();
    }
    let path = strip_query_and_fragment(url).to_ascii_lowercase();
    if let Some((_, ext)) = path.rsplit_once('.') {
        if IMAGE_EXTS.contains(&ext) {
            return ext.to_string();
        }
    }
    "jpg".to_string()
}

fn derive_base_name(url: &str, fallback: &str) -> String {
    let path = strip_query_and_fragment(url);
    let last = path.rsplit('/').next().unwrap_or("");
    let stem = last.rsplit_once('.').map(|(s, _)| s).unwrap_or(last);
    if stem.trim().is_empty() {
        fallback.to_string()
    } else {
        stem.to_string()
    }
}

fn strip_query_and_fragment(url: &str) -> &str {
    url.split(&['?', '#'][..]).next().unwrap_or(url)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_photo_detection_and_carousels() {
        assert!(is_likely_direct_image_url("https://i.redd.it/abc.jpg"));
        assert!(is_likely_direct_image_url("https://cdn.example.com/pic.webp?w=1080"));
        assert!(!is_likely_direct_image_url("https://www.instagram.com/p/DgurpDXRfux/"));
        assert!(is_no_video_error("ERROR: [Instagram] DgurpDXRfux: There is no video in this post"));

        let reddit_html = r#"<script>"https://i.redd.it/1.jpg" "https://i.redd.it/2.png"</script>"#;
        let reddit = extract_all_images(reddit_html, "https://www.reddit.com/gallery/123");
        assert_eq!(reddit.len(), 2);

        let ig_html = r#"{"display_url":"https:\/\/scontent.cdninstagram.com\/a.jpg?oh=1\u0026oe=2","display_url":"https:\/\/scontent.cdninstagram.com\/b.jpg"}"#;
        let ig = extract_all_images(ig_html, "https://www.instagram.com/p/xyz/");
        assert_eq!(ig.len(), 2);
        assert_eq!(ig[0], "https://scontent.cdninstagram.com/a.jpg?oh=1&oe=2");
        assert_eq!(unescape_html("&amp;quot;hello&amp;"), "&quot;hello&");
    }
}
