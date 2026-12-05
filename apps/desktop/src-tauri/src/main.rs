//! ArchiveFerry Desktop — native Tauri v2 wrapper directly invoking `archiveferry-core`.
//! Shares the bilingual React + TypeScript UI in `apps/web` with `archiveferry-server`.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use archiveferry_core as engine;
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    path::PathBuf,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
};

#[derive(Default)]
struct DesktopState {
    cancels: Mutex<HashMap<PathBuf, Arc<AtomicBool>>>,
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

#[tauri::command]
fn cmd_doctor() -> Value {
    let tool = |bin: &str, arg: &str| {
        std::process::Command::new(bin)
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
}

#[tauri::command]
fn cmd_plan(req: PlanRequest) -> Result<Value, String> {
    let template = match req.template.as_deref().unwrap_or("year-month") {
        "year-month" => engine::LayoutTemplate::YearMonth,
        "year-month-day" => engine::LayoutTemplate::YearMonthDay,
        "original-path" => engine::LayoutTemplate::OriginalPath,
        other => return Err(format!("unknown template {other:?}")),
    };
    let raw_inputs: Vec<PathBuf> = req.inputs.iter().map(PathBuf::from).collect();
    let inputs = if req.source_kind.as_deref() == Some("apple-photos") {
        raw_inputs
            .iter()
            .map(|p| engine::adapters::apple_photos::ApplePhotosAdapter::resolve_media_root(p))
            .collect::<Result<Vec<_>, _>>()
            .map_err(err_str)?
    } else {
        raw_inputs
    };
    let job = PathBuf::from(&req.job);
    let dest = PathBuf::from(&req.destination);
    let prev = req
        .previous_job
        .as_deref()
        .filter(|s| !s.is_empty())
        .map(PathBuf::from);
    engine::plan_with_config(
        &job,
        &dest,
        &inputs,
        &req.account,
        &engine::PlanOptions {
            consolidate_exact: req.consolidate_exact,
            template,
            quarantine_errors: req.quarantine_errors,
            previous_job: prev.as_deref(),
        },
    )
    .map_err(err_str)?;
    let status = engine::status(&job).map_err(err_str)?;
    Ok(json!({ "job": job, "status": status }))
}

#[tauri::command]
fn cmd_status(job: String) -> Result<Value, String> {
    let path = PathBuf::from(&job);
    let status = engine::status(&path).map_err(err_str)?;
    Ok(json!({ "job": path, "status": status }))
}

#[tauri::command]
fn cmd_migrate(
    state: tauri::State<'_, DesktopState>,
    job: String,
    profile: String,
    continue_on_error: bool,
) -> Result<Value, String> {
    let prof = match profile.as_str() {
        "eco" => engine::ExecutionProfile::Eco,
        "balanced" => engine::ExecutionProfile::Balanced,
        "performance" => engine::ExecutionProfile::Performance,
        other => return Err(format!("unknown profile {other:?}")),
    };
    let path = PathBuf::from(&job);
    let cancel = Arc::new(AtomicBool::new(false));
    if let Ok(mut map) = state.cancels.lock() {
        map.insert(path.clone(), cancel.clone());
    }
    let opts = engine::MigrateOptions {
        profile: prof,
        continue_on_error,
        max_bandwidth_mbps: None,
        progress_stderr: false,
        cancel: Some(cancel),
    };
    let res = engine::migrate_with_config(&path, &opts);
    if let Ok(mut map) = state.cancels.lock() {
        map.remove(&path);
    }
    res.map_err(err_str)?;
    Ok(json!({ "started": true }))
}

#[tauri::command]
fn cmd_cancel(state: tauri::State<'_, DesktopState>, job: String) -> Value {
    let path = PathBuf::from(&job);
    let signalled = state
        .cancels
        .lock()
        .ok()
        .and_then(|m| m.get(&path).cloned())
        .map(|f| {
            f.store(true, Ordering::Relaxed);
            true
        })
        .unwrap_or(false);
    json!({ "cancel_requested": signalled })
}

#[tauri::command]
fn cmd_verify(job: String) -> Result<Value, String> {
    let path = PathBuf::from(&job);
    engine::verify_with_workers(&path, 2).map_err(err_str)?;
    let status = engine::status(&path).map_err(err_str)?;
    Ok(json!({ "job": path, "status": status }))
}

#[tauri::command]
fn cmd_conflicts(job: String) -> Result<Value, String> {
    engine::list_conflicts(&PathBuf::from(job)).map_err(err_str)
}

#[tauri::command]
fn cmd_resolve(job: String, sidecar: i64, media: i64) -> Result<Value, String> {
    let path = PathBuf::from(job);
    engine::resolve(&path, sidecar, media).map_err(err_str)?;
    engine::status(&path).map_err(err_str)
}

#[tauri::command]
fn cmd_report(job: String, format: String, redact: bool) -> Result<String, String> {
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
}

#[tauri::command]
fn cmd_audit(job: String) -> Result<String, String> {
    let mut buf = Vec::new();
    engine::audit(&PathBuf::from(job), &mut buf).map_err(err_str)?;
    String::from_utf8(buf).map_err(err_str)
}

#[tauri::command]
fn cmd_dedup(job: String) -> Result<Value, String> {
    engine::analyze_duplicates(&PathBuf::from(job), false, 6).map_err(err_str)
}

#[tauri::command]
fn cmd_export_albums(job: String, mode: String) -> Result<Value, String> {
    let m = match mode.as_str() {
        "manifests" => engine::AlbumExportMode::Manifests,
        "hardlinks" => engine::AlbumExportMode::Hardlinks,
        "copies" => engine::AlbumExportMode::Copies,
        other => return Err(format!("unknown album mode {other:?}")),
    };
    engine::export_albums(&PathBuf::from(job), m).map_err(err_str)
}

#[tauri::command]
fn cmd_restore_batch(job: String) -> Result<Value, String> {
    engine::restore_batch(&PathBuf::from(job), &[], false).map_err(err_str)
}

fn main() {
    tauri::Builder::default()
        .manage(DesktopState::default())
        .invoke_handler(tauri::generate_handler![
            cmd_doctor,
            cmd_plan,
            cmd_status,
            cmd_migrate,
            cmd_cancel,
            cmd_verify,
            cmd_conflicts,
            cmd_resolve,
            cmd_report,
            cmd_audit,
            cmd_dedup,
            cmd_export_albums,
            cmd_restore_batch
        ])
        .run(tauri::generate_context!())
        .expect("error while running ArchiveFerry Desktop");
}
