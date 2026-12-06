//! ArchiveFerry Desktop — native Tauri v2 wrapper directly invoking `archiveferry-core`.
//! All heavy I/O and dialogs run off the UI main thread so the macOS/Windows/Linux event loop
//! never blocks or shows "(Not Responding)".

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use archiveferry_core as engine;
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    fs,
    path::{Path, PathBuf},
    process::Command,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::{SystemTime, UNIX_EPOCH},
};

struct SleepGuard {
    #[cfg(target_os = "macos")]
    child: Option<std::process::Child>,
}

impl SleepGuard {
    fn acquire() -> Self {
        #[cfg(target_os = "macos")]
        {
            let pid = std::process::id().to_string();
            let child = Command::new("caffeinate")
                .args(["-i", "-w", &pid])
                .stdin(std::process::Stdio::null())
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .spawn()
                .ok();
            Self { child }
        }
        #[cfg(not(target_os = "macos"))]
        {
            Self {}
        }
    }
}

impl Drop for SleepGuard {
    fn drop(&mut self) {
        #[cfg(target_os = "macos")]
        if let Some(ref mut c) = self.child {
            let _ = c.kill();
            let _ = c.wait();
        }
    }
}

fn notify_os(title: &str, body: &str) {
    #[cfg(target_os = "macos")]
    {
        let esc = |s: &str| {
            s.chars()
                .filter(|c| !c.is_control())
                .take(180)
                .collect::<String>()
                .replace('\\', "\\\\")
                .replace('"', "\\\"")
        };
        let script = format!(
            "display notification \"{}\" with title \"{}\"",
            esc(body),
            esc(title)
        );
        let _ = Command::new("osascript")
            .args(["-e", &script])
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn();
    }
    #[cfg(target_os = "linux")]
    {
        let _ = Command::new("notify-send")
            .args([title, body])
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn();
    }
    #[cfg(not(any(target_os = "macos", target_os = "linux")))]
    {
        let _ = (title, body);
    }
}

struct ActiveRun {
    operation: String,
    state: String,
    error: Option<String>,
    result: Option<Value>,
    progress: Arc<engine::ProgressTracker>,
    cancel: Arc<AtomicBool>,
}

impl ActiveRun {
    fn to_json(&self) -> Value {
        json!({
            "operation": self.operation,
            "state": self.state,
            "error": self.error,
            "result": self.result,
            "progress": self.progress.snapshot()
        })
    }
}

#[derive(Default)]
struct DesktopState {
    runs: Arc<Mutex<HashMap<PathBuf, ActiveRun>>>,
}

#[derive(Deserialize)]
struct PlanRequest {
    job: String,
    destination: String,
    account: String,
    inputs: Vec<String>,
    #[serde(default)]
    consolidate_exact: bool,
    #[serde(default)]
    quarantine_errors: bool,
    #[serde(default)]
    template: Option<String>,
    #[serde(default)]
    source_kind: Option<String>,
    #[serde(default)]
    previous_job: Option<String>,
}

fn err_str(e: impl std::fmt::Display) -> String {
    format!("{e:#}")
}

fn home_dir() -> PathBuf {
    std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."))
}

fn default_jobs_root() -> PathBuf {
    let dir = home_dir().join("ArchiveFerry-jobs");
    let _ = fs::create_dir_all(&dir);
    dir
}

fn suggested_job_path() -> String {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    default_jobs_root()
        .join(format!("migracion-{secs}"))
        .to_string_lossy()
        .into_owned()
}

fn detect_mounted_volumes() -> Vec<Value> {
    let mut volumes = Vec::new();
    let scan_roots: &[&str] = if cfg!(target_os = "macos") {
        &["/Volumes"]
    } else if cfg!(target_os = "linux") {
        &["/mnt", "/media"]
    } else {
        &[]
    };
    for root in scan_roots {
        let Ok(entries) = fs::read_dir(root) else {
            continue;
        };
        for entry in entries.flatten() {
            let p = entry.path();
            let Ok(meta) = fs::symlink_metadata(&p) else {
                continue;
            };
            if meta.is_symlink() || !meta.is_dir() {
                continue;
            }
            let name = entry.file_name().to_string_lossy().into_owned();
            if name.starts_with('.') {
                continue;
            }
            let free = fs2::available_space(&p).ok();
            volumes.push(json!({
                "name": name,
                "path": p.to_string_lossy(),
                "available_bytes": free
            }));
        }
    }
    volumes
}

#[tauri::command]
async fn cmd_defaults() -> Value {
    tauri::async_runtime::spawn_blocking(|| {
        let jobs_root = default_jobs_root();
        let home = home_dir();
        let pictures = home.join("Pictures");
        let apple_lib = pictures.join("Photos Library.photoslibrary");
        json!({
            "home": home.to_string_lossy(),
            "state_root": jobs_root.to_string_lossy(),
            "suggested_job": suggested_job_path(),
            "suggested_destination": pictures.join("ArchiveFerry").to_string_lossy(),
            "apple_photos_detected": apple_lib.is_dir().then(|| apple_lib.to_string_lossy().into_owned()),
            "mounted_volumes": detect_mounted_volumes()
        })
    })
    .await
    .unwrap_or_else(|_| json!({}))
}

#[tauri::command]
async fn cmd_pick_files(prompt: Option<String>) -> Result<Vec<String>, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let label =
            prompt.unwrap_or_else(|| "Select Google Takeout archives or media files".to_owned());
        #[cfg(target_os = "macos")]
        {
            let escaped = label.replace('\\', "\\\\").replace('"', "\\\"");
            let script = format!(
                "set chosen to choose file with prompt \"{escaped}\" with multiple selections allowed\n\
                 set out to \"\"\n\
                 repeat with f in chosen\n\
                   set out to out & (POSIX path of f) & linefeed\n\
                 end repeat\n\
                 return out"
            );
            let out = Command::new("osascript")
                .args(["-e", &script])
                .output()
                .map_err(err_str)?;
            if !out.status.success() {
                let stderr = String::from_utf8_lossy(&out.stderr);
                if stderr.contains("-128") {
                    return Ok(Vec::new());
                }
                return Err(stderr.trim().to_owned());
            }
            Ok(String::from_utf8_lossy(&out.stdout)
                .lines()
                .map(|l| l.trim().trim_end_matches('/').to_owned())
                .filter(|l| !l.is_empty())
                .collect())
        }
        #[cfg(target_os = "linux")]
        {
            let out = Command::new("zenity")
                .args([
                    "--file-selection",
                    "--multiple",
                    "--separator=\n",
                    "--title",
                    &label,
                ])
                .output()
                .map_err(err_str)?;
            if !out.status.success() {
                return Ok(Vec::new());
            }
            Ok(String::from_utf8_lossy(&out.stdout)
                .lines()
                .map(|l| l.trim().to_owned())
                .filter(|l| !l.is_empty())
                .collect())
        }
        #[cfg(not(any(target_os = "macos", target_os = "linux")))]
        {
            let _ = label;
            Err("Native file dialog unavailable on this OS; enter path manually".to_owned())
        }
    })
    .await
    .map_err(err_str)?
}

#[tauri::command]
async fn cmd_pick_folder(prompt: Option<String>) -> Result<Option<String>, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let label = prompt.unwrap_or_else(|| "Select a folder".to_owned());
        #[cfg(target_os = "macos")]
        {
            let escaped = label.replace('\\', "\\\\").replace('"', "\\\"");
            let script = format!("POSIX path of (choose folder with prompt \"{escaped}\")");
            let out = Command::new("osascript")
                .args(["-e", &script])
                .output()
                .map_err(err_str)?;
            if !out.status.success() {
                let stderr = String::from_utf8_lossy(&out.stderr);
                if stderr.contains("-128") {
                    return Ok(None);
                }
                return Err(stderr.trim().to_owned());
            }
            let path = String::from_utf8_lossy(&out.stdout)
                .trim()
                .trim_end_matches('/')
                .to_owned();
            if path.is_empty() {
                Ok(Some("/".to_owned()))
            } else {
                Ok(Some(path))
            }
        }
        #[cfg(target_os = "linux")]
        {
            let out = Command::new("zenity")
                .args(["--file-selection", "--directory", "--title", &label])
                .output()
                .map_err(err_str)?;
            if !out.status.success() {
                return Ok(None);
            }
            let path = String::from_utf8_lossy(&out.stdout).trim().to_owned();
            Ok((!path.is_empty()).then_some(path))
        }
        #[cfg(not(any(target_os = "macos", target_os = "linux")))]
        {
            let _ = label;
            Err("Native folder dialog unavailable on this OS; enter path manually".to_owned())
        }
    })
    .await
    .map_err(err_str)?
}

#[tauri::command]
fn cmd_open_folder(path: String) -> Result<(), String> {
    let p = Path::new(&path);
    if !p.exists() {
        return Err("Folder does not exist".to_owned());
    }
    #[cfg(target_os = "macos")]
    {
        Command::new("open").arg(p).spawn().map_err(err_str)?;
        Ok(())
    }
    #[cfg(target_os = "linux")]
    {
        Command::new("xdg-open").arg(p).spawn().map_err(err_str)?;
        Ok(())
    }
    #[cfg(target_os = "windows")]
    {
        Command::new("explorer").arg(p).spawn().map_err(err_str)?;
        Ok(())
    }
}

#[tauri::command]
async fn cmd_list_jobs(state: tauri::State<'_, DesktopState>) -> Result<Value, String> {
    let runs = state.runs.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let root = default_jobs_root();
        let mut items = Vec::new();
        if let Ok(entries) = fs::read_dir(&root) {
            let mut paths: Vec<PathBuf> = entries.flatten().map(|e| e.path()).collect();
            paths.sort();
            paths.reverse();
            for p in paths {
                if p.join("inventory.sqlite").is_file()
                    && let Ok(st) = engine::status(&p)
                {
                    let active = runs
                        .lock()
                        .ok()
                        .and_then(|m| m.get(&p).map(ActiveRun::to_json));
                    items.push(json!({
                        "job": p.to_string_lossy(),
                        "status": st,
                        "active_task": active
                    }));
                }
            }
        }
        json!({ "jobs": items })
    })
    .await
    .map_err(err_str)
}

#[tauri::command]
async fn cmd_expand_source(path: String) -> Result<Value, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let p = PathBuf::from(&path);
        if let Some(archives) = engine::expand_archive_directory(&p) {
            let paths: Vec<String> = archives
                .into_iter()
                .map(|a| a.to_string_lossy().into_owned())
                .collect();
            json!({ "expanded": true, "paths": paths })
        } else {
            json!({ "expanded": false, "paths": [path] })
        }
    })
    .await
    .map_err(err_str)
}

#[tauri::command]
async fn cmd_delete_job(
    state: tauri::State<'_, DesktopState>,
    job: String,
) -> Result<Value, String> {
    let runs = state.runs.clone();
    let path = PathBuf::from(&job);
    tauri::async_runtime::spawn_blocking(move || {
        if let Ok(m) = runs.lock()
            && let Some(run) = m.get(&path)
            && run.state == "running"
        {
            return Err(
                "This migration is currently running; pause or cancel it before deleting."
                    .to_owned(),
            );
        }
        engine::delete_job_state(&default_jobs_root(), &path).map_err(err_str)?;
        if let Ok(mut m) = runs.lock() {
            m.remove(&path);
        }
        Ok(json!({ "deleted": true, "job": job }))
    })
    .await
    .map_err(err_str)?
}

#[tauri::command]
async fn cmd_doctor() -> Result<Value, String> {
    tauri::async_runtime::spawn_blocking(|| {
        let tool = |bin: &str, arg: &str| {
            Command::new(bin)
                .arg(arg)
                .output()
                .ok()
                .filter(|o| o.status.success())
                .and_then(|o| {
                    String::from_utf8_lossy(&o.stdout)
                        .lines()
                        .next()
                        .map(str::to_owned)
                })
        };
        json!({
            "runtime": "tauri-desktop",
            "version": env!("CARGO_PKG_VERSION"),
            "os": std::env::consts::OS,
            "arch": std::env::consts::ARCH,
            "exiftool_optional": tool("exiftool", "-ver"),
            "ffprobe_optional": tool("ffprobe", "-version"),
            "ffmpeg_optional": tool("ffmpeg", "-version")
        })
    })
    .await
    .map_err(err_str)
}

/// Start dry-run planning asynchronously in a background thread so the UI never freezes.
/// Poll `cmd_status` to observe live progress, file/byte counters, logs, and completion.
#[tauri::command]
fn cmd_plan(state: tauri::State<'_, DesktopState>, req: PlanRequest) -> Result<Value, String> {
    let template = match req.template.as_deref().unwrap_or("year-month") {
        "year-month" => engine::LayoutTemplate::YearMonth,
        "year-month-day" => engine::LayoutTemplate::YearMonthDay,
        "original-path" => engine::LayoutTemplate::OriginalPath,
        other => return Err(format!("unknown template {other:?}")),
    };
    let job = if req.job.trim().is_empty() || Path::new(&req.job).exists() {
        PathBuf::from(suggested_job_path())
    } else {
        PathBuf::from(&req.job)
    };
    if let Some(parent) = job.parent()
        && !parent.as_os_str().is_empty()
    {
        let _ = fs::create_dir_all(parent);
    }

    let progress = Arc::new(engine::ProgressTracker::new("starting"));
    let cancel = Arc::new(AtomicBool::new(false));
    {
        let mut runs = state.runs.lock().map_err(err_str)?;
        runs.insert(
            job.clone(),
            ActiveRun {
                operation: "plan".to_owned(),
                state: "running".to_owned(),
                error: None,
                result: None,
                progress: progress.clone(),
                cancel: cancel.clone(),
            },
        );
    }

    let runs_bg = state.runs.clone();
    let job_bg = job.clone();
    std::thread::spawn(move || {
        let _sleep = SleepGuard::acquire();
        let outcome = (|| -> Result<(), String> {
            let raw_inputs: Vec<PathBuf> = req.inputs.iter().map(PathBuf::from).collect();
            let inputs = if req.source_kind.as_deref() == Some("apple-photos") {
                raw_inputs
                    .iter()
                    .map(|p| {
                        engine::adapters::apple_photos::ApplePhotosAdapter::resolve_media_root(p)
                            .map_err(err_str)
                    })
                    .collect::<Result<Vec<_>, String>>()?
            } else {
                raw_inputs
            };
            let dest = PathBuf::from(&req.destination);
            if !dest.exists() {
                let parent_ok = dest
                    .parent()
                    .is_some_and(|p| p.is_dir() && p != Path::new("/Volumes"));
                if parent_ok {
                    fs::create_dir(&dest).map_err(err_str)?;
                }
            }
            let prev = req
                .previous_job
                .as_deref()
                .filter(|s| !s.is_empty())
                .map(PathBuf::from);
            engine::plan_with_config(
                &job_bg,
                &dest,
                &inputs,
                &req.account,
                &engine::PlanOptions {
                    consolidate_exact: req.consolidate_exact,
                    template,
                    quarantine_errors: req.quarantine_errors,
                    previous_job: prev.as_deref(),
                    progress: Some(progress.clone()),
                    cancel: Some(cancel.clone()),
                },
            )
            .map_err(err_str)
        })();

        if let Ok(mut runs) = runs_bg.lock()
            && let Some(run) = runs.get_mut(&job_bg)
        {
            match outcome {
                Ok(()) => {
                    run.state = "completed".to_owned();
                    run.progress.set_phase("completed");
                    notify_os(
                        "ArchiveFerry",
                        "Análisis completado. Listo para revisar y copiar.",
                    );
                }
                Err(msg) => {
                    run.state = "error".to_owned();
                    run.error = Some(msg.clone());
                    run.progress.log(format!("Stopped: {msg}"));
                    if !msg.to_lowercase().contains("cancelled by user") {
                        notify_os("ArchiveFerry", &format!("Análisis detenido: {msg}"));
                    }
                }
            }
        }
    });

    Ok(json!({
        "job": job.to_string_lossy(),
        "started": true
    }))
}

#[tauri::command]
async fn cmd_status(state: tauri::State<'_, DesktopState>, job: String) -> Result<Value, String> {
    let runs = state.runs.clone();
    let path = PathBuf::from(&job);
    tauri::async_runtime::spawn_blocking(move || {
        let active = runs
            .lock()
            .ok()
            .and_then(|m| m.get(&path).map(ActiveRun::to_json));
        let status = engine::status(&path).ok();
        if status.is_none() && active.is_none() {
            return Err("Job not found".to_owned());
        }
        Ok(json!({
            "job": path.to_string_lossy(),
            "status": status,
            "active_task": active
        }))
    })
    .await
    .map_err(err_str)?
}

#[tauri::command(rename_all = "snake_case")]
fn cmd_migrate(
    state: tauri::State<'_, DesktopState>,
    job: String,
    profile: String,
    continue_on_error: bool,
    max_bandwidth_mbps: Option<u64>,
    fast_preflight: Option<bool>,
) -> Result<Value, String> {
    let prof = match profile.as_str() {
        "eco" => engine::ExecutionProfile::Eco,
        "balanced" => engine::ExecutionProfile::Balanced,
        "performance" => engine::ExecutionProfile::Performance,
        other => return Err(format!("unknown profile {other:?}")),
    };
    let path = PathBuf::from(&job);
    let progress = Arc::new(engine::ProgressTracker::new("preflight-check"));
    let cancel = Arc::new(AtomicBool::new(false));
    {
        let mut runs = state.runs.lock().map_err(err_str)?;
        runs.insert(
            path.clone(),
            ActiveRun {
                operation: "migrate".to_owned(),
                state: "running".to_owned(),
                error: None,
                result: None,
                progress: progress.clone(),
                cancel: cancel.clone(),
            },
        );
    }

    let runs_bg = state.runs.clone();
    let job_bg = path.clone();
    std::thread::spawn(move || {
        let _sleep = SleepGuard::acquire();
        let opts = engine::MigrateOptions {
            profile: prof,
            continue_on_error,
            max_bandwidth_mbps: max_bandwidth_mbps.filter(|&v| v > 0),
            progress_stderr: false,
            fast_preflight: fast_preflight.unwrap_or(true),
            cancel: Some(cancel),
            progress: Some(progress.clone()),
        };
        let res = engine::migrate_with_config(&job_bg, &opts);
        if let Ok(mut runs) = runs_bg.lock()
            && let Some(run) = runs.get_mut(&job_bg)
        {
            match res {
                Ok(()) => {
                    run.state = "completed".to_owned();
                    run.progress.set_phase("completed");
                    notify_os(
                        "ArchiveFerry",
                        "Migración completada y verificada byte a byte.",
                    );
                }
                Err(e) => {
                    let msg = format!("{e:#}");
                    run.state = "error".to_owned();
                    run.error = Some(msg.clone());
                    run.progress.log(format!("Stopped: {msg}"));
                    if !msg.to_lowercase().contains("cancelled by user") {
                        notify_os("ArchiveFerry", &format!("Migración detenida: {msg}"));
                    }
                }
            }
        }
    });

    Ok(json!({ "started": true }))
}

#[tauri::command]
fn cmd_cancel(state: tauri::State<'_, DesktopState>, job: String) -> Value {
    let path = PathBuf::from(&job);
    let signalled = state
        .runs
        .lock()
        .ok()
        .and_then(|m| {
            m.get(&path).map(|run| {
                run.cancel.store(true, Ordering::Relaxed);
                run.progress.log("Cancellation requested by user...");
                true
            })
        })
        .unwrap_or(false);
    json!({ "cancel_requested": signalled })
}

#[tauri::command]
async fn cmd_rebind_destination(job: String) -> Result<Value, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let path = PathBuf::from(&job);
        let status = engine::rebind_destination(&path).map_err(err_str)?;
        Ok(json!({ "job": path.to_string_lossy(), "status": status }))
    })
    .await
    .map_err(err_str)?
}

#[tauri::command]
fn cmd_verify(state: tauri::State<'_, DesktopState>, job: String) -> Result<Value, String> {
    let path = PathBuf::from(&job);
    let progress = Arc::new(engine::ProgressTracker::new("verifying"));
    let cancel = Arc::new(AtomicBool::new(false));
    {
        let mut runs = state.runs.lock().map_err(err_str)?;
        runs.insert(
            path.clone(),
            ActiveRun {
                operation: "verify".to_owned(),
                state: "running".to_owned(),
                error: None,
                result: None,
                progress: progress.clone(),
                cancel: cancel.clone(),
            },
        );
    }
    let runs_bg = state.runs.clone();
    let job_bg = path.clone();
    std::thread::spawn(move || {
        let _sleep = SleepGuard::acquire();
        let res = engine::verify_with_progress(&job_bg, 4, Some(&progress), Some(&cancel));
        if let Ok(mut runs) = runs_bg.lock()
            && let Some(run) = runs.get_mut(&job_bg)
        {
            match res {
                Ok(()) => {
                    run.state = "completed".to_owned();
                    run.progress.set_phase("completed");
                    notify_os(
                        "ArchiveFerry",
                        "Verificación SHA-256 completada sin errores.",
                    );
                }
                Err(e) => {
                    let msg = format!("{e:#}");
                    run.state = "error".to_owned();
                    run.error = Some(msg.clone());
                    run.progress.log(format!("Stopped: {msg}"));
                }
            }
        }
    });
    Ok(json!({ "started": true, "job": job }))
}

#[tauri::command]
async fn cmd_conflicts(job: String) -> Result<Value, String> {
    tauri::async_runtime::spawn_blocking(move || {
        engine::list_conflicts(&PathBuf::from(job)).map_err(err_str)
    })
    .await
    .map_err(err_str)?
}

#[tauri::command]
async fn cmd_resolve(job: String, sidecar: i64, media: i64) -> Result<Value, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let path = PathBuf::from(job);
        engine::resolve(&path, sidecar, media).map_err(err_str)?;
        engine::status(&path).map_err(err_str)
    })
    .await
    .map_err(err_str)?
}

#[tauri::command]
async fn cmd_report(job: String, format: String, redact: bool) -> Result<String, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let fmt = match format.as_str() {
            "jsonl" => engine::ReportFormat::Jsonl,
            "sha256" => engine::ReportFormat::Sha256,
            "csv" => engine::ReportFormat::Csv,
            "markdown" => engine::ReportFormat::Markdown,
            "html" => engine::ReportFormat::Html,
            other => return Err(format!("unknown report format {other:?}")),
        };
        let mut buf = Vec::new();
        engine::report_with_options(&PathBuf::from(job), &mut buf, fmt, redact).map_err(err_str)?;
        String::from_utf8(buf).map_err(err_str)
    })
    .await
    .map_err(err_str)?
}

#[tauri::command]
async fn cmd_audit(job: String) -> Result<String, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let mut buf = Vec::new();
        engine::audit(&PathBuf::from(job), &mut buf).map_err(err_str)?;
        String::from_utf8(buf).map_err(err_str)
    })
    .await
    .map_err(err_str)?
}

#[tauri::command]
async fn cmd_dedup(job: String) -> Result<Value, String> {
    tauri::async_runtime::spawn_blocking(move || {
        engine::analyze_duplicates(&PathBuf::from(job), false, 6).map_err(err_str)
    })
    .await
    .map_err(err_str)?
}

#[tauri::command]
async fn cmd_export_albums(job: String, mode: String) -> Result<Value, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let m = match mode.as_str() {
            "manifests" => engine::AlbumExportMode::Manifests,
            "hardlinks" => engine::AlbumExportMode::Hardlinks,
            "copies" => engine::AlbumExportMode::Copies,
            other => return Err(format!("unknown album mode {other:?}")),
        };
        engine::export_albums(&PathBuf::from(job), m).map_err(err_str)
    })
    .await
    .map_err(err_str)?
}

#[tauri::command]
fn cmd_restore_batch(state: tauri::State<'_, DesktopState>, job: String) -> Result<Value, String> {
    let path = PathBuf::from(&job);
    let progress = Arc::new(engine::ProgressTracker::new("restoring-metadata"));
    let cancel = Arc::new(AtomicBool::new(false));
    {
        let mut runs = state.runs.lock().map_err(err_str)?;
        runs.insert(
            path.clone(),
            ActiveRun {
                operation: "restore-batch".to_owned(),
                state: "running".to_owned(),
                error: None,
                result: None,
                progress: progress.clone(),
                cancel: cancel.clone(),
            },
        );
    }
    let runs_bg = state.runs.clone();
    let job_bg = path.clone();
    std::thread::spawn(move || {
        let _sleep = SleepGuard::acquire();
        let res = engine::restore_batch_with_progress(
            &job_bg,
            &[],
            false,
            Some(&progress),
            Some(&cancel),
        );
        if let Ok(mut runs) = runs_bg.lock()
            && let Some(run) = runs.get_mut(&job_bg)
        {
            match res {
                Ok(val) => {
                    run.state = "completed".to_owned();
                    run.result = Some(val);
                    run.progress.set_phase("completed");
                    notify_os("ArchiveFerry", "Restauración de metadatos completada.");
                }
                Err(e) => {
                    let msg = format!("{e:#}");
                    run.state = "error".to_owned();
                    run.error = Some(msg.clone());
                    run.progress.log(format!("Stopped: {msg}"));
                }
            }
        }
    });
    Ok(json!({ "started": true, "job": job }))
}

#[tauri::command(rename_all = "snake_case")]
async fn cmd_push_immich(
    job: String,
    url: String,
    api_key: String,
    create_albums: bool,
) -> Result<Value, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let _sleep = SleepGuard::acquire();
        engine::adapters::immich::push_job_to_immich(
            &PathBuf::from(job),
            &url,
            api_key,
            create_albums,
        )
        .map_err(err_str)
    })
    .await
    .map_err(err_str)?
}

#[tauri::command(rename_all = "snake_case")]
async fn cmd_push_sftp(
    job: String,
    host: String,
    port: u16,
    remote_dir: String,
) -> Result<Value, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let _sleep = SleepGuard::acquire();
        let target =
            engine::adapters::sftp::SftpTarget::new(&host, port, &remote_dir).map_err(err_str)?;
        target.push_job(&PathBuf::from(job)).map_err(err_str)
    })
    .await
    .map_err(err_str)?
}

fn apply_runtime_icon(app: &tauri::App) {
    use tauri::Manager;
    if let Some(icon) = app.default_window_icon().cloned()
        && let Some(window) = app.get_webview_window("main")
    {
        let _ = window.set_icon(icon);
    }
    #[cfg(target_os = "macos")]
    {
        use objc2::{AnyThread, MainThreadMarker};
        use objc2_app_kit::{NSApplication, NSImage};
        use objc2_foundation::NSData;
        let icon_bytes = include_bytes!("../icons/icon.png");
        if let Some(mtm) = MainThreadMarker::new() {
            let data = NSData::with_bytes(icon_bytes);
            if let Some(ns_image) = NSImage::initWithData(NSImage::alloc(), &data) {
                let ns_app = NSApplication::sharedApplication(mtm);
                unsafe {
                    ns_app.setApplicationIconImage(Some(&ns_image));
                }
            }
        }
    }
}

fn main() {
    tauri::Builder::default()
        .manage(DesktopState::default())
        .setup(|app| {
            apply_runtime_icon(app);
            use tauri::Manager;
            if let Some(window) = app.get_webview_window("main") {
                let win_clone = window.clone();
                window.on_window_event(move |event| {
                    if let tauri::WindowEvent::DragDrop(tauri::DragDropEvent::Drop {
                        paths, ..
                    }) = event
                    {
                        let list: Vec<String> = paths
                            .iter()
                            .map(|p| p.to_string_lossy().into_owned())
                            .collect();
                        if let Ok(payload) = serde_json::to_string(&list) {
                            let js = format!(
                                "window.dispatchEvent(new CustomEvent('af-file-drop', {{ detail: {payload} }}));"
                            );
                            let _ = win_clone.eval(&js);
                        }
                    }
                });
            }
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            cmd_defaults,
            cmd_pick_files,
            cmd_pick_folder,
            cmd_open_folder,
            cmd_list_jobs,
            cmd_expand_source,
            cmd_delete_job,
            cmd_doctor,
            cmd_plan,
            cmd_status,
            cmd_migrate,
            cmd_cancel,
            cmd_rebind_destination,
            cmd_verify,
            cmd_conflicts,
            cmd_resolve,
            cmd_report,
            cmd_audit,
            cmd_dedup,
            cmd_export_albums,
            cmd_restore_batch,
            cmd_push_immich,
            cmd_push_sftp
        ])
        .run(tauri::generate_context!())
        .expect("error while running ArchiveFerry Desktop");
}
