use futures_util::StreamExt;
use serde::Serialize;
use std::fs;
use std::io::{Cursor, Read};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use tauri::{AppHandle, Emitter};
use zip::ZipArchive;

#[cfg(windows)]
use std::os::windows::process::CommandExt;

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolStatus {
    pub available: bool,
    pub path: String,
    pub version: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolBundleStatus {
    pub yt_dlp: ToolStatus,
    pub ffmpeg: ToolStatus,
    pub ffprobe: ToolStatus,
    pub aria2c: ToolStatus,
    pub js_runtimes: Vec<String>,
    pub tools_dir: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BootstrapProgress {
    pub stage: String,
    pub percent: u8,
}


const FFMPEG_MIRRORS: &[&str] = &[
    "https://www.gyan.dev/ffmpeg/builds/ffmpeg-release-essentials.zip",
    "https://github.com/BtbN/FFmpeg-Builds/releases/download/latest/ffmpeg-master-latest-win64-gpl.zip",
];

/// Full error chain, e.g. "error sending request: connection error: dns error: ..."
pub fn err_chain(e: &dyn std::error::Error) -> String {
    let mut out = e.to_string();
    let mut src = e.source();
    while let Some(s) = src {
        out.push_str(&format!(" -> {s}"));
        src = s.source();
    }
    out
}

fn build_client() -> Result<reqwest::Client, String> {
    reqwest::Client::builder()
        .user_agent("Fetcher/1.0")
        .connect_timeout(std::time::Duration::from_secs(20))
        .read_timeout(std::time::Duration::from_secs(45))
        .build()
        .map_err(|e| format!("HTTP client error: {}", err_chain(&e)))
}

async fn retry_async<T, F, Fut>(
    what: &str,
    app: &AppHandle,
    retry_pct: u8,
    mut op: F,
) -> Result<T, String>
where
    F: FnMut() -> Fut,
    Fut: std::future::Future<Output = Result<T, String>>,
{
    let mut last = String::new();
    for attempt in 1..=3u64 {
        match op().await {
            Ok(v) => return Ok(v),
            Err(e) => {
                last = e;
                if attempt < 3 {
                    emit_bootstrap(
                        app,
                        &format!("{what} failed, retrying ({attempt}/3)..."),
                        retry_pct,
                    );
                    tokio::time::sleep(std::time::Duration::from_secs(2 * attempt)).await;
                }
            }
        }
    }
    Err(last)
}

async fn download_ffmpeg_zip<F: Fn(u8) + Copy>(
    app: &AppHandle,
    client: &reqwest::Client,
    retry_pct: u8,
    on_pct: F,
) -> Result<Vec<u8>, String> {
    let mut errors = Vec::new();
    for url in FFMPEG_MIRRORS {
        match retry_async("FFmpeg download", app, retry_pct, || {
            download_bytes(client, url, on_pct)
        })
        .await
        {
            Ok(b) => return Ok(b),
            Err(e) => errors.push(format!("{url}: {e}")),
        }
    }
    Err(format!("All FFmpeg sources failed:\n{}", errors.join("\n")))
}

pub fn tools_storage_dir() -> PathBuf {
    if let Ok(local_app) = std::env::var("LOCALAPPDATA") {
        return PathBuf::from(local_app).join("fetcher-rust").join("tools");
    }
    if let Ok(exe) = std::env::current_exe() {
        if let Some(parent) = exe.parent() {
            return parent.join("tools");
        }
    }
    PathBuf::from("tools")
}

fn candidate_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    dirs.push(tools_storage_dir());
    if let Ok(exe) = std::env::current_exe() {
        if let Some(parent) = exe.parent() {
            dirs.push(parent.join("tools"));
            if let Some(gp) = parent.parent() {
                dirs.push(gp.join("tools"));
            }
        }
    }
    if cfg!(windows) {
        if let Ok(local_app) = std::env::var("LOCALAPPDATA") {
            dirs.push(PathBuf::from(local_app).join("Microsoft\\WinGet\\Links"));
        }
        if let Ok(profile) = std::env::var("USERPROFILE") {
            dirs.push(PathBuf::from(profile).join("scoop\\shims"));
        }
        if let Ok(prog_data) = std::env::var("ProgramData") {
            dirs.push(PathBuf::from(prog_data).join("chocolatey\\bin"));
        }
    }
    dirs
}

pub fn query_version_line(cmd: &str, flag: &str) -> Option<String> {
    let mut command = Command::new(cmd);
    command.arg(flag).stdout(Stdio::piped()).stderr(Stdio::piped());
    #[cfg(windows)]
    command.creation_flags(CREATE_NO_WINDOW);

    let out = command.output().ok()?;
    if !out.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&out.stdout);
    let first = text.lines().next().unwrap_or("").trim().to_string();
    Some(first)
}

fn find_tool(custom: Option<&str>, names: &[&str], version_flag: &str) -> ToolStatus {
    if let Some(c) = custom.map(str::trim).filter(|s| !s.is_empty()) {
        if let Some(ver) = query_version_line(c, version_flag) {
            return ToolStatus {
                available: true,
                path: c.to_string(),
                version: ver,
            };
        }
    }

    for dir in candidate_dirs() {
        for base in names {
            let candidate = if cfg!(windows) {
                dir.join(format!("{base}.exe"))
            } else {
                dir.join(base)
            };
            if candidate.is_file() {
                let path_str = candidate.to_string_lossy().to_string();
                if let Some(ver) = query_version_line(&path_str, version_flag) {
                    return ToolStatus {
                        available: true,
                        path: path_str,
                        version: ver,
                    };
                }
            }
        }
    }

    for base in names {
        if let Some(ver) = query_version_line(base, version_flag) {
            return ToolStatus {
                available: true,
                path: (*base).to_string(),
                version: ver,
            };
        }
    }

    ToolStatus {
        available: false,
        path: String::new(),
        version: String::new(),
    }
}

pub fn detect_js_runtimes() -> Vec<String> {
    let mut found = Vec::new();
    for rt in ["deno", "node", "bun"] {
        if query_version_line(rt, "--version").is_some() {
            found.push(rt.to_string());
        }
    }
    found
}

pub fn detect_tools(custom_ytdlp: Option<&str>, custom_ffmpeg: Option<&str>) -> ToolBundleStatus {
    let yt_dlp = find_tool(custom_ytdlp, &["yt-dlp"], "--version");
    let ffmpeg = find_tool(custom_ffmpeg, &["ffmpeg"], "-version");
    let ffprobe = find_tool(None, &["ffprobe"], "-version");
    let aria2c = find_tool(None, &["aria2c"], "--version");

    ToolBundleStatus {
        yt_dlp,
        ffmpeg,
        ffprobe,
        aria2c,
        js_runtimes: detect_js_runtimes(),
        tools_dir: tools_storage_dir().to_string_lossy().to_string(),
    }
}

pub async fn bootstrap_missing_tools(
    app: &AppHandle,
    custom_ytdlp: Option<&str>,
    custom_ffmpeg: Option<&str>,
) -> Result<ToolBundleStatus, String> {
    let mut status = detect_tools(custom_ytdlp, custom_ffmpeg);
    if status.yt_dlp.available && status.ffmpeg.available {
        return Ok(status);
    }

    let dir = tools_storage_dir();
    fs::create_dir_all(&dir).map_err(|e| format!("Could not create tools dir: {e}"))?;

    let client = build_client()?;

    let mut errors = Vec::new();

    if !status.yt_dlp.available {
        emit_bootstrap(app, "Downloading yt-dlp.exe...", 10);
        let file_name = if cfg!(windows) { "yt-dlp.exe" } else { "yt-dlp" };
        let url = format!("https://github.com/yt-dlp/yt-dlp/releases/latest/download/{file_name}");
        let dest = dir.join(file_name);
        if let Err(e) = retry_async("yt-dlp download", app, 10, || {
            download_file(&client, &url, &dest, |pct| {
                emit_bootstrap(app, "Downloading yt-dlp.exe...", 10 + (pct / 3));
            })
        })
        .await
        {
            errors.push(format!("yt-dlp: {e}"));
        }
    }

    if !status.ffmpeg.available && cfg!(windows) {
        emit_bootstrap(app, "Downloading FFmpeg essentials (~90 MB)...", 45);
        match download_ffmpeg_zip(app, &client, 45, |pct| {
            emit_bootstrap(app, "Downloading FFmpeg essentials...", 45 + (pct / 2));
        })
        .await
        {
            Ok(zip_bytes) => {
                emit_bootstrap(app, "Extracting ffmpeg.exe & ffprobe.exe...", 96);
                if let Err(e) = extract_ffmpeg_from_zip(&zip_bytes, &dir) {
                    errors.push(format!("FFmpeg extract: {e}"));
                }
            }
            Err(e) => errors.push(format!("FFmpeg: {e}")),
        }
    }

    if !errors.is_empty() {
        return Err(errors.join("\n"));
    }

    emit_bootstrap(app, "Tools ready", 100);
    status = detect_tools(custom_ytdlp, custom_ffmpeg);
    Ok(status)
}

pub async fn update_tools(
    app: &AppHandle,
    custom_ytdlp: Option<&str>,
    custom_ffmpeg: Option<&str>,
    update_ffmpeg: bool,
) -> Result<ToolBundleStatus, String> {
    let status = detect_tools(custom_ytdlp, custom_ffmpeg);
    let dir = tools_storage_dir();
    fs::create_dir_all(&dir).map_err(|e| format!("Could not create tools dir: {e}"))?;

    let client = build_client()?;

    let mut ytdlp_updated = false;
    if status.yt_dlp.available {
        emit_bootstrap(app, "Updating yt-dlp...", 15);
        let mut cmd = tokio::process::Command::new(&status.yt_dlp.path);
        cmd.arg("-U").stdout(Stdio::piped()).stderr(Stdio::piped());
        #[cfg(windows)]
        cmd.creation_flags(CREATE_NO_WINDOW);
        if let Ok(out) = cmd.output().await {
            if out.status.success() {
                ytdlp_updated = true;
            }
        }
    }

    if !ytdlp_updated {
        emit_bootstrap(app, "Downloading latest yt-dlp.exe...", 20);
        let file_name = if cfg!(windows) { "yt-dlp.exe" } else { "yt-dlp" };
        let url = format!("https://github.com/yt-dlp/yt-dlp/releases/latest/download/{file_name}");
        let dest = dir.join(file_name);
        retry_async("yt-dlp download", app, 20, || {
            download_file(&client, &url, &dest, |pct| {
                emit_bootstrap(app, "Downloading latest yt-dlp.exe...", 20 + (pct / 3));
            })
        })
        .await?;
    }

    if (update_ffmpeg || !status.ffmpeg.available) && cfg!(windows) {
        emit_bootstrap(app, "Downloading latest FFmpeg essentials...", 55);
        let zip_bytes = download_ffmpeg_zip(app, &client, 55, |pct| {
            emit_bootstrap(app, "Downloading latest FFmpeg...", 55 + (pct * 2 / 5));
        })
        .await?;
        emit_bootstrap(app, "Extracting ffmpeg.exe & ffprobe.exe...", 96);
        extract_ffmpeg_from_zip(&zip_bytes, &dir)?;
    }

    emit_bootstrap(app, "Tools up to date", 100);
    Ok(detect_tools(custom_ytdlp, custom_ffmpeg))
}

fn emit_bootstrap(app: &AppHandle, stage: &str, percent: u8) {
    let _ = app.emit(
        "tool-bootstrap",
        BootstrapProgress {
            stage: stage.to_string(),
            percent,
        },
    );
}

async fn download_file<F: Fn(u8)>(
    client: &reqwest::Client,
    url: &str,
    dest: &Path,
    on_pct: F,
) -> Result<(), String> {
    let resp = client
        .get(url)
        .send()
        .await
        .map_err(|e| format!("Download failed: {}", err_chain(&e)))?;
    if !resp.status().is_success() {
        return Err(format!("HTTP {} downloading {url}", resp.status()));
    }
    let total = resp.content_length().unwrap_or(0);
    let tmp = dest.with_extension("tmp");
    let mut out = fs::File::create(&tmp).map_err(|e| format!("File create error: {e}"))?;
    let mut stream = resp.bytes_stream();
    let mut downloaded = 0_u64;

    while let Some(chunk) = stream.next().await {
        let bytes = chunk.map_err(|e| format!("Stream read error: {}", err_chain(&e)))?;
        std::io::Write::write_all(&mut out, &bytes).map_err(|e| format!("Write error: {e}"))?;
        downloaded += bytes.len() as u64;
        if total > 0 {
            let pct = ((downloaded * 100) / total).min(100) as u8;
            on_pct(pct);
        }
    }
    drop(out);
    fs::rename(&tmp, dest).map_err(|e| format!("Could not finalize tool binary: {e}"))?;
    Ok(())
}

async fn download_bytes<F: Fn(u8)>(
    client: &reqwest::Client,
    url: &str,
    on_pct: F,
) -> Result<Vec<u8>, String> {
    let resp = client
        .get(url)
        .send()
        .await
        .map_err(|e| format!("Download failed: {}", err_chain(&e)))?;
    if !resp.status().is_success() {
        return Err(format!("HTTP {} downloading {url}", resp.status()));
    }
    let total = resp.content_length().unwrap_or(0);
    let mut buf = Vec::new();
    let mut stream = resp.bytes_stream();
    while let Some(chunk) = stream.next().await {
        let bytes = chunk.map_err(|e| format!("Stream error: {}", err_chain(&e)))?;
        buf.extend_from_slice(&bytes);
        if total > 0 {
            let pct = ((buf.len() as u64 * 100) / total).min(100) as u8;
            on_pct(pct);
        }
    }
    Ok(buf)
}

fn extract_ffmpeg_from_zip(zip_bytes: &[u8], dest_dir: &Path) -> Result<(), String> {
    let reader = Cursor::new(zip_bytes);
    let mut archive = ZipArchive::new(reader).map_err(|e| format!("Invalid FFmpeg ZIP: {e}"))?;
    let mut found_ffmpeg = false;
    for i in 0..archive.len() {
        let mut entry = archive.by_index(i).map_err(|e| format!("ZIP entry error: {e}"))?;
        let name = entry.name().to_string();
        if name.ends_with("/ffmpeg.exe") || name.ends_with("/ffprobe.exe") {
            let file_name = Path::new(&name)
                .file_name()
                .ok_or_else(|| "Invalid ZIP filename".to_string())?;
            if file_name == "ffmpeg.exe" {
                found_ffmpeg = true;
            }
            let out_path = dest_dir.join(file_name);
            let mut data = Vec::new();
            entry
                .read_to_end(&mut data)
                .map_err(|e| format!("ZIP extract error: {e}"))?;
            fs::write(&out_path, &data).map_err(|e| format!("Write error: {e}"))?;
        }
    }
    if !found_ffmpeg {
        return Err("FFmpeg ZIP archive did not contain ffmpeg.exe".to_string());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_extract_ffmpeg_missing_exe_errors() {
        let mut buf = Vec::new();
        {
            let mut zw = zip::ZipWriter::new(Cursor::new(&mut buf));
            let opts = zip::write::SimpleFileOptions::default();
            zw.start_file("readme.txt", opts).unwrap();
            std::io::Write::write_all(&mut zw, b"hello").unwrap();
            zw.finish().unwrap();
        }
        let dir = std::env::temp_dir().join("fetcher_test_empty_zip");
        let _ = fs::create_dir_all(&dir);
        let res = extract_ffmpeg_from_zip(&buf, &dir);
        let _ = fs::remove_dir_all(&dir);
        assert!(res.is_err());
    }
}
