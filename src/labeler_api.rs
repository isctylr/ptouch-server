use crate::config::Config;
use crate::preview;
use crate::printer::{format_mm, resolved_colors, HardwareStatus, PrinterService};
use crate::state::{
    ink_color_hex, tape_color_hex, JobStatus, PrintLogEntry, SavedLabelEntry, StagedJob, StateStore,
    TapePreset, TapeProfile,
};
use axum::{
    body::Body,
    extract::{Path as AxumPath, Query, State},
    http::{header, Method, StatusCode},
    response::{IntoResponse, Response},
    Json,
};
use base64::Engine;
use chrono::Utc;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::PathBuf;

#[derive(Clone)]
pub struct AppState {
    pub config: Config,
    pub store: StateStore,
    pub printer: PrinterService,
}

#[derive(Debug, Deserialize)]
pub struct ApiPhpQuery {
    pub action: Option<String>,
    pub file: Option<String>,
}

#[derive(Debug, Deserialize)]
struct LabelerPrintRequest {
    png: String,
    #[serde(default = "default_copies")]
    copies: u32,
    #[serde(default)]
    chain: bool,
    #[serde(default)]
    precut: bool,
}

fn default_copies() -> u32 {
    1
}

#[derive(Debug, Deserialize)]
struct LabelSaveRequest {
    name: String,
    label: Option<Value>,
}

#[derive(Debug, Deserialize)]
struct LabelDeleteRequest {
    name: String,
}

#[derive(Debug, Serialize)]
pub struct TapeView {
    #[serde(flatten)]
    pub profile: TapeProfile,
    pub effective_width_mm: f32,
}

#[derive(Debug, Deserialize)]
pub struct UpdateTapeRequest {
    pub width_mm: f32,
    #[serde(default = "default_true")]
    pub use_hardware_width: bool,
    pub bg_color: Option<String>,
    pub bg_name: String,
    pub fg_color: Option<String>,
    pub fg_name: String,
    pub media_type: Option<String>,
    pub sku: Option<String>,
    pub name: Option<String>,
    #[serde(default)]
    pub save_as_preset: bool,
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Deserialize)]
pub struct CreatePresetRequest {
    pub name: String,
    pub sku: Option<String>,
    pub width_mm: f32,
    pub bg_color: Option<String>,
    pub bg_name: String,
    pub fg_color: Option<String>,
    pub fg_name: String,
    pub media_type: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct UpdateSettingsRequest {
    pub require_web_approval: bool,
}

pub async fn health_route() -> impl IntoResponse {
    Json(json!({ "ok": true, "version": env!("CARGO_PKG_VERSION") }))
}

pub async fn api_php_handler(
    State(app): State<AppState>,
    method: Method,
    Query(query): Query<ApiPhpQuery>,
    body: String,
) -> Response {
    let action = query.action.as_deref().unwrap_or("");
    match action {
        "health" => {
            if !matches!(method, Method::GET | Method::HEAD) {
                return method_not_allowed("GET");
            }
            Json(json!({ "ok": true, "version": "1.0.0" })).into_response()
        }
        "status" => {
            if !matches!(method, Method::GET | Method::HEAD) {
                return method_not_allowed("GET");
            }
            let st = app.store.read().await;
            let hw = app.printer.query_status(&st.active_tape).await;
            let ptouch_ver = app.printer.ptouch_version().await;
            let printer_obj = build_labeler_printer_json(&hw, &st.active_tape);
            Json(json!({
                "app_version": env!("CARGO_PKG_VERSION"),
                "driver": "ptouch",
                "ptouch_version": ptouch_ver,
                "driver_version": ptouch_ver,
                "features": {
                    "copies": true,
                    "chain": true,
                    "precut": true,
                    "serial": false,
                    "feed": false,
                    "halfcut": false,
                    "cut_every": false,
                    "hires": false
                },
                "max_copies": 50,
                "icon_api": "https://api.iconify.design",
                "password": false,
                "shared_labels": true,
                "printer": printer_obj,
                "agent": null,
                "printer_id": "pt2430pc",
                "printer_name": "Brother PT-2430PC",
                "printers": [{ "id": "pt2430pc", "name": "Brother PT-2430PC", "kind": "ptouch" }]
            }))
            .into_response()
        }
        "overview" => {
            if !matches!(method, Method::GET | Method::HEAD) {
                return method_not_allowed("GET");
            }
            let st = app.store.read().await;
            let hw = app.printer.query_status(&st.active_tape).await;
            let printer_obj = build_labeler_printer_json(&hw, &st.active_tape);
            Json(json!({
                "printers": [{
                    "id": "pt2430pc",
                    "name": "Brother PT-2430PC",
                    "driver": "ptouch",
                    "agent": false,
                    "printer": printer_obj
                }]
            }))
            .into_response()
        }
        "printers" => {
            if !matches!(method, Method::GET | Method::HEAD) {
                return method_not_allowed("GET");
            }
            Json(json!({ "supported": false, "printers": [] })).into_response()
        }
        "fonts" => {
            if !matches!(method, Method::GET | Method::HEAD) {
                return method_not_allowed("GET");
            }
            let fonts = scan_fonts(&app.config.resolved_fonts_dir());
            Json(json!({ "fonts": fonts })).into_response()
        }
        "font" => {
            if !matches!(method, Method::GET | Method::HEAD) {
                return method_not_allowed("GET");
            }
            let file_name = query.file.as_deref().unwrap_or("");
            serve_font(&app.config.resolved_fonts_dir(), file_name)
        }
        "log" => {
            if !matches!(method, Method::GET | Method::HEAD) {
                return method_not_allowed("GET");
            }
            let st = app.store.read().await;
            let entries: Vec<Value> = st
                .print_log
                .iter()
                .rev()
                .map(|e| {
                    json!({
                        "time": e.time.to_rfc3339(),
                        "args": e.args,
                        "code": e.code,
                        "output": e.output,
                        "ms": e.ms,
                        "source": e.source
                    })
                })
                .collect();
            Json(json!({ "enabled": true, "entries": entries })).into_response()
        }
        "labels" => {
            if !matches!(method, Method::GET | Method::HEAD) {
                return method_not_allowed("GET");
            }
            let st = app.store.read().await;
            Json(json!({ "enabled": true, "labels": st.saved_labels })).into_response()
        }
        "label-save" => {
            if method != Method::POST {
                return method_not_allowed("POST");
            }
            let Ok(req) = serde_json::from_str::<LabelSaveRequest>(&body) else {
                return json_error(StatusCode::BAD_REQUEST, "expected {\"name\": \"...\", \"label\": {...}}");
            };
            let name = req.name.trim().to_string();
            if name.is_empty() || name.len() > 80 {
                return json_error(StatusCode::UNPROCESSABLE_ENTITY, "label name must be 1..80 characters");
            }
            let Some(label) = req.label else {
                return json_error(StatusCode::UNPROCESSABLE_ENTITY, "missing label payload");
            };
            if let Err(err) = app
                .store
                .mutate(|s| {
                    s.saved_labels.insert(
                        name,
                        SavedLabelEntry {
                            label,
                            updated: Utc::now(),
                        },
                    );
                })
                .await
            {
                return json_error(StatusCode::INTERNAL_SERVER_ERROR, &err.to_string());
            }
            Json(json!({ "ok": true })).into_response()
        }
        "label-delete" => {
            if method != Method::POST {
                return method_not_allowed("POST");
            }
            let Ok(req) = serde_json::from_str::<LabelDeleteRequest>(&body) else {
                return json_error(StatusCode::BAD_REQUEST, "expected {\"name\": \"...\"}");
            };
            let _ = app
                .store
                .mutate(|s| {
                    s.saved_labels.remove(req.name.trim());
                })
                .await;
            Json(json!({ "ok": true })).into_response()
        }
        "setup" => {
            if !matches!(method, Method::GET | Method::HEAD) {
                return method_not_allowed("GET");
            }
            Json(json!({ "password": false, "writable": false, "version": "1.0.0", "hosts": [] }))
                .into_response()
        }
        "print" => {
            if method != Method::POST {
                return method_not_allowed("POST");
            }
            handle_labeler_print(&app, &body).await
        }
        _ => json_error(StatusCode::NOT_FOUND, "unknown action"),
    }
}

async fn handle_labeler_print(app: &AppState, body: &str) -> Response {
    let Ok(req) = serde_json::from_str::<LabelerPrintRequest>(body) else {
        return json_error(StatusCode::BAD_REQUEST, "expected {\"png\": \"<base64>\"}");
    };
    let b64 = req
        .png
        .trim()
        .strip_prefix("data:image/png;base64,")
        .unwrap_or(req.png.trim());
    let Ok(png_bytes) = base64::engine::general_purpose::STANDARD.decode(b64) else {
        return json_error(StatusCode::BAD_REQUEST, "png is not valid base64");
    };
    if png_bytes.is_empty() {
        return json_error(StatusCode::BAD_REQUEST, "png is empty");
    }
    let copies = req.copies.clamp(1, 50);

    let st = app.store.read().await;
    let hw = app.printer.query_status(&st.active_tape).await;
    if !hw.ready {
        let printer_obj = build_labeler_printer_json(&hw, &st.active_tape);
        return (
            StatusCode::SERVICE_UNAVAILABLE,
            Json(json!({ "error": hw.message, "printer": printer_obj })),
        )
            .into_response();
    }

    let tmp_path = std::env::temp_dir().join(format!("labeler-{}.png", uuid::Uuid::new_v4()));
    let (w_px, h_px) = match preview::normalize_png_for_print(&png_bytes, hw.tape_px, &tmp_path) {
        Ok(dims) => dims,
        Err(err) => return json_error(StatusCode::UNPROCESSABLE_ENTITY, &err.to_string()),
    };

    let result = app
        .printer
        .print_png(&tmp_path, hw.effective_width_mm, copies, req.chain, req.precut)
        .await;
    let _ = std::fs::remove_file(&tmp_path);

    let _ = app
        .store
        .mutate(|s| {
            s.print_log.push(PrintLogEntry {
                time: Utc::now(),
                source: "web".to_string(),
                args: result.args.clone(),
                code: result.code,
                output: result.output.clone(),
                ms: result.ms,
            });
        })
        .await;

    let length_mm = ((w_px as f32 / hw.dpi.max(1) as f32 * 25.4) * 10.0).round() / 10.0;
    let status = if result.ok {
        StatusCode::OK
    } else {
        StatusCode::BAD_GATEWAY
    };
    (
        status,
        Json(json!({
            "ok": result.ok,
            "error": if result.ok { Value::Null } else { Value::String(if result.output.is_empty() { "ptouch failed".to_string() } else { result.output.clone() }) },
            "output": result.output,
            "notes": [],
            "width_px": w_px,
            "height_px": h_px,
            "length_mm": length_mm,
            "copies": copies
        })),
    )
        .into_response()
}

pub fn build_labeler_printer_json(hw: &HardwareStatus, active_tape: &TapeProfile) -> Value {
    let (bg_name, _, fg_name, _) = resolved_colors(hw, active_tape);
    // Labeler's TAPES table keys 3.5 mm tape as `4`
    let labeler_width = if (hw.effective_width_mm - 3.5).abs() < 0.05 {
        4.0
    } else {
        hw.effective_width_mm
    };
    json!({
        "connected": hw.connected,
        "ready": hw.ready,
        "model": hw.model,
        "serial": null,
        "dpi": hw.dpi,
        "max_px": hw.max_px,
        "tape_px": hw.tape_px,
        "media_type": hw.hardware_media_type.clone().unwrap_or_else(|| active_tape.media_type.clone()),
        "media_width_mm": labeler_width,
        "tape_color": { "code": 1, "name": bg_name },
        "text_color": { "code": 8, "name": fg_name },
        "error_code": if hw.errors.is_empty() { 0 } else { 1 },
        "errors": hw.errors,
        "message": hw.message
    })
}

fn scan_fonts(dir: &PathBuf) -> Vec<HashMap<&'static str, String>> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().to_string();
        if name.starts_with('.') {
            continue;
        }
        let ext = entry
            .path()
            .extension()
            .and_then(|e| e.to_str())
            .map(|e| e.to_ascii_lowercase())
            .unwrap_or_default();
        if !matches!(ext.as_str(), "ttf" | "otf" | "woff" | "woff2") {
            continue;
        }
        let stem = entry
            .path()
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or(&name)
            .replace(['-', '_'], " ")
            .trim()
            .to_string();
        let mut map = HashMap::new();
        map.insert("name", stem);
        map.insert("file", name);
        out.push(map);
    }
    out.sort_by(|a, b| a["name"].to_lowercase().cmp(&b["name"].to_lowercase()));
    out
}

fn serve_font(dir: &PathBuf, file_name: &str) -> Response {
    if file_name.is_empty() || file_name.contains('/') || file_name.contains('\\') || file_name.contains("..") {
        return json_error(StatusCode::NOT_FOUND, "no such font");
    }
    let path = dir.join(file_name);
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_ascii_lowercase())
        .unwrap_or_default();
    let content_type = match ext.as_str() {
        "ttf" => "font/ttf",
        "otf" => "font/otf",
        "woff" => "font/woff",
        "woff2" => "font/woff2",
        _ => return json_error(StatusCode::NOT_FOUND, "no such font"),
    };
    let Ok(bytes) = std::fs::read(&path) else {
        return json_error(StatusCode::NOT_FOUND, "no such font");
    };
    (
        StatusCode::OK,
        [
            (header::CONTENT_TYPE, content_type),
            (header::CACHE_CONTROL, "public, max-age=86400"),
        ],
        Body::from(bytes),
    )
        .into_response()
}

// ---------- ptouch-server Addon API (/api/ptouch-server/*) ----------

pub async fn get_tape(State(app): State<AppState>) -> impl IntoResponse {
    let st = app.store.read().await;
    let hw = app.printer.query_status(&st.active_tape).await;
    let view = TapeView {
        profile: st.active_tape.clone(),
        effective_width_mm: hw.effective_width_mm,
    };
    Json(json!({
        "tape": view,
        "hardware": hw,
        "presets": st.presets,
        "require_web_approval": st.require_web_approval
    }))
}

pub async fn put_tape(
    State(app): State<AppState>,
    Json(req): Json<UpdateTapeRequest>,
) -> Response {
    if !is_valid_tape_width(req.width_mm) {
        return json_error(
            StatusCode::BAD_REQUEST,
            "width_mm must be one of 3.5, 6, 9, 12, 18, 24",
        );
    }

    let bg_color = req
        .bg_color
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| tape_color_hex(&req.bg_name).to_string());
    let fg_color = req
        .fg_color
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| ink_color_hex(&req.fg_name).to_string());
    let media_type = req
        .media_type
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("Laminated tape")
        .to_string();
    let sku = req
        .sku
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let name = req
        .name
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| format!("{}mm {} on {}", format_mm(req.width_mm), req.fg_name, req.bg_name));

    let profile = TapeProfile {
        width_mm: req.width_mm,
        use_hardware_width: req.use_hardware_width,
        bg_color: bg_color.clone(),
        bg_name: req.bg_name.trim().to_string(),
        fg_color: fg_color.clone(),
        fg_name: req.fg_name.trim().to_string(),
        media_type: media_type.clone(),
        sku: sku.clone(),
        name: name.clone(),
        updated_at: Utc::now(),
    };

    let updated = app
        .store
        .mutate(|s| {
            s.active_tape = profile.clone();
            if req.save_as_preset {
                let id = format!("custom-{}", uuid::Uuid::new_v4().simple());
                s.presets.push(TapePreset {
                    id,
                    name,
                    sku,
                    width_mm: req.width_mm,
                    bg_color,
                    bg_name: req.bg_name.trim().to_string(),
                    fg_color,
                    fg_name: req.fg_name.trim().to_string(),
                    media_type,
                });
            }
            s.presets.clone()
        })
        .await;

    match updated {
        Ok(presets) => {
            let hw = app.printer.query_status(&profile).await;
            let view = TapeView {
                profile,
                effective_width_mm: hw.effective_width_mm,
            };
            Json(json!({ "tape": view, "hardware": hw, "presets": presets })).into_response()
        }
        Err(err) => json_error(StatusCode::INTERNAL_SERVER_ERROR, &err.to_string()),
    }
}

pub async fn post_preset(
    State(app): State<AppState>,
    Json(req): Json<CreatePresetRequest>,
) -> Response {
    if !is_valid_tape_width(req.width_mm) {
        return json_error(StatusCode::BAD_REQUEST, "width_mm must be 3.5, 6, 9, 12, 18, or 24");
    }
    let preset = TapePreset {
        id: format!("custom-{}", uuid::Uuid::new_v4().simple()),
        name: req.name.trim().to_string(),
        sku: req.sku.map(|s| s.trim().to_string()).filter(|s| !s.is_empty()),
        width_mm: req.width_mm,
        bg_color: req
            .bg_color
            .unwrap_or_else(|| tape_color_hex(&req.bg_name).to_string()),
        bg_name: req.bg_name.trim().to_string(),
        fg_color: req
            .fg_color
            .unwrap_or_else(|| ink_color_hex(&req.fg_name).to_string()),
        fg_name: req.fg_name.trim().to_string(),
        media_type: req.media_type.unwrap_or_else(|| "Laminated tape".to_string()),
    };
    match app
        .store
        .mutate(|s| {
            s.presets.push(preset.clone());
            s.presets.clone()
        })
        .await
    {
        Ok(presets) => Json(json!({ "preset": preset, "presets": presets })).into_response(),
        Err(err) => json_error(StatusCode::INTERNAL_SERVER_ERROR, &err.to_string()),
    }
}

pub async fn delete_preset(
    State(app): State<AppState>,
    AxumPath(id): AxumPath<String>,
) -> Response {
    match app
        .store
        .mutate(|s| {
            s.presets.retain(|p| p.id != id);
            s.presets.clone()
        })
        .await
    {
        Ok(presets) => Json(json!({ "presets": presets })).into_response(),
        Err(err) => json_error(StatusCode::INTERNAL_SERVER_ERROR, &err.to_string()),
    }
}

pub async fn list_jobs(State(app): State<AppState>) -> impl IntoResponse {
    let st = app.store.read().await;
    let mut jobs: Vec<StagedJob> = st.jobs.into_iter().rev().collect();
    jobs.truncate(50);
    Json(json!({
        "jobs": jobs,
        "require_web_approval": st.require_web_approval
    }))
}

pub async fn get_job_preview(
    State(app): State<AppState>,
    AxumPath(id): AxumPath<String>,
) -> Response {
    if !is_safe_job_id(&id) {
        return json_error(StatusCode::BAD_REQUEST, "invalid job id");
    }
    let path = app.store.job_preview_png(&id);
    let Ok(bytes) = std::fs::read(&path) else {
        return json_error(StatusCode::NOT_FOUND, "preview not found");
    };
    (
        StatusCode::OK,
        [
            (header::CONTENT_TYPE, "image/png"),
            (header::CACHE_CONTROL, "no-store"),
        ],
        Body::from(bytes),
    )
        .into_response()
}

pub async fn approve_job(
    State(app): State<AppState>,
    AxumPath(id): AxumPath<String>,
) -> Response {
    if !is_safe_job_id(&id) {
        return json_error(StatusCode::BAD_REQUEST, "invalid job id");
    }
    match execute_staged_job(&app, &id).await {
        Ok(job) => Json(json!({ "ok": true, "job": job })).into_response(),
        Err((code, msg)) => json_error(code, &msg),
    }
}

pub async fn reject_job(
    State(app): State<AppState>,
    AxumPath(id): AxumPath<String>,
) -> Response {
    if !is_safe_job_id(&id) {
        return json_error(StatusCode::BAD_REQUEST, "invalid job id");
    }
    let res = app
        .store
        .mutate(|s| {
            if let Some(job) = s.jobs.iter_mut().find(|j| j.id == id) {
                if job.status == JobStatus::Pending {
                    job.status = JobStatus::Cancelled;
                    return Some(job.clone());
                }
            }
            None
        })
        .await;
    match res {
        Ok(Some(job)) => Json(json!({ "ok": true, "job": job })).into_response(),
        Ok(None) => json_error(StatusCode::NOT_FOUND, "pending job not found"),
        Err(err) => json_error(StatusCode::INTERNAL_SERVER_ERROR, &err.to_string()),
    }
}

pub async fn get_settings(State(app): State<AppState>) -> impl IntoResponse {
    let st = app.store.read().await;
    Json(json!({ "require_web_approval": st.require_web_approval }))
}

pub async fn put_settings(
    State(app): State<AppState>,
    Json(req): Json<UpdateSettingsRequest>,
) -> Response {
    match app
        .store
        .mutate(|s| {
            s.require_web_approval = req.require_web_approval;
            s.require_web_approval
        })
        .await
    {
        Ok(val) => Json(json!({ "require_web_approval": val })).into_response(),
        Err(err) => json_error(StatusCode::INTERNAL_SERVER_ERROR, &err.to_string()),
    }
}

/// Shared execution path used by both Web UI `approve_job` and MCP `print_label`.
pub async fn execute_staged_job(app: &AppState, job_id: &str) -> Result<StagedJob, (StatusCode, String)> {
    let st = app.store.read().await;
    let job = st
        .jobs
        .iter()
        .find(|j| j.id == job_id)
        .cloned()
        .ok_or_else(|| (StatusCode::NOT_FOUND, format!("job `{job_id}` not found")))?;

    if job.status != JobStatus::Pending {
        return Err((
            StatusCode::CONFLICT,
            format!("job `{job_id}` is already {:?}", job.status),
        ));
    }

    let hw = app.printer.query_status(&st.active_tape).await;
    if !hw.ready {
        return Err((StatusCode::SERVICE_UNAVAILABLE, hw.message));
    }

    let print_png = app.store.job_print_png(job_id);
    if !print_png.exists() {
        return Err((
            StatusCode::NOT_FOUND,
            format!("staged raster image missing for job `{job_id}`"),
        ));
    }

    let result = app
        .printer
        .print_png(
            &print_png,
            hw.effective_width_mm,
            job.copies,
            job.chain,
            job.precut,
        )
        .await;

    let updated_job = app
        .store
        .mutate(|s| {
            s.print_log.push(PrintLogEntry {
                time: Utc::now(),
                source: "mcp".to_string(),
                args: result.args.clone(),
                code: result.code,
                output: result.output.clone(),
                ms: result.ms,
            });
            if result.ok {
                if let Some(j) = s.jobs.iter_mut().find(|j| j.id == job_id) {
                    j.status = JobStatus::Printed;
                    j.printed_at = Some(Utc::now());
                    return Some(j.clone());
                }
            }
            None
        })
        .await
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;

    if !result.ok {
        return Err((
            StatusCode::BAD_GATEWAY,
            if result.output.is_empty() {
                "ptouch print failed".to_string()
            } else {
                result.output
            },
        ));
    }

    updated_job.ok_or_else(|| (StatusCode::NOT_FOUND, "job disappeared".to_string()))
}

fn is_valid_tape_width(mm: f32) -> bool {
    [3.5, 6.0, 9.0, 12.0, 18.0, 24.0]
        .iter()
        .any(|&w| (mm - w).abs() < 0.05)
}

fn is_safe_job_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 64
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

fn method_not_allowed(allow: &'static str) -> Response {
    (
        StatusCode::METHOD_NOT_ALLOWED,
        [(header::ALLOW, allow)],
        Json(json!({ "error": format!("use {allow}") })),
    )
        .into_response()
}

fn json_error(code: StatusCode, msg: &str) -> Response {
    (code, Json(json!({ "error": msg }))).into_response()
}
