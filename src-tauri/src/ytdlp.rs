use crate::photo::{download_photo, inspect_photo, is_likely_direct_image_url, is_no_video_error};
use crate::utils::{format_seconds_for_ffmpeg, is_valid_http_url, parse_time_to_seconds};
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::Arc;
use tauri::{AppHandle, Emitter};
use tokio::io::AsyncReadExt;
use tokio::process::Command;

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FormatOption {
    BestMp4,
    #[serde(rename = "mp4_2160p")]
    Mp42160p,
    #[serde(rename = "mp4_1440p")]
    Mp41440p,
    #[serde(rename = "mp4_1080p")]
    Mp41080p,
    #[serde(rename = "mp4_720p")]
    Mp4720p,
    #[serde(rename = "mp4_480p")]
    Mp4480p,
    #[serde(rename = "mp4_360p")]
    Mp4360p,
    #[serde(rename = "mp4_240p")]
    Mp4240p,
    #[serde(rename = "mp4_144p")]
    Mp4144p,
    BestMkv,
    SingleStreamMp4,
    AudioMp3,
    AudioM4a,
    AudioFlac,
    AudioWav,
}

impl FormatOption {
    pub fn key_str(&self) -> &'static str {
        match self {
            Self::BestMp4 => "best_mp4",
            Self::Mp42160p => "mp4_2160p",
            Self::Mp41440p => "mp4_1440p",
            Self::Mp41080p => "mp4_1080p",
            Self::Mp4720p => "mp4_720p",
            Self::Mp4480p => "mp4_480p",
            Self::Mp4360p => "mp4_360p",
            Self::Mp4240p => "mp4_240p",
            Self::Mp4144p => "mp4_144p",
            Self::BestMkv => "best_mkv",
            Self::SingleStreamMp4 => "single_stream_mp4",
            Self::AudioMp3 => "audio_mp3",
            Self::AudioM4a => "audio_m4a",
            Self::AudioFlac => "audio_flac",
            Self::AudioWav => "audio_wav",
        }
    }

    pub fn is_audio_only(&self) -> bool {
        matches!(
            self,
            Self::AudioMp3 | Self::AudioM4a | Self::AudioFlac | Self::AudioWav
        )
    }

    #[allow(dead_code)]
    pub fn needs_ffmpeg(&self) -> bool {
        *self != Self::SingleStreamMp4
    }

    pub fn supports_subtitles(&self) -> bool {
        !self.is_audio_only() && *self != Self::SingleStreamMp4
    }

    pub fn container(&self) -> Option<&'static str> {
        match self {
            Self::BestMp4
            | Self::Mp42160p
            | Self::Mp41440p
            | Self::Mp41080p
            | Self::Mp4720p
            | Self::Mp4480p
            | Self::Mp4360p
            | Self::Mp4240p
            | Self::Mp4144p => Some("mp4"),
            Self::BestMkv => Some("mkv"),
            Self::SingleStreamMp4 => None,
            Self::AudioMp3 => Some("mp3"),
            Self::AudioM4a => Some("m4a"),
            Self::AudioFlac => Some("flac"),
            Self::AudioWav => Some("wav"),
        }
    }

    pub fn max_height(&self) -> i64 {
        match self {
            Self::Mp42160p => 2160,
            Self::Mp41440p => 1440,
            Self::Mp41080p => 1080,
            Self::Mp4720p => 720,
            Self::Mp4480p => 480,
            Self::Mp4360p => 360,
            Self::Mp4240p => 240,
            Self::Mp4144p => 144,
            _ => 0,
        }
    }

    pub fn sort_arg(&self) -> Option<String> {
        if self.is_audio_only() || *self == Self::SingleStreamMp4 {
            return None;
        }
        if *self == Self::BestMkv {
            return Some("res".to_string());
        }
        if self.max_height() > 0 {
            Some(format!("res:{},vcodec:h264,acodec:aac", self.max_height()))
        } else {
            Some("res,vcodec:h264,acodec:aac".to_string())
        }
    }

    pub fn format_selector(&self, prefer_m3u8: bool) -> Option<String> {
        if *self == Self::SingleStreamMp4 {
            return Some("b[ext=mp4]/b".to_string());
        }
        if self.is_audio_only() {
            return if prefer_m3u8 {
                Some("(ba[protocol^=m3u8])/ba/b".to_string())
            } else {
                Some("ba/b".to_string())
            };
        }
        let standard = "bv*+ba/b".to_string();
        if !prefer_m3u8 {
            Some(standard)
        } else {
            Some(format!("(bv*[protocol^=m3u8]+ba[protocol^=m3u8])/{standard}"))
        }
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct VideoInfo {
    pub title: String,
    pub channel: String,
    pub duration_seconds: f64,
    pub resolution: String,
    pub approx_size_bytes: i64,
    pub thumbnail_url: String,
    pub estimated_sizes: HashMap<String, i64>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DownloadOptions {
    pub url: String,
    pub output_dir: String,
    pub format: FormatOption,
    pub download_playlist: bool,
    pub embed_metadata: bool,
    pub embed_subtitles: bool,
    pub clip_start: String,
    pub clip_end: String,
    pub ffmpeg_path: String,
    pub js_runtimes: Vec<String>,
    pub speed_boost: bool,
    pub force_ipv4: bool,
    pub aria2c_path: String,
    pub cookies_browser: String,
    pub audio_bitrate: String,
    pub subtitle_lang: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DownloadProgressEvent {
    pub percent: u8,
    pub stage: String,
    pub detail: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DownloadResult {
    pub exit_code: i32,
    pub output_file: Option<String>,
    pub error_summary: Option<String>,
}

fn has_browser_cookies(browser: &str) -> bool {
    let b = browser.trim();
    !b.is_empty() && !b.eq_ignore_ascii_case("none")
}

pub fn is_cookie_database_locked_error(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    lower.contains("could not copy") && lower.contains("cookie")
}

fn append_runtime_flags(
    cmd: &mut Vec<String>,
    yt_dlp_exe: &str,
    js_runtimes: &[String],
    speed_boost: bool,
    use_throttled_rate: bool,
    force_ipv4: bool,
    aria2c_path: &str,
    cookies_browser: &str,
) {
    let is_yt_dlp = Path::new(yt_dlp_exe)
        .file_name()
        .map(|n| !n.to_string_lossy().to_ascii_lowercase().contains("youtube-dl"))
        .unwrap_or(true);
    if !is_yt_dlp {
        return;
    }
    cmd.push("--ignore-config".to_string());
    for rt in js_runtimes {
        cmd.push("--js-runtimes".to_string());
        cmd.push(rt.clone());
    }
    if has_browser_cookies(cookies_browser) {
        cmd.push("--cookies-from-browser".to_string());
        cmd.push(cookies_browser.trim().to_string());
    }
    if speed_boost {
        cmd.push("--concurrent-fragments".to_string());
        cmd.push("8".to_string());
        if use_throttled_rate {
            cmd.push("--throttled-rate".to_string());
            cmd.push("100K".to_string());
        }
        if !aria2c_path.trim().is_empty() {
            cmd.push("--downloader".to_string());
            cmd.push(format!("http,https:{}", aria2c_path.trim()));
            cmd.push("--downloader-args".to_string());
            cmd.push("aria2c:-x 16 -s 16 -k 1M --summary-interval=1".to_string());
        }
    }
    if force_ipv4 {
        cmd.push("-4".to_string());
    }
}

fn ffmpeg_dir(ffmpeg_path: &str) -> Option<String> {
    let p = Path::new(ffmpeg_path.trim());
    if ffmpeg_path.trim().is_empty() {
        return None;
    }
    if p.is_file() {
        return p.parent().map(|d| d.to_string_lossy().to_string());
    }
    if p.is_dir() {
        return Some(p.to_string_lossy().to_string());
    }
    None
}

async fn run_capture_lines(
    exe: &str,
    args: &[String],
    error_prefix: &str,
) -> Result<Vec<String>, String> {
    let mut cmd = Command::new(exe);
    cmd.args(args)
        .env("PYTHONIOENCODING", "utf-8")
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(windows)]
    cmd.creation_flags(CREATE_NO_WINDOW);

    let out = cmd
        .output()
        .await
        .map_err(|e| format!("{error_prefix}: failed to start yt-dlp ({e})"))?;
    let mut lines: Vec<String> = String::from_utf8_lossy(&out.stdout)
        .lines()
        .map(|l| l.trim().to_string())
        .collect();
    let stderr_lines: Vec<String> = String::from_utf8_lossy(&out.stderr)
        .lines()
        .map(|l| l.trim().to_string())
        .filter(|l| !l.is_empty())
        .collect();
    if !out.status.success() {
        let mut combined = lines;
        combined.extend(stderr_lines);
        let code = out.status.code().unwrap_or(-1);
        let classified = classify_error(&combined, code);
        let last = combined.last().map(String::as_str).unwrap_or("");
        if last.is_empty() || classified.contains(last) {
            return Err(format!("{error_prefix}: {classified}"));
        }
        return Err(format!("{error_prefix}: {classified} ({last})"));
    }
    lines.retain(|l| !l.is_empty());
    Ok(lines)
}

pub async fn fetch_info(
    yt_dlp_exe: &str,
    ffmpeg_path: &str,
    js_runtimes: &[String],
    cookies_browser: &str,
    url: &str,
) -> Result<VideoInfo, String> {
    if !is_valid_http_url(url) {
        return Err("Please enter a valid http:// or https:// URL.".to_string());
    }
    if is_likely_direct_image_url(url) {
        let photo = inspect_photo(url).await?;
        return Ok(VideoInfo {
            title: photo.title,
            channel: photo.source_host,
            duration_seconds: -1.0,
            resolution: "Photo".to_string(),
            approx_size_bytes: photo.size_bytes,
            thumbnail_url: photo.image_url,
            estimated_sizes: HashMap::new(),
        });
    }

    let mut args = vec!["--no-playlist".to_string(), "--no-warnings".to_string()];
    append_runtime_flags(
        &mut args,
        yt_dlp_exe,
        js_runtimes,
        false,
        false,
        false,
        "",
        cookies_browser,
    );
    if let Some(dir) = ffmpeg_dir(ffmpeg_path) {
        args.push("--ffmpeg-location".to_string());
        args.push(dir);
    }
    for field in [
        "%(title)s",
        "%(channel|uploader)s",
        "%(duration)s",
        "%(resolution)s",
        "%(filesize_approx)s",
        "%(thumbnail)s",
        "%(formats.:.{ext,height,vcodec,acodec,filesize,filesize_approx,tbr})j",
    ] {
        args.push("--print".to_string());
        args.push(field.to_string());
    }
    args.push(url.to_string());

    let res = run_capture_lines(yt_dlp_exe, &args, "Could not inspect media").await;
    let lines = match res {
        Ok(l) => l,
        Err(err) => {
            if has_browser_cookies(cookies_browser) && is_cookie_database_locked_error(&err) {
                return Box::pin(fetch_info(
                    yt_dlp_exe,
                    ffmpeg_path,
                    js_runtimes,
                    "none",
                    url,
                ))
                .await;
            }
            if is_no_video_error(&err) {
                if let Ok(photo) = inspect_photo(url).await {
                    return Ok(VideoInfo {
                        title: photo.title,
                        channel: photo.source_host,
                        duration_seconds: -1.0,
                        resolution: "Photo".to_string(),
                        approx_size_bytes: photo.size_bytes,
                        thumbnail_url: photo.image_url,
                        estimated_sizes: HashMap::new(),
                    });
                }
            }
            return Err(err);
        }
    };

    if lines.len() < 7 {
        return Err(format!("Could not inspect media: {}", lines.join("\n")));
    }
    let off = lines.len() - 7;
    let clean = |s: &str, fb: &str| -> String {
        if s.is_empty() || s == "NA" || s == "None" {
            fb.to_string()
        } else {
            s.to_string()
        }
    };
    let title = clean(&lines[off], "Untitled Media");
    let channel = clean(&lines[off + 1], "Unknown Creator");
    let duration = lines[off + 2].parse::<f64>().unwrap_or(-1.0);
    let resolution = clean(&lines[off + 3], "Auto");
    let approx_size = lines[off + 4]
        .parse::<f64>()
        .map(|v| v as i64)
        .unwrap_or(-1);
    let thumbnail_url = clean(&lines[off + 5], "");
    let formats: Vec<serde_json::Value> =
        serde_json::from_str(&lines[off + 6]).unwrap_or_default();
    let estimated_sizes = estimate_sizes_by_format(&formats, duration, approx_size);

    Ok(VideoInfo {
        title,
        channel,
        duration_seconds: duration,
        resolution,
        approx_size_bytes: approx_size,
        thumbnail_url,
        estimated_sizes,
    })
}

pub async fn fetch_direct_urls(
    yt_dlp_exe: &str,
    ffmpeg_path: &str,
    js_runtimes: &[String],
    cookies_browser: &str,
    selector: Option<String>,
    url: &str,
) -> Result<Vec<String>, String> {
    if !is_valid_http_url(url) {
        return Err("Please enter a valid http:// or https:// URL.".to_string());
    }
    if is_likely_direct_image_url(url) {
        let photo = inspect_photo(url).await?;
        return Ok(photo.image_urls);
    }

    let mut args = vec!["--no-playlist".to_string(), "--no-warnings".to_string()];
    append_runtime_flags(
        &mut args,
        yt_dlp_exe,
        js_runtimes,
        false,
        false,
        false,
        "",
        cookies_browser,
    );
    if let Some(dir) = ffmpeg_dir(ffmpeg_path) {
        args.push("--ffmpeg-location".to_string());
        args.push(dir);
    }
    if let Some(sel) = selector.as_ref().filter(|s| !s.trim().is_empty()) {
        args.push("-f".to_string());
        args.push(sel.clone());
    }
    args.push("-g".to_string());
    args.push(url.to_string());

    match run_capture_lines(yt_dlp_exe, &args, "Could not extract links").await {
        Ok(lines) => {
            let urls: Vec<String> = lines
                .into_iter()
                .filter(|l| l.starts_with("http://") || l.starts_with("https://"))
                .collect();
            if urls.is_empty() {
                Err("No direct stream URLs returned.".to_string())
            } else {
                Ok(urls)
            }
        }
        Err(err) => {
            if has_browser_cookies(cookies_browser) && is_cookie_database_locked_error(&err) {
                return Box::pin(fetch_direct_urls(
                    yt_dlp_exe,
                    ffmpeg_path,
                    js_runtimes,
                    "none",
                    selector,
                    url,
                ))
                .await;
            }
            if is_no_video_error(&err) {
                if let Ok(photo) = inspect_photo(url).await {
                    return Ok(photo.image_urls);
                }
            }
            Err(err)
        }
    }
}

pub fn build_download_args(
    yt_dlp_exe: &str,
    options: &DownloadOptions,
    temp_dir: Option<&Path>,
) -> Result<Vec<String>, String> {
    let start_sec = parse_time_to_seconds(&options.clip_start)?;
    let end_sec = parse_time_to_seconds(&options.clip_end)?;
    let has_clip = start_sec.is_some() || end_sec.is_some();
    if let (Some(s), Some(e)) = (start_sec, end_sec) {
        if e <= s {
            return Err("Clip end time must be greater than start time.".to_string());
        }
    }

    let use_aria2c = options.speed_boost
        && !has_clip
        && !options.aria2c_path.trim().is_empty();
    // Prefer standard HTTPS/DASH streams over HLS/m3u8, since YouTube HLS manifests
    // frequently return HTTP 404 on fragments when forced via protocol^=m3u8.
    let prefer_m3u8 = false;
    let use_throttled_rate = options.speed_boost && !use_aria2c;

    let mut args = vec!["--newline".to_string(), "--progress".to_string()];
    append_runtime_flags(
        &mut args,
        yt_dlp_exe,
        &options.js_runtimes,
        options.speed_boost,
        use_throttled_rate,
        options.force_ipv4,
        if use_aria2c { &options.aria2c_path } else { "" },
        &options.cookies_browser,
    );

    if let Some(dir) = ffmpeg_dir(&options.ffmpeg_path) {
        args.push("--ffmpeg-location".to_string());
        args.push(dir);
    }
    if !options.download_playlist {
        args.push("--no-playlist".to_string());
    }

    let sel = options.format.format_selector(prefer_m3u8);
    if options.format.is_audio_only() {
        if let Some(s) = sel {
            args.push("-f".to_string());
            args.push(s);
        }
        if let Some(sort) = options.format.sort_arg() {
            args.push("-S".to_string());
            args.push(sort);
        }
        args.push("-x".to_string());
        args.push("--audio-format".to_string());
        args.push(options.format.container().unwrap_or("mp3").to_string());
        if options.format == FormatOption::AudioMp3 {
            args.push("--audio-quality".to_string());
            let br = options.audio_bitrate.trim();
            args.push(if br.is_empty() { "320K" } else { br }.to_string());
        }
    } else {
        if let Some(s) = sel {
            args.push("-f".to_string());
            args.push(s);
        }
        if let Some(sort) = options.format.sort_arg() {
            args.push("-S".to_string());
            args.push(sort);
        }
        if let Some(container) = options.format.container() {
            args.push("--merge-output-format".to_string());
            args.push(container.to_string());
        }
    }

    if has_clip {
        let s_expr = start_sec
            .map(format_seconds_for_ffmpeg)
            .unwrap_or_else(|| "0".to_string());
        let e_expr = end_sec
            .map(format_seconds_for_ffmpeg)
            .unwrap_or_else(|| "inf".to_string());
        args.push("--download-sections".to_string());
        args.push(format!("*{s_expr}-{e_expr}"));
        args.push("--force-keyframes-at-cuts".to_string());
    }

    if options.embed_metadata && options.format != FormatOption::SingleStreamMp4 {
        args.push("--embed-metadata".to_string());
        if options.format != FormatOption::AudioWav {
            args.push("--embed-thumbnail".to_string());
        }
    }

    if options.embed_subtitles && options.format.supports_subtitles() {
        args.push("--write-subs".to_string());
        args.push("--write-auto-subs".to_string());
        args.push("--sub-langs".to_string());
        let lang = options.subtitle_lang.trim();
        let expr = if lang.eq_ignore_ascii_case("all") {
            "all".to_string()
        } else if lang.is_empty() {
            "en.*,en".to_string()
        } else {
            format!("{lang}.*,{lang}")
        };
        args.push(expr);
        args.push("--embed-subs".to_string());
    }

    args.push("--trim-filenames".to_string());
    args.push("180".to_string());

    if let Some(tmp) = temp_dir {
        args.push("-P".to_string());
        args.push(format!("home:{}", options.output_dir));
        args.push("-P".to_string());
        args.push(format!("temp:{}", tmp.to_string_lossy()));
        args.push("-o".to_string());
        args.push("%(title)s.%(ext)s".to_string());
    } else {
        args.push("-o".to_string());
        args.push(
            Path::new(&options.output_dir)
                .join("%(title)s.%(ext)s")
                .to_string_lossy()
                .to_string(),
        );
    }
    args.push(options.url.clone());
    Ok(args)
}

pub async fn download_media(
    app: &AppHandle,
    yt_dlp_exe: &str,
    options: DownloadOptions,
    cancel_flag: &Arc<AtomicBool>,
    active_pid: &Arc<AtomicU32>,
) -> Result<DownloadResult, String> {
    if !is_valid_http_url(&options.url) {
        return Err("Invalid HTTP/HTTPS URL.".to_string());
    }
    let out_dir = PathBuf::from(&options.output_dir);
    if !out_dir.is_dir() {
        fs::create_dir_all(&out_dir).map_err(|e| format!("Could not create output folder: {e}"))?;
    }

    let emit_log = |line: &str| {
        let _ = app.emit("download-log", line.to_string());
    };
    let emit_prog = |pct: u8, stage: &str, detail: &str| {
        let _ = app.emit(
            "download-progress",
            DownloadProgressEvent {
                percent: pct,
                stage: stage.to_string(),
                detail: detail.to_string(),
            },
        );
    };

    if is_likely_direct_image_url(&options.url) {
        let saved = download_photo(&options.url, &out_dir, cancel_flag, emit_log, emit_prog).await?;
        return Ok(DownloadResult {
            exit_code: 0,
            output_file: saved.map(|p| p.to_string_lossy().to_string()),
            error_summary: None,
        });
    }

    fn resume_temp_dir(options: &DownloadOptions) -> PathBuf {
        use std::hash::{Hash, Hasher};
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        options.url.hash(&mut hasher);
        options.format.key_str().hash(&mut hasher);
        options.clip_start.hash(&mut hasher);
        options.clip_end.hash(&mut hasher);
        options.embed_subtitles.hash(&mut hasher);
        options.audio_bitrate.hash(&mut hasher);
        options.cookies_browser.hash(&mut hasher);
        std::env::temp_dir()
            .join("fetcher_work")
            .join(format!("{:016x}", hasher.finish()))
    }

    let temp_work_dir = resume_temp_dir(&options);
    let args = build_download_args(yt_dlp_exe, &options, Some(&temp_work_dir))?;
    let _ = fs::create_dir_all(&temp_work_dir);
    emit_log(&format!("Running: {yt_dlp_exe} {}", args.join(" ")));

    let mut cmd = Command::new(yt_dlp_exe);
    cmd.args(&args)
        .current_dir(&out_dir)
        .env("PYTHONIOENCODING", "utf-8")
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(windows)]
    cmd.creation_flags(CREATE_NO_WINDOW);

    let mut child = cmd
        .spawn()
        .map_err(|e| format!("Failed to start yt-dlp: {e}"))?;
    if let Some(pid) = child.id() {
        active_pid.store(pid, Ordering::Relaxed);
    }

    let stdout = child.stdout.take();
    let stderr = child.stderr.take();
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<String>();

    fn spawn_stream_reader<R: tokio::io::AsyncRead + Unpin + Send + 'static>(
        mut reader: R,
        tx: tokio::sync::mpsc::UnboundedSender<String>,
    ) {
        tokio::spawn(async move {
            let mut buf = [0_u8; 4096];
            let mut pending = Vec::<u8>::new();
            loop {
                match reader.read(&mut buf).await {
                    Ok(0) | Err(_) => break,
                    Ok(n) => {
                        for &b in &buf[..n] {
                            if b == b'\n' || b == b'\r' {
                                if !pending.is_empty() {
                                    let line = String::from_utf8_lossy(&pending).trim().to_string();
                                    pending.clear();
                                    if !line.is_empty() && tx.send(line).is_err() {
                                        return;
                                    }
                                }
                            } else {
                                pending.push(b);
                            }
                        }
                    }
                }
            }
            if !pending.is_empty() {
                let line = String::from_utf8_lossy(&pending).trim().to_string();
                if !line.is_empty() {
                    let _ = tx.send(line);
                }
            }
        });
    }

    if let Some(out) = stdout {
        spawn_stream_reader(out, tx.clone());
    }
    if let Some(err) = stderr {
        spawn_stream_reader(err, tx.clone());
    }
    drop(tx);

    let mut recent_lines = std::collections::VecDeque::with_capacity(30);
    let mut detected_path: Option<String> = None;
    let mut current_pct = 0_u8;

    while let Some(line) = rx.recv().await {
        if cancel_flag.load(Ordering::Relaxed) {
            let _ = child.kill().await;
            break;
        }
        let noisy = (line.starts_with("[download]") && line.contains('%'))
            || (line.contains("time=") && line.contains("bitrate="))
            || line.starts_with("[#");
        if !noisy {
            emit_log(&line);
        }
        if recent_lines.len() >= 30 {
            recent_lines.pop_front();
        }
        recent_lines.push_back(line.clone());

        if let Some(p) = extract_output_path(&line) {
            detected_path = Some(p);
        }
        if let Some((pct, stage, detail)) = parse_progress_line(&line, current_pct) {
            current_pct = pct;
            emit_prog(pct, &stage, &detail);
        }
    }

    let status = child
        .wait()
        .await
        .map_err(|e| format!("Process wait failed: {e}"))?;
    active_pid.store(0, Ordering::Relaxed);

    let exit_code = status.code().unwrap_or(-1);
    let was_cancelled = cancel_flag.load(Ordering::Relaxed);
    if exit_code == 0 || was_cancelled {
        let _ = fs::remove_dir_all(&temp_work_dir);
    }
    if was_cancelled {
        return Ok(DownloadResult {
            exit_code: -1,
            output_file: None,
            error_summary: None,
        });
    }

    let recent_vec: Vec<String> = recent_lines.into_iter().collect();
    let joined_recent = recent_vec.join("\n");
    if exit_code != 0
        && has_browser_cookies(&options.cookies_browser)
        && is_cookie_database_locked_error(&joined_recent)
    {
        emit_log("Browser cookie database is locked — retrying without browser cookies...");
        let mut retry_opts = options;
        retry_opts.cookies_browser = "none".to_string();
        return Box::pin(download_media(
            app,
            yt_dlp_exe,
            retry_opts,
            cancel_flag,
            active_pid,
        ))
        .await;
    }

    if exit_code != 0 && is_no_video_error(&joined_recent) {
        emit_log("No video stream found — trying photo/image fallback...");
        if let Ok(saved) =
            download_photo(&options.url, &out_dir, cancel_flag, emit_log, emit_prog).await
        {
            return Ok(DownloadResult {
                exit_code: 0,
                output_file: saved.map(|p| p.to_string_lossy().to_string()),
                error_summary: None,
            });
        }
    }

    if exit_code == 0 {
        emit_prog(100, "Completed", "");
    }
    let resolved_file = detected_path.map(|p| {
        let pb = PathBuf::from(&p);
        if pb.is_absolute() {
            pb.to_string_lossy().to_string()
        } else {
            out_dir.join(pb).to_string_lossy().to_string()
        }
    });
    let error_summary = if exit_code != 0 {
        Some(classify_error(&recent_vec, exit_code))
    } else {
        None
    };

    Ok(DownloadResult {
        exit_code,
        output_file: resolved_file,
        error_summary,
    })
}

pub fn parse_progress_line(line: &str, fallback_pct: u8) -> Option<(u8, String, String)> {
    static DL_RE: std::sync::LazyLock<Regex> = std::sync::LazyLock::new(|| {
        Regex::new(
            r"\[download\]\s+(\d+(?:\.\d+)?)%(?:\s+of\s+~?\s*(\S+))?(?:\s+at\s+(\S+))?(?:\s+ETA\s+(\S+))?",
        )
        .expect("valid download regex")
    });
    static FF_RE: std::sync::LazyLock<Regex> = std::sync::LazyLock::new(|| {
        Regex::new(r"time=(\d+:\d+:\d+(?:\.\d+)?)").expect("valid ffmpeg time regex")
    });
    if let Some(cap) = DL_RE.captures(line) {
        let pct = cap
            .get(1)
            .and_then(|m| m.as_str().parse::<f64>().ok())
            .map(|v| v.round().clamp(0.0, 100.0) as u8)
            .unwrap_or(fallback_pct);
        let mut parts = Vec::new();
        for idx in [2, 3, 4] {
            if let Some(m) = cap.get(idx) {
                let s = m.as_str();
                if s != "Unknown" {
                    if idx == 4 {
                        parts.push(format!("ETA {s}"));
                    } else {
                        parts.push(s.to_string());
                    }
                }
            }
        }
        return Some((pct, "Downloading...".to_string(), parts.join(" • ")));
    }
    if line.starts_with("[Merger]") {
        return Some((fallback_pct.max(95), "Merging streams with FFmpeg...".to_string(), String::new()));
    }
    if line.starts_with("[ExtractAudio]") {
        return Some((fallback_pct.max(95), "Converting audio with FFmpeg...".to_string(), String::new()));
    }
    if line.starts_with("[EmbedThumbnail]") || line.starts_with("[Metadata]") || line.starts_with("[EmbedSubtitle]") {
        return Some((fallback_pct.max(98), "Embedding metadata/media with FFmpeg...".to_string(), String::new()));
    }
    if line.starts_with("[MoveFiles]") {
        return Some((fallback_pct.max(99), "Moving final file to destination...".to_string(), String::new()));
    }
    if line.contains("time=") && (line.contains("bitrate=") || line.contains("speed=")) {
        if let Some(cap) = FF_RE.captures(line) {
            if let Some(m) = cap.get(1) {
                return Some((
                    fallback_pct.max(30),
                    "Processing stream with FFmpeg...".to_string(),
                    format!("time {}", m.as_str()),
                ));
            }
        }
    }
    None
}

pub fn extract_output_path(line: &str) -> Option<String> {
    static PATH_REGEXES: std::sync::LazyLock<Vec<Regex>> = std::sync::LazyLock::new(|| {
        [
            r#"\[MoveFiles\]\s+Moving file ".+?" to "(.+)""#,
            r#"\[Merger\]\s+Merging formats into "(.+)""#,
            r"\[ExtractAudio\]\s+Destination:\s+(.+)",
            r"\[download\]\s+Destination:\s+(.+)",
            r"\[download\]\s+(.+?)\s+has already been downloaded",
        ]
        .into_iter()
        .map(|p| Regex::new(p).expect("valid output path regex"))
        .collect()
    });
    for re in PATH_REGEXES.iter() {
        if let Some(cap) = re.captures(line) {
            if let Some(m) = cap.get(1) {
                return Some(m.as_str().trim().to_string());
            }
        }
    }
    None
}

pub fn classify_error(lines: &[String], exit_code: i32) -> String {
    if lines.is_empty() {
        return format!("Process exited with code {exit_code}.");
    }
    let joined = lines.join("\n").to_ascii_lowercase();
    if is_cookie_database_locked_error(&joined) {
        return "Browser cookie database is locked (close browser completely, or switch Cookies to 'none' or 'firefox').".to_string();
    }
    if joined.contains("sign in to confirm")
        || joined.contains("login required")
        || joined.contains("http error 403")
        || joined.contains("http error 401")
        || joined.contains("confirm you're not a bot")
    {
        return "Authentication or bot check required. Try selecting a browser under Cookies.".to_string();
    }
    if joined.contains("winerror 32")
        || joined.contains("being used by another process")
        || joined.contains("permission denied")
    {
        return "File is locked or permission denied. Close any player/antivirus holding the file and retry.".to_string();
    }
    if joined.contains("no space left on device") || joined.contains("not enough space") {
        return "Not enough disk space in the output folder.".to_string();
    }
    if joined.contains("video unavailable")
        || joined.contains("private video")
        || joined.contains("has been removed")
    {
        return "This video is unavailable, private, or removed.".to_string();
    }
    if joined.contains("unsupported url") {
        return "Unsupported URL or extractor not available for this site.".to_string();
    }
    if joined.contains("getaddrinfo failed")
        || joined.contains("timed out")
        || joined.contains("connection reset")
    {
        return "Network error. Check your connection or toggle Force IPv4.".to_string();
    }
    for l in lines.iter().rev() {
        if l.trim().to_ascii_lowercase().starts_with("error:") {
            return l.trim().to_string();
        }
    }
    format!("Download failed with exit code {exit_code}.")
}

pub fn estimate_sizes_by_format(
    entries: &[serde_json::Value],
    duration_seconds: f64,
    fallback_approx: i64,
) -> HashMap<String, i64> {
    let mut map = HashMap::new();
    let has_codec = |v: &serde_json::Value, key: &str| -> bool {
        v.get(key)
            .and_then(|x| x.as_str())
            .map(|s| !s.is_empty() && s != "none" && s != "null")
            .unwrap_or(false)
    };
    let est_bytes = |v: &serde_json::Value| -> i64 {
        if let Some(fs) = v.get("filesize").and_then(|x| x.as_i64()).filter(|&n| n > 0) {
            return fs;
        }
        if let Some(fa) = v.get("filesize_approx").and_then(|x| x.as_i64()).filter(|&n| n > 0) {
            return fa;
        }
        if let Some(tbr) = v.get("tbr").and_then(|x| x.as_f64()).filter(|&n| n > 0.0) {
            if duration_seconds > 0.0 {
                return ((tbr * 1000.0 / 8.0) * duration_seconds).round() as i64;
            }
        }
        -1
    };

    let mut best_audio_bytes = -1_i64;
    let mut best_m4a_bytes = -1_i64;
    let mut best_muxed_bytes = -1_i64;

    for e in entries {
        let ext = e.get("ext").and_then(|x| x.as_str()).unwrap_or("");
        if ext.eq_ignore_ascii_case("mhtml") {
            continue;
        }
        let hv = has_codec(e, "vcodec");
        let ha = has_codec(e, "acodec");
        let bytes = est_bytes(e);
        if !hv && ha {
            if bytes > best_audio_bytes {
                best_audio_bytes = bytes;
            }
            if ext.eq_ignore_ascii_case("m4a") && bytes > best_m4a_bytes {
                best_m4a_bytes = bytes;
            }
        } else if hv && ha && bytes > best_muxed_bytes {
            best_muxed_bytes = bytes;
        }
    }

    for fmt in [
        FormatOption::BestMp4,
        FormatOption::Mp42160p,
        FormatOption::Mp41440p,
        FormatOption::Mp41080p,
        FormatOption::Mp4720p,
        FormatOption::Mp4480p,
        FormatOption::Mp4360p,
        FormatOption::Mp4240p,
        FormatOption::Mp4144p,
        FormatOption::BestMkv,
        FormatOption::SingleStreamMp4,
        FormatOption::AudioMp3,
        FormatOption::AudioM4a,
        FormatOption::AudioFlac,
        FormatOption::AudioWav,
    ] {
        let est = match fmt {
            FormatOption::AudioMp3 => {
                if duration_seconds > 0.0 {
                    ((320_000.0 / 8.0) * duration_seconds).round() as i64
                } else {
                    best_audio_bytes
                }
            }
            FormatOption::AudioM4a => {
                if best_m4a_bytes > 0 {
                    best_m4a_bytes
                } else if best_audio_bytes > 0 {
                    best_audio_bytes
                } else if duration_seconds > 0.0 {
                    ((128_000.0 / 8.0) * duration_seconds).round() as i64
                } else {
                    -1
                }
            }
            FormatOption::AudioFlac => {
                if duration_seconds > 0.0 {
                    ((900_000.0 / 8.0) * duration_seconds).round() as i64
                } else {
                    best_audio_bytes
                }
            }
            FormatOption::AudioWav => {
                if duration_seconds > 0.0 {
                    ((1_411_200.0 / 8.0) * duration_seconds).round() as i64
                } else {
                    best_audio_bytes
                }
            }
            FormatOption::SingleStreamMp4 => best_muxed_bytes,
            _ => {
                let max_h = fmt.max_height();
                let mut best_v_height = -1_i64;
                let mut best_v_bytes = -1_i64;
                let mut best_v_has_audio = false;
                for e in entries {
                    let ext = e.get("ext").and_then(|x| x.as_str()).unwrap_or("");
                    if ext.eq_ignore_ascii_case("mhtml") || !has_codec(e, "vcodec") {
                        continue;
                    }
                    let h = e.get("height").and_then(|x| x.as_i64()).unwrap_or(0);
                    if max_h > 0 && (h <= 0 || h > max_h) {
                        continue;
                    }
                    let bytes = est_bytes(e);
                    if h > best_v_height || (h == best_v_height && bytes > best_v_bytes) {
                        best_v_height = h;
                        best_v_bytes = bytes;
                        best_v_has_audio = has_codec(e, "acodec");
                    }
                }
                if best_v_bytes > 0 {
                    if best_v_has_audio || best_audio_bytes <= 0 {
                        best_v_bytes
                    } else {
                        best_v_bytes + best_audio_bytes
                    }
                } else if max_h == 0 && fallback_approx > 0 {
                    fallback_approx
                } else {
                    -1
                }
            }
        };
        if est > 0 {
            map.insert(fmt.key_str().to_string(), est);
        }
    }
    map
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_progress_and_error_classification() {
        let p = parse_progress_line("[download]  42.5% of ~  120.50MiB at    4.21MiB/s ETA 00:16", 0)
            .unwrap();
        assert_eq!(p.0, 43);
        assert!(p.2.contains("120.50MiB"));

        assert!(classify_error(&["ERROR: Could not copy Chrome cookie database.".to_string()], 1)
            .contains("locked"));
        assert!(classify_error(&["ERROR: [WinError 32] file locked".to_string()], 1)
            .contains("locked"));
    }

    #[test]
    fn test_estimate_sizes() {
        let json: Vec<serde_json::Value> = serde_json::from_str(
            r#"[
              {"ext":"m4a","vcodec":"none","acodec":"mp4a.40.2","filesize":2000000,"tbr":128},
              {"ext":"mp4","height":720,"vcodec":"avc1","acodec":"none","filesize":16000000,"tbr":1000},
              {"ext":"mp4","height":1080,"vcodec":"avc1","acodec":"none","filesize":32000000,"tbr":2000}
            ]"#,
        )
        .unwrap();
        let sizes = estimate_sizes_by_format(&json, 120.0, -1);
        assert_eq!(sizes.get("mp4_1080p"), Some(&34_000_000));
        assert_eq!(sizes.get("mp4_720p"), Some(&18_000_000));
        assert_eq!(sizes.get("audio_m4a"), Some(&2_000_000));
    }

    #[test]
    fn test_format_option_serde_keys() {
        for key in [
            "best_mp4",
            "mp4_2160p",
            "mp4_1440p",
            "mp4_1080p",
            "mp4_720p",
            "mp4_480p",
            "mp4_360p",
            "mp4_240p",
            "mp4_144p",
            "best_mkv",
            "single_stream_mp4",
            "audio_mp3",
            "audio_m4a",
            "audio_flac",
            "audio_wav",
        ] {
            let parsed: FormatOption =
                serde_json::from_str(&format!("\"{key}\"")).expect("valid format key");
            assert_eq!(parsed.key_str(), key);
        }
    }

    #[test]
    fn test_format_selector_and_extract_output_path() {
        assert_eq!(
            FormatOption::AudioMp3.format_selector(false),
            Some("ba/b".to_string())
        );
        assert_eq!(
            FormatOption::AudioWav.format_selector(true),
            Some("(ba[protocol^=m3u8])/ba/b".to_string())
        );
        assert_eq!(
            extract_output_path("[Merger] Merging formats into \"C:\\Videos\\test.mp4\""),
            Some("C:\\Videos\\test.mp4".to_string())
        );
        assert_eq!(
            extract_output_path("[download] Destination: C:\\Videos\\clip.mp4"),
            Some("C:\\Videos\\clip.mp4".to_string())
        );
    }

    #[test]
    fn test_build_download_args_flags_and_guards() {
        let base_opts = DownloadOptions {
            url: "https://example.com/watch?v=12345678901".to_string(),
            output_dir: "C:\\Downloads".to_string(),
            format: FormatOption::AudioWav,
            audio_bitrate: "192".to_string(),
            clip_start: "00:10".to_string(),
            clip_end: "00:25".to_string(),
            embed_metadata: true,
            embed_subtitles: false,
            subtitle_lang: "en".to_string(),
            speed_boost: false,
            force_ipv4: true,
            ffmpeg_path: "".to_string(),
            aria2c_path: "".to_string(),
            js_runtimes: vec![],
            cookies_browser: "none".to_string(),
            download_playlist: false,
        };
        let args = build_download_args("ytdlp.exe", &base_opts, None).unwrap();
        assert!(args.contains(&"--ignore-config".to_string()));
        assert!(args.contains(&"--trim-filenames".to_string()));
        assert!(args.contains(&"--force-keyframes-at-cuts".to_string()));
        assert!(args.contains(&"--embed-metadata".to_string()));
        assert!(!args.contains(&"--embed-thumbnail".to_string()));
        assert!(args.contains(&"-4".to_string()));
    }
}
