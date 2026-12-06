//! Authenticated, path-confined local Axum web server over `archiveferry-core`.
//!
//! Security defaults:
//! - Binds strictly to `127.0.0.1:8787` unless `--bind` is explicitly configured.
//! - Requires a bearer token (`ARCHIVEFERRY_WEB_TOKEN` or ephemeral startup token) verified
//!   in constant time for every `/api/*` endpoint.
//! - Requires `X-Requested-With: ArchiveFerry` on mutating POST requests (CSRF protection).
//! - Confines all job, source and destination paths to explicitly allowed root directories.

use anyhow::{Context, Result, bail, ensure};
use archiveferry_core as engine;
use axum::{
    Json, Router,
    extract::{Query, State},
    http::{HeaderMap, StatusCode, header},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use clap::Parser;
use constant_time_eq::constant_time_eq;
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    fs,
    net::SocketAddr,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
};
use tower_http::services::ServeDir;

#[derive(Parser)]
#[command(version, about = "ArchiveFerry local web server")]
struct Args {
    /// Listen address (loopback only by default; never expose to the public Internet without TLS/proxy).
    #[arg(long, default_value = "127.0.0.1:8787")]
    bind: SocketAddr,
    /// Allowed root directories for sources, destinations and state (repeatable).
    #[arg(long, default_value = ".")]
    allow_root: Vec<PathBuf>,
    /// Default directory where local SQLite job folders are stored.
    #[arg(long)]
    state_root: Option<PathBuf>,
    /// Optional built static frontend directory (`apps/web/dist`).
    #[arg(long)]
    static_dir: Option<PathBuf>,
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

#[derive(Clone)]
struct AppState {
    token: String,
    allowed_roots: Vec<PathBuf>,
    state_root: PathBuf,
    runs: Arc<Mutex<HashMap<PathBuf, ActiveRun>>>,
}

impl AppState {
    fn authorize(
        &self,
        headers: &HeaderMap,
        mutating: bool,
    ) -> Result<(), (StatusCode, Json<Value>)> {
        let provided = headers
            .get(header::AUTHORIZATION)
            .and_then(|v| v.to_str().ok())
            .and_then(|s| s.strip_prefix("Bearer "))
            .or_else(|| {
                headers
                    .get("x-archiveferry-token")
                    .and_then(|v| v.to_str().ok())
            });
        let Some(tok) = provided else {
            return Err((
                StatusCode::UNAUTHORIZED,
                Json(json!({"error": "missing authentication token"})),
            ));
        };
        if !constant_time_eq(tok.as_bytes(), self.token.as_bytes()) {
            return Err((
                StatusCode::UNAUTHORIZED,
                Json(json!({"error": "invalid authentication token"})),
            ));
        }
        if mutating {
            let csrf = headers
                .get("x-requested-with")
                .and_then(|v| v.to_str().ok());
            if csrf != Some("ArchiveFerry") {
                return Err((
                    StatusCode::FORBIDDEN,
                    Json(json!({"error": "missing CSRF header X-Requested-With: ArchiveFerry"})),
                ));
            }
        }
        Ok(())
    }

    fn confine_existing(&self, raw: &str) -> Result<PathBuf, (StatusCode, Json<Value>)> {
        let path = PathBuf::from(raw);
        let canon = path.canonicalize().map_err(|e| {
            (
                StatusCode::BAD_REQUEST,
                Json(json!({"error": format!("invalid path {raw:?}: {e}")})),
            )
        })?;
        if self.allowed_roots.iter().any(|r| canon.starts_with(r)) {
            Ok(canon)
        } else {
            Err((
                StatusCode::FORBIDDEN,
                Json(json!({"error": format!("path {raw:?} is outside allowed roots")})),
            ))
        }
    }

    fn confine_new_job(&self, raw: &str) -> Result<PathBuf, (StatusCode, Json<Value>)> {
        let path = PathBuf::from(raw);
        let parent = path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or(&self.state_root);
        let parent_canon = parent.canonicalize().map_err(|e| {
            (
                StatusCode::BAD_REQUEST,
                Json(json!({"error": format!("invalid job parent: {e}")})),
            )
        })?;
        if !self
            .allowed_roots
            .iter()
            .any(|r| parent_canon.starts_with(r))
        {
            return Err((
                StatusCode::FORBIDDEN,
                Json(json!({"error": "job parent directory is outside allowed roots"})),
            ));
        }
        let name = path
            .file_name()
            .and_then(|n| n.to_str())
            .filter(|n| !n.is_empty() && !n.contains(['/', '\\', '\0']) && *n != "." && *n != "..")
            .ok_or_else(|| {
                (
                    StatusCode::BAD_REQUEST,
                    Json(json!({"error": "invalid job directory name"})),
                )
            })?;
        Ok(parent_canon.join(name))
    }
}

fn api_err(err: anyhow::Error) -> (StatusCode, Json<Value>) {
    (
        StatusCode::BAD_REQUEST,
        Json(json!({"error": format!("{err:#}")})),
    )
}

async fn health() -> Json<Value> {
    Json(json!({
        "status": "ok",
        "version": env!("CARGO_PKG_VERSION")
    }))
}

async fn doctor(State(state): State<AppState>, headers: HeaderMap) -> Response {
    if let Err(e) = state.authorize(&headers, false) {
        return e.into_response();
    }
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
    Json(json!({
        "version": env!("CARGO_PKG_VERSION"),
        "os": std::env::consts::OS,
        "arch": std::env::consts::ARCH,
        "allowed_roots": state.allowed_roots,
        "state_root": state.state_root,
        "exiftool_optional": tool("exiftool", "-ver"),
        "ffprobe_optional": tool("ffprobe", "-version"),
        "ffmpeg_optional": tool("ffmpeg", "-version")
    }))
    .into_response()
}

async fn list_jobs(State(state): State<AppState>, headers: HeaderMap) -> Response {
    if let Err(e) = state.authorize(&headers, false) {
        return e.into_response();
    }
    let mut jobs = Vec::new();
    if let Ok(entries) = fs::read_dir(&state.state_root) {
        for entry in entries.flatten() {
            let p = entry.path();
            if p.join("inventory.sqlite").is_file()
                && let Ok(st) = engine::status(&p)
            {
                let active = state
                    .runs
                    .lock()
                    .ok()
                    .and_then(|m| m.get(&p).map(ActiveRun::to_json));
                jobs.push(json!({
                    "job": p,
                    "status": st,
                    "active_task": active
                }));
            }
        }
    }
    Json(json!({ "jobs": jobs })).into_response()
}

#[derive(Deserialize)]
struct JobQuery {
    job: String,
}

async fn get_status(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(q): Query<JobQuery>,
) -> Response {
    if let Err(e) = state.authorize(&headers, false) {
        return e.into_response();
    }
    let job = match state
        .confine_existing(&q.job)
        .or_else(|_| state.confine_new_job(&q.job))
    {
        Ok(p) => p,
        Err(e) => return e.into_response(),
    };
    let active = state
        .runs
        .lock()
        .ok()
        .and_then(|m| m.get(&job).map(ActiveRun::to_json));
    let status = engine::status(&job).ok();
    if status.is_none() && active.is_none() {
        return api_err(anyhow::anyhow!("job not found")).into_response();
    }
    Json(json!({"job": job, "status": status, "active_task": active})).into_response()
}

#[derive(Deserialize)]
struct PlanBody {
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

async fn post_plan(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(body): Json<PlanBody>,
) -> Response {
    if let Err(e) = state.authorize(&headers, true) {
        return e.into_response();
    }
    let job = {
        let requested = if body.job.trim().is_empty() {
            let secs = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_secs())
                .unwrap_or(0);
            state
                .state_root
                .join(format!("migracion-{secs}"))
                .to_string_lossy()
                .into_owned()
        } else {
            body.job.clone()
        };
        let mut candidate = match state.confine_new_job(&requested) {
            Ok(p) => p,
            Err(e) => return e.into_response(),
        };
        if candidate.exists() {
            let secs = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_secs())
                .unwrap_or(0);
            candidate = state.state_root.join(format!("migracion-{secs}"));
        }
        candidate
    };
    let dest = match state.confine_existing(&body.destination) {
        Ok(p) => p,
        Err(e) => return e.into_response(),
    };
    let mut inputs = Vec::with_capacity(body.inputs.len());
    for raw in &body.inputs {
        match state.confine_existing(raw) {
            Ok(p) => inputs.push(p),
            Err(e) => return e.into_response(),
        }
    }
    let prev = match body.previous_job.as_deref() {
        Some(p) if !p.is_empty() => match state.confine_existing(p) {
            Ok(path) => Some(path),
            Err(e) => return e.into_response(),
        },
        _ => None,
    };
    let template = match body.template.as_deref().unwrap_or("year-month") {
        "year-month" => engine::LayoutTemplate::YearMonth,
        "year-month-day" => engine::LayoutTemplate::YearMonthDay,
        "original-path" => engine::LayoutTemplate::OriginalPath,
        other => {
            return (
                StatusCode::BAD_REQUEST,
                Json(json!({"error": format!("unknown template {other:?}")})),
            )
                .into_response();
        }
    };

    let progress = Arc::new(engine::ProgressTracker::new("starting"));
    let cancel = Arc::new(AtomicBool::new(false));
    {
        let mut runs = state.runs.lock().unwrap();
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

    let state_bg = state.clone();
    let job_bg = job.clone();
    tokio::task::spawn_blocking(move || {
        let outcome = (|| -> Result<()> {
            let final_inputs = if body.source_kind.as_deref() == Some("apple-photos") {
                inputs
                    .iter()
                    .map(|p| {
                        engine::adapters::apple_photos::ApplePhotosAdapter::resolve_media_root(p)
                    })
                    .collect::<Result<Vec<_>>>()?
            } else {
                inputs
            };
            engine::plan_with_config(
                &job_bg,
                &dest,
                &final_inputs,
                &body.account,
                &engine::PlanOptions {
                    consolidate_exact: body.consolidate_exact,
                    template,
                    quarantine_errors: body.quarantine_errors,
                    previous_job: prev.as_deref(),
                    progress: Some(progress.clone()),
                    cancel: Some(cancel),
                },
            )
        })();
        if let Ok(mut runs) = state_bg.runs.lock()
            && let Some(run) = runs.get_mut(&job_bg)
        {
            match outcome {
                Ok(()) => {
                    run.state = "completed".to_owned();
                    run.progress.set_phase("completed");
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

    (
        StatusCode::ACCEPTED,
        Json(json!({ "job": job, "started": true })),
    )
        .into_response()
}

#[derive(Deserialize)]
struct MigrateBody {
    job: String,
    #[serde(default)]
    profile: Option<String>,
    #[serde(default)]
    continue_on_error: bool,
    #[serde(default)]
    max_bandwidth_mbps: Option<u64>,
    #[serde(default)]
    fast_preflight: Option<bool>,
}

async fn post_migrate(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(body): Json<MigrateBody>,
) -> Response {
    if let Err(e) = state.authorize(&headers, true) {
        return e.into_response();
    }
    let job = match state.confine_existing(&body.job) {
        Ok(p) => p,
        Err(e) => return e.into_response(),
    };
    let profile = match body.profile.as_deref().unwrap_or("balanced") {
        "eco" => engine::ExecutionProfile::Eco,
        "balanced" => engine::ExecutionProfile::Balanced,
        "performance" => engine::ExecutionProfile::Performance,
        other => {
            return (
                StatusCode::BAD_REQUEST,
                Json(json!({"error": format!("unknown profile {other:?}")})),
            )
                .into_response();
        }
    };
    let progress = Arc::new(engine::ProgressTracker::new("preflight-check"));
    let cancel = Arc::new(AtomicBool::new(false));
    {
        let mut runs = state.runs.lock().unwrap();
        runs.insert(
            job.clone(),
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

    let state_bg = state.clone();
    let job_bg = job.clone();
    tokio::task::spawn_blocking(move || {
        let opts = engine::MigrateOptions {
            profile,
            continue_on_error: body.continue_on_error,
            max_bandwidth_mbps: body.max_bandwidth_mbps.filter(|&v| v > 0),
            progress_stderr: false,
            fast_preflight: body.fast_preflight.unwrap_or(true),
            cancel: Some(cancel),
            progress: Some(progress.clone()),
        };
        let outcome = engine::migrate_with_config(&job_bg, &opts);
        if let Ok(mut runs) = state_bg.runs.lock()
            && let Some(run) = runs.get_mut(&job_bg)
        {
            match outcome {
                Ok(()) => {
                    run.state = "completed".to_owned();
                    run.progress.set_phase("completed");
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

    (
        StatusCode::ACCEPTED,
        Json(json!({"job": job, "started": true})),
    )
        .into_response()
}

#[derive(Deserialize)]
struct JobBody {
    job: String,
}

async fn post_cancel(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(body): Json<JobBody>,
) -> Response {
    if let Err(e) = state.authorize(&headers, true) {
        return e.into_response();
    }
    let job = match state
        .confine_existing(&body.job)
        .or_else(|_| state.confine_new_job(&body.job))
    {
        Ok(p) => p,
        Err(e) => return e.into_response(),
    };
    let signalled = state
        .runs
        .lock()
        .ok()
        .and_then(|m| {
            m.get(&job).map(|run| {
                run.cancel.store(true, Ordering::Relaxed);
                run.progress.log("Cancellation requested by user...");
                true
            })
        })
        .unwrap_or(false);
    Json(json!({"job": job, "cancel_requested": signalled})).into_response()
}

async fn post_rebind(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(body): Json<JobBody>,
) -> Response {
    if let Err(e) = state.authorize(&headers, true) {
        return e.into_response();
    }
    let job = match state.confine_existing(&body.job) {
        Ok(p) => p,
        Err(e) => return e.into_response(),
    };
    let res = tokio::task::spawn_blocking(move || -> Result<Value> {
        let status = engine::rebind_destination(&job)?;
        Ok(json!({"job": job, "status": status}))
    })
    .await;
    match res {
        Ok(Ok(v)) => Json(v).into_response(),
        Ok(Err(e)) => api_err(e).into_response(),
        Err(e) => api_err(e.into()).into_response(),
    }
}

async fn post_verify(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(body): Json<JobBody>,
) -> Response {
    if let Err(e) = state.authorize(&headers, true) {
        return e.into_response();
    }
    let job = match state.confine_existing(&body.job) {
        Ok(p) => p,
        Err(e) => return e.into_response(),
    };
    let progress = Arc::new(engine::ProgressTracker::new("verifying"));
    let cancel = Arc::new(AtomicBool::new(false));
    {
        let mut runs = state.runs.lock().unwrap();
        runs.insert(
            job.clone(),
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
    let state_bg = state.clone();
    let job_bg = job.clone();
    tokio::task::spawn_blocking(move || {
        let outcome = engine::verify_with_progress(&job_bg, 4, Some(&progress), Some(&cancel));
        if let Ok(mut runs) = state_bg.runs.lock()
            && let Some(run) = runs.get_mut(&job_bg)
        {
            match outcome {
                Ok(()) => {
                    run.state = "completed".to_owned();
                    run.progress.set_phase("completed");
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
    (
        StatusCode::ACCEPTED,
        Json(json!({"job": job, "started": true})),
    )
        .into_response()
}

async fn get_conflicts(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(q): Query<JobQuery>,
) -> Response {
    if let Err(e) = state.authorize(&headers, false) {
        return e.into_response();
    }
    let job = match state.confine_existing(&q.job) {
        Ok(p) => p,
        Err(e) => return e.into_response(),
    };
    match engine::list_conflicts(&job) {
        Ok(v) => Json(v).into_response(),
        Err(e) => api_err(e).into_response(),
    }
}

#[derive(Deserialize)]
struct ResolveBody {
    job: String,
    sidecar: i64,
    media: i64,
}

async fn post_resolve(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(body): Json<ResolveBody>,
) -> Response {
    if let Err(e) = state.authorize(&headers, true) {
        return e.into_response();
    }
    let job = match state.confine_existing(&body.job) {
        Ok(p) => p,
        Err(e) => return e.into_response(),
    };
    match engine::resolve(&job, body.sidecar, body.media).and_then(|_| engine::status(&job)) {
        Ok(st) => Json(json!({"status": st})).into_response(),
        Err(e) => api_err(e).into_response(),
    }
}

#[derive(Deserialize)]
struct ReportQuery {
    job: String,
    #[serde(default)]
    format: Option<String>,
    #[serde(default)]
    redact: bool,
}

async fn get_report(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(q): Query<ReportQuery>,
) -> Response {
    if let Err(e) = state.authorize(&headers, false) {
        return e.into_response();
    }
    let job = match state.confine_existing(&q.job) {
        Ok(p) => p,
        Err(e) => return e.into_response(),
    };
    let (fmt, mime) = match q.format.as_deref().unwrap_or("jsonl") {
        "jsonl" => (engine::ReportFormat::Jsonl, "application/x-ndjson"),
        "sha256" => (engine::ReportFormat::Sha256, "text/plain; charset=utf-8"),
        "csv" => (engine::ReportFormat::Csv, "text/csv; charset=utf-8"),
        "markdown" => (
            engine::ReportFormat::Markdown,
            "text/markdown; charset=utf-8",
        ),
        "html" => (engine::ReportFormat::Html, "text/html; charset=utf-8"),
        other => {
            return (
                StatusCode::BAD_REQUEST,
                Json(json!({"error": format!("unknown report format {other:?}")})),
            )
                .into_response();
        }
    };
    let mut buf = Vec::new();
    match engine::report_with_options(&job, &mut buf, fmt, q.redact) {
        Ok(()) => ([(header::CONTENT_TYPE, mime)], buf).into_response(),
        Err(e) => api_err(e).into_response(),
    }
}

async fn get_audit(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(q): Query<JobQuery>,
) -> Response {
    if let Err(e) = state.authorize(&headers, false) {
        return e.into_response();
    }
    let job = match state.confine_existing(&q.job) {
        Ok(p) => p,
        Err(e) => return e.into_response(),
    };
    let mut buf = Vec::new();
    match engine::audit(&job, &mut buf) {
        Ok(()) => ([(header::CONTENT_TYPE, "application/x-ndjson")], buf).into_response(),
        Err(e) => api_err(e).into_response(),
    }
}

async fn get_dedup(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(q): Query<JobQuery>,
) -> Response {
    if let Err(e) = state.authorize(&headers, false) {
        return e.into_response();
    }
    let job = match state.confine_existing(&q.job) {
        Ok(p) => p,
        Err(e) => return e.into_response(),
    };
    let res = tokio::task::spawn_blocking(move || engine::analyze_duplicates(&job, false, 6)).await;
    match res {
        Ok(Ok(v)) => Json(v).into_response(),
        Ok(Err(e)) => api_err(e).into_response(),
        Err(e) => api_err(e.into()).into_response(),
    }
}

#[derive(Deserialize)]
struct AlbumsBody {
    job: String,
    #[serde(default)]
    mode: Option<String>,
}

async fn post_export_albums(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(body): Json<AlbumsBody>,
) -> Response {
    if let Err(e) = state.authorize(&headers, true) {
        return e.into_response();
    }
    let job = match state.confine_existing(&body.job) {
        Ok(p) => p,
        Err(e) => return e.into_response(),
    };
    let mode = match body.mode.as_deref().unwrap_or("manifests") {
        "manifests" => engine::AlbumExportMode::Manifests,
        "hardlinks" => engine::AlbumExportMode::Hardlinks,
        "copies" => engine::AlbumExportMode::Copies,
        other => {
            return (
                StatusCode::BAD_REQUEST,
                Json(json!({"error": format!("unknown album mode {other:?}")})),
            )
                .into_response();
        }
    };
    let res = tokio::task::spawn_blocking(move || engine::export_albums(&job, mode)).await;
    match res {
        Ok(Ok(v)) => Json(v).into_response(),
        Ok(Err(e)) => api_err(e).into_response(),
        Err(e) => api_err(e.into()).into_response(),
    }
}

async fn post_restore_batch(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(body): Json<JobBody>,
) -> Response {
    if let Err(e) = state.authorize(&headers, true) {
        return e.into_response();
    }
    let job = match state.confine_existing(&body.job) {
        Ok(p) => p,
        Err(e) => return e.into_response(),
    };
    let progress = Arc::new(engine::ProgressTracker::new("restoring-metadata"));
    let cancel = Arc::new(AtomicBool::new(false));
    {
        let mut runs = state.runs.lock().unwrap();
        runs.insert(
            job.clone(),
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
    let state_bg = state.clone();
    let job_bg = job.clone();
    tokio::task::spawn_blocking(move || {
        let outcome = engine::restore_batch_with_progress(
            &job_bg,
            &[],
            false,
            Some(&progress),
            Some(&cancel),
        );
        if let Ok(mut runs) = state_bg.runs.lock()
            && let Some(run) = runs.get_mut(&job_bg)
        {
            match outcome {
                Ok(val) => {
                    run.state = "completed".to_owned();
                    run.result = Some(val);
                    run.progress.set_phase("completed");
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
    (
        StatusCode::ACCEPTED,
        Json(json!({"job": job, "started": true})),
    )
        .into_response()
}

#[derive(Deserialize)]
struct ImmichBody {
    job: String,
    url: String,
    api_key: String,
    #[serde(default)]
    create_albums: bool,
}

async fn post_push_immich(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(body): Json<ImmichBody>,
) -> Response {
    if let Err(e) = state.authorize(&headers, true) {
        return e.into_response();
    }
    let job = match state.confine_existing(&body.job) {
        Ok(p) => p,
        Err(e) => return e.into_response(),
    };
    let res = tokio::task::spawn_blocking(move || {
        engine::adapters::immich::push_job_to_immich(
            &job,
            &body.url,
            body.api_key,
            body.create_albums,
        )
    })
    .await;
    match res {
        Ok(Ok(v)) => Json(v).into_response(),
        Ok(Err(e)) => api_err(e).into_response(),
        Err(e) => api_err(e.into()).into_response(),
    }
}

#[derive(Deserialize)]
struct SftpBody {
    job: String,
    host: String,
    #[serde(default = "default_sftp_port")]
    port: u16,
    remote_dir: String,
}

fn default_sftp_port() -> u16 {
    22
}

async fn post_push_sftp(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(body): Json<SftpBody>,
) -> Response {
    if let Err(e) = state.authorize(&headers, true) {
        return e.into_response();
    }
    let job = match state.confine_existing(&body.job) {
        Ok(p) => p,
        Err(e) => return e.into_response(),
    };
    let res = tokio::task::spawn_blocking(move || {
        let target =
            engine::adapters::sftp::SftpTarget::new(&body.host, body.port, &body.remote_dir)?;
        target.push_job(&job)
    })
    .await;
    match res {
        Ok(Ok(v)) => Json(v).into_response(),
        Ok(Err(e)) => api_err(e).into_response(),
        Err(e) => api_err(e.into()).into_response(),
    }
}

fn generate_ephemeral_token() -> Result<String> {
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes).map_err(|e| anyhow::anyhow!("CSPRNG failure: {e}"))?;
    Ok(bytes.iter().map(|b| format!("{b:02x}")).collect())
}

async fn get_defaults(State(state): State<AppState>, headers: HeaderMap) -> Response {
    if let Err(e) = state.authorize(&headers, false) {
        return e.into_response();
    }
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let roots: Vec<Value> = state
        .allowed_roots
        .iter()
        .map(|r| {
            json!({
                "name": r.file_name().and_then(|n| n.to_str()).unwrap_or("root"),
                "path": r.to_string_lossy()
            })
        })
        .collect();
    Json(json!({
        "state_root": state.state_root.to_string_lossy(),
        "suggested_job": state.state_root.join(format!("migracion-{secs}")).to_string_lossy(),
        "mounted_volumes": roots
    }))
    .into_response()
}

#[derive(Deserialize)]
struct BrowseQuery {
    #[serde(default)]
    path: Option<String>,
}

async fn get_browse(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(q): Query<BrowseQuery>,
) -> Response {
    if let Err(e) = state.authorize(&headers, false) {
        return e.into_response();
    }
    let dir = match q.path.as_deref() {
        Some(p) if !p.trim().is_empty() => match state.confine_existing(p) {
            Ok(d) => d,
            Err(e) => return e.into_response(),
        },
        _ => state.allowed_roots[0].clone(),
    };
    let mut entries = Vec::new();
    if let Ok(rd) = fs::read_dir(&dir) {
        for item in rd.flatten() {
            let p = item.path();
            let Ok(meta) = fs::symlink_metadata(&p) else {
                continue;
            };
            if meta.is_symlink() {
                continue;
            }
            let name = item.file_name().to_string_lossy().into_owned();
            if name.starts_with('.') {
                continue;
            }
            entries.push(json!({
                "name": name,
                "path": p.to_string_lossy(),
                "is_dir": meta.is_dir(),
                "bytes": if meta.is_file() { meta.len() } else { 0 }
            }));
        }
    }
    entries.sort_by(|a, b| {
        let ad = a["is_dir"].as_bool().unwrap_or(false);
        let bd = b["is_dir"].as_bool().unwrap_or(false);
        bd.cmp(&ad).then_with(|| {
            a["name"]
                .as_str()
                .unwrap_or("")
                .cmp(b["name"].as_str().unwrap_or(""))
        })
    });
    let parent = dir
        .parent()
        .filter(|p| state.allowed_roots.iter().any(|r| p.starts_with(r)))
        .map(|p| p.to_string_lossy().into_owned());
    Json(json!({
        "current": dir.to_string_lossy(),
        "parent": parent,
        "entries": entries
    }))
    .into_response()
}

#[derive(Deserialize)]
struct PathBody {
    path: String,
}

async fn post_expand_source(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(body): Json<PathBody>,
) -> Response {
    if let Err(e) = state.authorize(&headers, true) {
        return e.into_response();
    }
    let path = match state.confine_existing(&body.path) {
        Ok(p) => p,
        Err(e) => return e.into_response(),
    };
    if let Some(archives) = engine::expand_archive_directory(&path) {
        let paths: Vec<String> = archives
            .into_iter()
            .map(|a| a.to_string_lossy().into_owned())
            .collect();
        Json(json!({ "expanded": true, "paths": paths })).into_response()
    } else {
        Json(json!({ "expanded": false, "paths": [path.to_string_lossy()] })).into_response()
    }
}

async fn post_delete_job(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(body): Json<JobBody>,
) -> Response {
    if let Err(e) = state.authorize(&headers, true) {
        return e.into_response();
    }
    let job = match state.confine_existing(&body.job) {
        Ok(p) => p,
        Err(e) => return e.into_response(),
    };
    if let Ok(m) = state.runs.lock()
        && let Some(run) = m.get(&job)
        && run.state == "running"
    {
        return (
            StatusCode::CONFLICT,
            Json(json!({"error": "job is currently running; pause or cancel it first"})),
        )
            .into_response();
    }
    match engine::delete_job_state(&state.state_root, &job) {
        Ok(()) => {
            if let Ok(mut m) = state.runs.lock() {
                m.remove(&job);
            }
            Json(json!({ "deleted": true, "job": job })).into_response()
        }
        Err(e) => api_err(e).into_response(),
    }
}

fn build_router(state: AppState, static_dir: Option<&Path>) -> Router {
    let api = Router::new()
        .route("/health", get(health))
        .route("/api/defaults", get(get_defaults))
        .route("/api/browse", get(get_browse))
        .route("/api/expand-source", post(post_expand_source))
        .route("/api/delete-job", post(post_delete_job))
        .route("/api/doctor", get(doctor))
        .route("/api/jobs", get(list_jobs))
        .route("/api/status", get(get_status))
        .route("/api/plan", post(post_plan))
        .route("/api/migrate", post(post_migrate))
        .route("/api/cancel", post(post_cancel))
        .route("/api/rebind", post(post_rebind))
        .route("/api/verify", post(post_verify))
        .route("/api/conflicts", get(get_conflicts))
        .route("/api/resolve", post(post_resolve))
        .route("/api/report", get(get_report))
        .route("/api/audit", get(get_audit))
        .route("/api/dedup", get(get_dedup))
        .route("/api/export-albums", post(post_export_albums))
        .route("/api/restore-batch", post(post_restore_batch))
        .route("/api/push-immich", post(post_push_immich))
        .route("/api/push-sftp", post(post_push_sftp))
        .with_state(state);

    if let Some(dir) = static_dir {
        api.fallback_service(ServeDir::new(dir))
    } else {
        api
    }
}

#[tokio::main]
async fn main() -> Result<()> {
    let args = Args::parse();
    ensure!(
        !args.allow_root.is_empty(),
        "provide at least one --allow-root directory"
    );
    let allowed_roots: Vec<PathBuf> = args
        .allow_root
        .iter()
        .map(|p| {
            p.canonicalize()
                .with_context(|| format!("invalid --allow-root {}", p.display()))
        })
        .collect::<Result<Vec<_>>>()?;

    let state_root = match args.state_root {
        Some(p) => p.canonicalize().context("invalid --state-root")?,
        None => allowed_roots[0].clone(),
    };
    if !allowed_roots.iter().any(|r| state_root.starts_with(r)) {
        bail!("--state-root must reside inside one of --allow-root");
    }

    let token = match std::env::var("ARCHIVEFERRY_WEB_TOKEN") {
        Ok(t) if t.trim().len() >= 16 => t.trim().to_owned(),
        Ok(_) => bail!("ARCHIVEFERRY_WEB_TOKEN must be at least 16 characters"),
        Err(_) => {
            let t = generate_ephemeral_token()?;
            eprintln!(
                "ArchiveFerry Web started with ephemeral local token (set ARCHIVEFERRY_WEB_TOKEN to configure):"
            );
            eprintln!("  Token: {t}");
            t
        }
    };

    let state = AppState {
        token,
        allowed_roots,
        state_root,
        runs: Arc::new(Mutex::new(HashMap::new())),
    };
    let app = build_router(state, args.static_dir.as_deref());
    let listener = tokio::net::TcpListener::bind(args.bind).await?;
    eprintln!("ArchiveFerry Web listening on http://{}", args.bind);
    axum::serve(listener, app)
        .with_graceful_shutdown(async {
            let _ = tokio::signal::ctrl_c().await;
        })
        .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn path_confinement_rejects_escape_outside_allowed_roots() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let allowed = temp.path().join("allowed");
        let outside = temp.path().join("outside");
        fs::create_dir_all(&allowed)?;
        fs::create_dir_all(&outside)?;
        let allowed_canon = allowed.canonicalize()?;
        let state = AppState {
            token: "a".repeat(32),
            allowed_roots: vec![allowed_canon.clone()],
            state_root: allowed_canon.clone(),
            runs: Arc::new(Mutex::new(HashMap::new())),
        };
        assert!(state.confine_existing(allowed.to_str().unwrap()).is_ok());
        assert!(state.confine_existing(outside.to_str().unwrap()).is_err());
        assert!(
            state
                .confine_new_job(outside.join("job").to_str().unwrap())
                .is_err()
        );
        assert!(
            state
                .confine_new_job(allowed.join("job1").to_str().unwrap())
                .is_ok()
        );
        Ok(())
    }

    #[test]
    fn authorization_enforces_token_and_csrf_header() {
        let state = AppState {
            token: "b".repeat(32),
            allowed_roots: vec![],
            state_root: PathBuf::new(),
            runs: Arc::new(Mutex::new(HashMap::new())),
        };
        let empty = HeaderMap::new();
        assert!(state.authorize(&empty, false).is_err());

        let mut ok_get = HeaderMap::new();
        ok_get.insert(
            header::AUTHORIZATION,
            format!("Bearer {}", "b".repeat(32)).parse().unwrap(),
        );
        assert!(state.authorize(&ok_get, false).is_ok());
        assert!(state.authorize(&ok_get, true).is_err());

        ok_get.insert("x-requested-with", "ArchiveFerry".parse().unwrap());
        assert!(state.authorize(&ok_get, true).is_ok());
    }
}
