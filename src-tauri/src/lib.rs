mod photo;
mod tools;
mod updater;
mod utils;
mod ytdlp;

use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::Arc;
use tauri::{AppHandle, State};

pub struct AppState {
    pub cancel_flag: Arc<AtomicBool>,
    pub active_pid: Arc<AtomicU32>,
}

#[tauri::command]
fn get_default_output_dir() -> String {
    utils::default_output_dir().to_string_lossy().to_string()
}

#[tauri::command]
async fn detect_tools(
    custom_ytdlp: Option<String>,
    custom_ffmpeg: Option<String>,
) -> Result<tools::ToolBundleStatus, String> {
    tokio::task::spawn_blocking(move || {
        tools::detect_tools(custom_ytdlp.as_deref(), custom_ffmpeg.as_deref())
    })
    .await
    .map_err(|e| format!("Tool detection failed: {e}"))
}

#[tauri::command]
async fn bootstrap_missing_tools(
    app: AppHandle,
    custom_ytdlp: Option<String>,
    custom_ffmpeg: Option<String>,
) -> Result<tools::ToolBundleStatus, String> {
    tools::bootstrap_missing_tools(&app, custom_ytdlp.as_deref(), custom_ffmpeg.as_deref()).await
}

#[tauri::command]
async fn update_tools(
    app: AppHandle,
    custom_ytdlp: Option<String>,
    custom_ffmpeg: Option<String>,
    update_ffmpeg: bool,
) -> Result<tools::ToolBundleStatus, String> {
    tools::update_tools(
        &app,
        custom_ytdlp.as_deref(),
        custom_ffmpeg.as_deref(),
        update_ffmpeg,
    )
    .await
}

#[tauri::command]
async fn inspect_media(
    yt_dlp_exe: String,
    ffmpeg_path: String,
    js_runtimes: Vec<String>,
    cookies_browser: String,
    url: String,
) -> Result<ytdlp::VideoInfo, String> {
    ytdlp::fetch_info(&yt_dlp_exe, &ffmpeg_path, &js_runtimes, &cookies_browser, &url).await
}

#[tauri::command]
async fn get_direct_links(
    yt_dlp_exe: String,
    ffmpeg_path: String,
    js_runtimes: Vec<String>,
    cookies_browser: String,
    format: ytdlp::FormatOption,
    url: String,
) -> Result<Vec<String>, String> {
    let selector = format.format_selector(false);
    ytdlp::fetch_direct_urls(
        &yt_dlp_exe,
        &ffmpeg_path,
        &js_runtimes,
        &cookies_browser,
        selector,
        &url,
    )
    .await
}

#[tauri::command]
async fn get_discord_link(
    yt_dlp_exe: String,
    ffmpeg_path: String,
    js_runtimes: Vec<String>,
    cookies_browser: String,
    url: String,
) -> Result<String, String> {
    let urls = ytdlp::fetch_direct_urls(
        &yt_dlp_exe,
        &ffmpeg_path,
        &js_runtimes,
        &cookies_browser,
        Some("b[ext=mp4][protocol^=http]/b[protocol^=http]/b[ext=mp4]/b".to_string()),
        &url,
    )
    .await?;
    urls.into_iter()
        .next()
        .ok_or_else(|| "No shareable URL found.".to_string())
}

#[tauri::command]
async fn start_download(
    app: AppHandle,
    state: State<'_, AppState>,
    yt_dlp_exe: String,
    options: ytdlp::DownloadOptions,
) -> Result<ytdlp::DownloadResult, String> {
    state.cancel_flag.store(false, Ordering::Relaxed);
    ytdlp::download_media(
        &app,
        &yt_dlp_exe,
        options,
        &state.cancel_flag,
        &state.active_pid,
    )
    .await
}

#[tauri::command]
fn cancel_download(state: State<'_, AppState>) {
    state.cancel_flag.store(true, Ordering::Relaxed);
    let pid = state.active_pid.load(Ordering::Relaxed);
    if pid > 0 {
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            let _ = std::process::Command::new("taskkill")
                .args(["/F", "/T", "/PID", &pid.to_string()])
                .creation_flags(0x0800_0000)
                .spawn();
        }
    }
}

#[tauri::command]
async fn check_updates(repo: Option<String>) -> Result<updater::UpdateInfo, String> {
    updater::check_for_updates(repo.as_deref()).await
}

#[tauri::command]
async fn apply_app_update(app: AppHandle, exe_url: String) -> Result<(), String> {
    updater::download_and_apply_app_update(&exe_url).await?;
    app.exit(0);
    Ok(())
}

#[tauri::command]
fn open_in_output(path: String, output_dir: String) -> Result<(), String> {
    let p = std::fs::canonicalize(&path).map_err(|e| format!("Invalid path: {e}"))?;
    let d = std::fs::canonicalize(&output_dir).map_err(|e| format!("Invalid output dir: {e}"))?;
    if !p.starts_with(&d) {
        return Err("Path is outside the download folder.".to_string());
    }
    tauri_plugin_opener::open_path(p, None::<&str>).map_err(|e| e.to_string())
}

fn clean_stale_work_dirs() {
    let root = std::env::temp_dir().join("fetcher_work");
    let Some(cutoff) =
        std::time::SystemTime::now().checked_sub(std::time::Duration::from_secs(7 * 86400))
    else {
        return;
    };
    if let Ok(rd) = std::fs::read_dir(root) {
        for entry in rd.flatten() {
            if entry
                .metadata()
                .and_then(|m| m.modified())
                .is_ok_and(|t| t < cutoff)
            {
                let _ = std::fs::remove_dir_all(entry.path());
            }
        }
    }
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .setup(|_| {
            clean_stale_work_dirs();
            Ok(())
        })
        .manage(AppState {
            cancel_flag: Arc::new(AtomicBool::new(false)),
            active_pid: Arc::new(AtomicU32::new(0)),
        })
        .invoke_handler(tauri::generate_handler![
            get_default_output_dir,
            detect_tools,
            bootstrap_missing_tools,
            update_tools,
            inspect_media,
            get_direct_links,
            get_discord_link,
            start_download,
            cancel_download,
            check_updates,
            apply_app_update,
            open_in_output
        ])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}
