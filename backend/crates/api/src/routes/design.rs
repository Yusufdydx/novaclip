use axum::{
    extract::{Path, State},
    http::{HeaderMap, HeaderValue, StatusCode},
    routing::{delete, get, post},
    Json, Router,
};
use std::io::SeekFrom;
use tokio::io::{AsyncReadExt, AsyncSeekExt};
use serde::Deserialize;
use serde_json::{json, Map, Value};
use sqlx::Row;
use std::path::Path as StdPath;
use uuid::Uuid;

use crate::state::AppState;

type ApiErr = (StatusCode, Json<Value>);

fn err(status: StatusCode, msg: impl Into<String>) -> ApiErr {
    (status, Json(json!({"error": msg.into()})))
}

fn err_msg(e: &ApiErr) -> String {
    e.1.0.get("error").and_then(|v| v.as_str()).unwrap_or("Design service error").to_string()
}

pub fn design_router() -> Router<AppState> {
    Router::new()
        .route("/design/jobs", post(create_job).get(list_jobs))
        .route("/design/jobs/{id}", get(get_job).delete(delete_job))
        .route("/design/jobs/{id}/spec", post(generate_spec))
        .route("/design/jobs/{id}/plan-chat", post(plan_chat))
        .route("/design/jobs/{id}/stills", post(render_stills))
        .route("/design/jobs/{id}/render", post(start_render))
        .route("/design/dispatch/{id}/spec", get(dispatch_spec))
        .route("/design/dispatch/{id}/source", get(dispatch_source))
        .route("/design/dispatch/{id}/output", post(dispatch_output))
        .route("/design/{id}/file/{filename}", get(serve_design_file))
        .route("/design/sources", get(list_sources))
}

const JOB_COLUMNS: &str = "id, source_mode, source_task_id, source_clip_id, source_url, source_file, brief, caption_style, quality, status, spec_json, stills_json, render_id, output_file, error, created_at, updated_at, spec_source, plan_chat_json, render_mode, gh_run_id, gh_run_url";

fn row_to_json(row: &sqlx::sqlite::SqliteRow) -> Value {
    let parse = |col: &str| -> Value {
        match row.get::<Option<String>, _>(col) {
            Some(s) => serde_json::from_str::<Value>(&s).unwrap_or(Value::Null),
            None => Value::Null,
        }
    };
    json!({
        "id": row.get::<String, _>("id"),
        "source_mode": row.get::<String, _>("source_mode"),
        "source_task_id": row.get::<Option<String>, _>("source_task_id"),
        "source_clip_id": row.get::<Option<String>, _>("source_clip_id"),
        "source_url": row.get::<Option<String>, _>("source_url"),
        "source_file": row.get::<Option<String>, _>("source_file"),
        "brief": row.get::<String, _>("brief"),
        "caption_style": row.get::<String, _>("caption_style"),
        "quality": row.get::<String, _>("quality"),
        "status": row.get::<String, _>("status"),
        "spec": parse("spec_json"),
        "spec_json": row.get::<Option<String>, _>("spec_json"),
        "stills": parse("stills_json"),
        "stills_json": row.get::<Option<String>, _>("stills_json"),
        "render_id": row.get::<Option<String>, _>("render_id"),
        "output_file": row.get::<Option<String>, _>("output_file"),
        "error": row.get::<Option<String>, _>("error"),
        "created_at": row.get::<String, _>("created_at"),
        "updated_at": row.get::<String, _>("updated_at"),
        "spec_source": row.get::<Option<String>, _>("spec_source"),
        "plan_chat": parse("plan_chat_json"),
        "render_mode": row.get::<Option<String>, _>("render_mode"),
        "gh_run_id": row.get::<Option<String>, _>("gh_run_id"),
        "gh_run_url": row.get::<Option<String>, _>("gh_run_url"),
    })
}

async fn fetch_row(state: &AppState, id: &str) -> Result<sqlx::sqlite::SqliteRow, ApiErr> {
    let sql = format!("SELECT {} FROM design_jobs WHERE id = ?", JOB_COLUMNS);
    sqlx::query(&sql)
        .bind(id)
        .fetch_optional(&state.db)
        .await
        .map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?
        .ok_or_else(|| err(StatusCode::NOT_FOUND, "Design job not found"))
}

async fn fetch_job(state: &AppState, id: &str) -> Result<Value, ApiErr> {
    Ok(row_to_json(&fetch_row(state, id).await?))
}

#[derive(Deserialize)]
struct CreateJobRequest {
    source_mode: String,
    source_task_id: Option<String>,
    source_clip_id: Option<String>,
    source_url: Option<String>,
    brief: Option<String>,
    caption_style: Option<String>,
    quality: Option<String>,
}

fn whitelist_caption_style(v: Option<&str>) -> &'static str {
    match v {
        Some("karaoke") => "karaoke",
        Some("beast") => "beast",
        Some("minimal") => "minimal",
        Some("none") => "none",
        _ => "pop",
    }
}

fn is_hex_color(v: &str) -> bool {
    // Strict #RRGGBB: exactly 7 chars, '#' + 6 hex digits.
    v.len() == 7
        && v.starts_with('#')
        && v[1..].chars().all(|c| c.is_ascii_hexdigit())
}

fn push_warning(spec: &mut Map<String, Value>, msg: String) {
    let entry = spec.entry("warnings".to_string()).or_insert_with(|| json!([]));
    match entry {
        Value::Array(arr) => arr.push(json!(msg)),
        other => *other = json!([msg]),
    }
}

fn whitelist_quality(v: Option<&str>) -> &'static str {
    match v {
        Some("1080p") => "1080p",
        Some("4k") => "4k",
        _ => "720p",
    }
}

fn quality_dims(quality: &str) -> (i64, i64) {
    match quality {
        "1080p" => (1080, 1920),
        "4k" => (2160, 3840),
        _ => (720, 1280),
    }
}

/// Stage a source file into the design service's inputs dir (shared
/// design_data volume). The design container cannot see /app/outputs, so
/// workspace clips must be copied there — URL mode already downloads into
/// inputs at create. Idempotent: existing staged copy is reused (a later
/// job needing the same basename re-stages after a delete cleaned it).
/// Returns the basename the design service resolves.
async fn stage_design_source(state: &AppState, source_file: &str) -> Result<String, ApiErr> {
    let base = basename_of(source_file)
        .ok_or_else(|| err(StatusCode::BAD_REQUEST, "invalid source file"))?;
    let inputs_dir = StdPath::new(&state.config.design_data_dir).join("inputs");
    tokio::fs::create_dir_all(&inputs_dir).await
        .map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    let dest = inputs_dir.join(&base);
    if !dest.exists() {
        tokio::fs::copy(source_file, &dest).await
            .map_err(|e| err(StatusCode::NOT_FOUND, format!("source file not found: {} ({})", source_file, e)))?;
    }
    Ok(base)
}

async fn create_job(
    State(state): State<AppState>,
    Json(req): Json<CreateJobRequest>,
) -> Result<Json<Value>, ApiErr> {
    let mode = req.source_mode.trim().to_string();
    if !matches!(mode.as_str(), "workspace" | "url" | "describe") {
        return Err(err(StatusCode::BAD_REQUEST, "source_mode must be workspace, url or describe"));
    }
    let caption_style = whitelist_caption_style(req.caption_style.as_deref());
    let quality = whitelist_quality(req.quality.as_deref());
    let brief = req.brief.clone().unwrap_or_default();
    let mut source_file: Option<String> = None;

    if mode == "workspace" {
        let task_id = req.source_task_id.clone().filter(|s| !s.trim().is_empty())
            .ok_or_else(|| err(StatusCode::BAD_REQUEST, "source_task_id is required for workspace mode"))?;
        let clip_id = req.source_clip_id.clone().filter(|s| !s.trim().is_empty())
            .ok_or_else(|| err(StatusCode::BAD_REQUEST, "source_clip_id is required for workspace mode"))?;
        let row: Option<(String,)> = sqlx::query_as(
            "SELECT file_path FROM generated_clips WHERE id = ? AND task_id = ?",
        )
        .bind(&clip_id)
        .bind(&task_id)
        .fetch_optional(&state.db)
        .await
        .map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
        let (file_path,) = row.ok_or_else(|| err(StatusCode::NOT_FOUND, "Clip not found for task"))?;
        // Stage into design inputs now (fails fast if the clip file is gone)
        // — the design container cannot read /app/outputs.
        stage_design_source(&state, &file_path).await?;
        source_file = Some(file_path);
    } else if mode == "url" {
        let url = req.source_url.clone().filter(|s| !s.trim().is_empty())
            .ok_or_else(|| err(StatusCode::BAD_REQUEST, "source_url is required for url mode"))?;
        if !(url.starts_with("http://") || url.starts_with("https://")) {
            return Err(err(StatusCode::BAD_REQUEST, "source_url must be http(s)"));
        }
        let downloaded = novaclip_worker::pipeline::download::download_youtube(&url, &state.config.temp_dir, "1080")
            .await
            .map_err(|e| err(StatusCode::BAD_GATEWAY, format!("Download failed: {}", e)))?;
        let inputs_dir = StdPath::new(&state.config.design_data_dir).join("inputs");
        tokio::fs::create_dir_all(&inputs_dir).await
            .map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
        let basename = downloaded.file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_else(|| format!("{}.mp4", Uuid::new_v4()));
        let dest = inputs_dir.join(&basename);
        tokio::fs::copy(&downloaded, &dest).await
            .map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
        source_file = Some(dest.to_string_lossy().to_string());
    }

    let id = Uuid::new_v4().to_string();
    sqlx::query(
        "INSERT INTO design_jobs (id, source_mode, source_task_id, source_clip_id, source_url, source_file, brief, caption_style, quality, status) \
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, 'draft')",
    )
    .bind(&id)
    .bind(&mode)
    .bind(req.source_task_id.as_deref())
    .bind(req.source_clip_id.as_deref())
    .bind(req.source_url.as_deref())
    .bind(source_file.as_deref())
    .bind(&brief)
    .bind(caption_style)
    .bind(quality)
    .execute(&state.db)
    .await
    .map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;

    Ok(Json(fetch_job(&state, &id).await?))
}

async fn list_jobs(State(state): State<AppState>) -> Result<Json<Value>, ApiErr> {
    let sql = format!("SELECT {} FROM design_jobs ORDER BY created_at DESC LIMIT 50", JOB_COLUMNS);
    let rows = sqlx::query(&sql)
        .fetch_all(&state.db)
        .await
        .map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    Ok(Json(json!(rows.iter().map(row_to_json).collect::<Vec<Value>>())))
}

/// Poll the design service for one render. Returns the raw entry
/// ({pct, stage, done, error}) so get_job can forward real progress to the
/// UI, and folds terminal states back into design_jobs.status.
/// The design service reports completion via `stage: "done"` / `done: true`
/// (there is no `status` field on its entries), so check those too.
async fn poll_render(state: &AppState, id: &str, render_id: &str) -> Option<Value> {
    let url = format!("{}/render/{}", state.config.design_api_url.trim_end_matches('/'), render_id);
    let resp = reqwest::Client::new().get(&url)
        // The design server can be unresponsive >30s while bundling on
        // this box; a timed-out poll is non-fatal (job stays "rendering"
        // and the next poll retries), but 60s keeps progress flowing.
        .timeout(std::time::Duration::from_secs(60))
        .send().await.ok()?;
    let text = resp.text().await.ok()?;
    let v: Value = serde_json::from_str(&text).ok()?;
    let entry = v.get("entry").filter(|e| e.is_object()).unwrap_or(&v).clone();
    let status = entry.get("status").and_then(|s| s.as_str()).unwrap_or("").to_string();
    let stage = entry.get("stage").and_then(|s| s.as_str()).unwrap_or("").to_string();
    let done = entry.get("done").and_then(|d| d.as_bool()).unwrap_or(false);
    let entry_error = entry.get("error").and_then(|e| e.as_str()).map(|s| s.to_string());
    if entry_error.is_some() || status == "error" || status == "failed" || stage == "error" {
        sqlx::query("UPDATE design_jobs SET status = 'error', error = ?, updated_at = datetime('now') WHERE id = ?")
            .bind(entry_error.unwrap_or_else(|| "Render failed".to_string()))
            .bind(id).execute(&state.db).await.ok();
    } else if done || stage == "done" || matches!(status.as_str(), "done" | "complete" | "completed") {
        sqlx::query("UPDATE design_jobs SET status = 'done', error = NULL, updated_at = datetime('now') WHERE id = ?")
            .bind(id).execute(&state.db).await.ok();
    }
    Some(entry)
}

async fn get_job(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<Value>, ApiErr> {
    let row = fetch_row(&state, &id).await?;
    let status = row.get::<String, _>("status");
    let render_id = row.get::<Option<String>, _>("render_id");
    let mut entry: Option<Value> = None;
    if status == "rendering" {
        let render_mode = row.get::<Option<String>, _>("render_mode");
        if render_mode.as_deref() == Some("github") {
            entry = poll_github_render(
                &state,
                &id,
                row.get::<Option<String>, _>("gh_run_id"),
                &row.get::<String, _>("updated_at"),
            ).await;
        } else if let Some(rid) = render_id {
            if !rid.trim().is_empty() {
                entry = poll_render(&state, &id, &rid).await;
            }
        }
    }
    let mut job = fetch_job(&state, &id).await?;
    // Forward real render progress (design service: pct 0..1, stage) under the
    // names the Design page already reads: progress / progress_message.
    if let Some(entry) = entry {
        if job.get("status").and_then(|s| s.as_str()) == Some("rendering") {
            if let Some(obj) = job.as_object_mut() {
                obj.insert("progress".to_string(), entry.get("pct").cloned().unwrap_or(json!(0)));
                obj.insert("progress_message".to_string(), entry.get("stage").cloned().unwrap_or(json!("Rendering…")));
            }
        }
    }
    Ok(Json(job))
}

/// Delete a design job: removes its stills + rendered MP4 from the shared
/// design-data volume and deletes the design_jobs row. Refused while a
/// render is in flight (the design service has no cancel; let it finish).
async fn delete_job(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<Value>, ApiErr> {
    let row = fetch_row(&state, &id).await?;
    let status = row.get::<String, _>("status");
    if status == "rendering" {
        return Err(err(StatusCode::CONFLICT, "Render in progress — wait for it to finish, then delete"));
    }
    let base = StdPath::new(&state.config.design_data_dir).join("outputs");
    let mut names: Vec<String> = Vec::new();
    if let Some(output_file) = row.get::<Option<String>, _>("output_file") {
        if let Some(name) = StdPath::new(&output_file).file_name().map(|n| n.to_string_lossy().to_string()) {
            names.push(name);
        }
    }
    if let Some(stills) = row.get::<Option<String>, _>("stills_json") {
        if let Ok(Value::Array(items)) = serde_json::from_str::<Value>(&stills) {
            for item in &items {
                let candidate = item.as_str()
                    .or_else(|| item.get("file").and_then(|f| f.as_str()))
                    .or_else(|| item.get("filename").and_then(|f| f.as_str()));
                if let Some(c) = candidate {
                    if let Some(name) = StdPath::new(c).file_name().map(|n| n.to_string_lossy().to_string()) {
                        names.push(name);
                    }
                }
            }
        }
    }
    let mut removed: Vec<String> = Vec::new();
    for name in names {
        for dir in ["stills", "renders"] {
            let path = base.join(dir).join(&name);
            if tokio::fs::remove_file(&path).await.is_ok() {
                removed.push(name.clone());
            }
        }
    }
    // Staged input copy in design_data/inputs (url mode downloads there;
    // workspace clips are copied there by stage_design_source): remove by
    // basename only — never the original file wherever it lives. Another
    // job sharing the basename re-stages at stills/render time.
    if let Some(source_file) = row.get::<Option<String>, _>("source_file") {
        if let Some(name) = basename_of(&source_file) {
            let input_path = StdPath::new(&state.config.design_data_dir).join("inputs").join(&name);
            if tokio::fs::remove_file(&input_path).await.is_ok() {
                removed.push(name);
            }
        }
    }
    sqlx::query("DELETE FROM design_jobs WHERE id = ?")
        .bind(&id).execute(&state.db).await
        .map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    Ok(Json(json!({"deleted": true, "id": id, "removed_files": removed})))
}

// Adapted from routes/narrate.rs gemini_json.
async fn gemini_json(
    state: &AppState,
    system: &str,
    user: String,
) -> Result<Value, ApiErr> {
    let key = std::env::var("GEMINI_API_KEY").ok().filter(|k| !k.trim().is_empty())
        .or_else(|| if state.config.gemini_api_key.trim().is_empty() { None } else { Some(state.config.gemini_api_key.clone()) })
        .ok_or_else(|| err(StatusCode::BAD_REQUEST, "Gemini API key required"))?;
    let model = if state.config.gemini_model.trim().is_empty() {
        std::env::var("GEMINI_MODEL").unwrap_or_else(|_| "gemini-3.1-flash-lite".into())
    } else {
        state.config.gemini_model.clone()
    };
    let body = json!({
        "systemInstruction": {"parts": [{"text": system}]},
        "contents": [{"role": "user", "parts": [{"text": user}]}],
        "generationConfig": {"temperature": 0.4, "maxOutputTokens": 4096, "responseMimeType": "application/json"}
    });
    let url = format!(
        "https://generativelanguage.googleapis.com/v1beta/models/{}:generateContent",
        model
    );
    let resp = reqwest::Client::new()
        .post(&url)
        .header("x-goog-api-key", &key)
        .json(&body)
        .timeout(std::time::Duration::from_secs(90))
        .send()
        .await
        .map_err(|e| err(StatusCode::BAD_GATEWAY, format!("Gemini error: {}", e)))?;
    let text = resp
        .text()
        .await
        .map_err(|e| err(StatusCode::BAD_GATEWAY, format!("Gemini read error: {}", e)))?;
    let parsed: Value = serde_json::from_str(&text).unwrap_or(serde_json::json!({}));
    if let Some(e) = parsed.get("error") {
        return Err(err(StatusCode::BAD_GATEWAY, format!("Gemini error: {}", e)));
    }
    let content = parsed
        .pointer("/candidates/0/content/parts/0/text")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim()
        .trim_start_matches("```json")
        .trim_start_matches("```")
        .trim_end_matches("```")
        .trim()
        .to_string();
    serde_json::from_str(&content)
        .map_err(|e| err(StatusCode::BAD_GATEWAY, format!("Parse error: {} — raw: {}", e, content.chars().take(300).collect::<String>())))
}

fn truncate_chars(s: &str, n: usize) -> String {
    s.chars().take(n).collect()
}

fn sanitize_captions(raw: &Value, duration: f64) -> Option<Value> {
    let arr = raw.as_array()?;
    let mut out: Vec<Value> = Vec::new();
    for item in arr {
        let Some(obj) = item.as_object() else { continue };
        let Some(text) = obj.get("text").and_then(|v| v.as_str()) else { continue };
        if text.trim().is_empty() { continue; }
        let (Some(start), Some(end)) = (obj.get("start").and_then(|v| v.as_f64()), obj.get("end").and_then(|v| v.as_f64())) else { continue };
        let start = start.clamp(0.0, duration);
        let end = end.clamp(start, duration);
        if end <= start { continue; }
        out.push(json!({"text": text, "start": start, "end": end}));
        if out.len() >= 100 { break; }
    }
    if out.is_empty() { None } else { Some(json!(out)) }
}

fn timing_pair(obj: &Map<String, Value>, duration: f64) -> Option<(f64, f64)> {
    // Accept {fromSec,toSec} or {start,end}; both must be present numbers.
    let start = obj.get("fromSec").and_then(|v| v.as_f64())
        .or_else(|| obj.get("start").and_then(|v| v.as_f64()))?
        .clamp(0.0, duration);
    let end = obj.get("toSec").and_then(|v| v.as_f64())
        .or_else(|| obj.get("end").and_then(|v| v.as_f64()))?
        .clamp(0.0, duration);
    if end <= start { None } else { Some((start, end)) }
}

fn sanitize_zoom_segments(raw: &Value, duration: f64) -> Option<Value> {
    let arr = raw.as_array()?;
    let mut out: Vec<Value> = Vec::new();
    for item in arr {
        let Some(obj) = item.as_object() else { continue };
        let Some((from_sec, to_sec)) = timing_pair(obj, duration) else { continue };
        let scale = obj.get("scale").and_then(|v| v.as_f64()).unwrap_or(1.15).clamp(1.0, 2.5);
        out.push(json!({"fromSec": from_sec, "toSec": to_sec, "scale": scale}));
        if out.len() >= 20 { break; }
    }
    if out.is_empty() { None } else { Some(json!(out)) }
}

fn sanitize_lower_third(raw: &Value, duration: f64) -> Option<Value> {
    let obj = raw.as_object()?;
    let name = obj.get("name").and_then(|v| v.as_str())?;
    if name.trim().is_empty() { return None; }
    let role = obj.get("role").and_then(|v| v.as_str()).unwrap_or("");
    let (from_sec, to_sec) = timing_pair(obj, duration)?;
    Some(json!({
        "name": name.trim(),
        "role": role.trim(),
        "fromSec": from_sec,
        "toSec": to_sec,
    }))
}

fn sanitize_callouts(raw: &Value, duration: f64) -> Option<Value> {
    let arr = raw.as_array()?;
    let mut out: Vec<Value> = Vec::new();
    for item in arr {
        let Some(obj) = item.as_object() else { continue };
        let Some(text) = obj.get("text").and_then(|v| v.as_str()) else { continue };
        if text.trim().is_empty() { continue; }
        let Some((from_sec, to_sec)) = timing_pair(obj, duration) else { continue };
        let x = obj.get("x").and_then(|v| v.as_f64()).unwrap_or(0.5).clamp(0.0, 1.0);
        let y = obj.get("y").and_then(|v| v.as_f64()).unwrap_or(0.5).clamp(0.0, 1.0);
        let mut o = json!({
            "text": truncate_chars(text.trim(), 120),
            "fromSec": from_sec,
            "toSec": to_sec,
            "x": x,
            "y": y,
        });
        if let Some(c) = obj.get("color").and_then(|v| v.as_str()) {
            if is_hex_color(c) {
                o["color"] = json!(c);
            }
        }
        out.push(o);
        if out.len() >= 20 { break; }
    }
    if out.is_empty() { None } else { Some(json!(out)) }
}

fn sanitize_shake_segments(raw: &Value, duration: f64) -> Option<Value> {
    let arr = raw.as_array()?;
    let mut out: Vec<Value> = Vec::new();
    for item in arr {
        let Some(obj) = item.as_object() else { continue };
        let Some((from_sec, to_sec)) = timing_pair(obj, duration) else { continue };
        let intensity = obj.get("intensity").and_then(|v| v.as_f64()).unwrap_or(6.0).clamp(0.0, 20.0);
        out.push(json!({"fromSec": from_sec, "toSec": to_sec, "intensity": intensity}));
        if out.len() >= 20 { break; }
    }
    if out.is_empty() { None } else { Some(json!(out)) }
}

const OVERRIDE_KEYS: &[&str] = &[
    "hookTitle", "hookUntilSec", "accentColor", "titleColor", "backgroundColor",
    "captionStyle", "captions", "lowerThird", "zoomSegments", "callouts",
    "shakeSegments", "trimStartSec", "trimEndSec", "durationSeconds", "aspect",
];

/// Apply user overrides onto an existing spec object. `duration` is the
/// SOURCE-coordinate duration used to clamp timings. Trim/durationSeconds/
/// aspect are handled by the caller (they affect spec dimensions/length);
/// here they are recognised (no warning) but not applied.
fn apply_overrides(spec_obj: &mut Map<String, Value>, overrides: &Map<String, Value>, duration: f64) {
    for key in overrides.keys() {
        if !OVERRIDE_KEYS.contains(&key.as_str()) {
            push_warning(spec_obj, format!("ignored unknown field: {}", key));
        }
    }
    if let Some(v) = overrides.get("hookTitle").and_then(|v| v.as_str()) {
        if !v.trim().is_empty() {
            spec_obj.insert("hookTitle".into(), json!(truncate_chars(v.trim(), 120)));
        }
    }
    if let Some(v) = overrides.get("hookUntilSec").and_then(|v| v.as_f64()) {
        spec_obj.insert("hookUntilSec".into(), json!(v.clamp(0.5, duration.max(0.5))));
    }
    for key in ["accentColor", "titleColor", "backgroundColor"] {
        if let Some(v) = overrides.get(key).and_then(|v| v.as_str()) {
            if is_hex_color(v) {
                spec_obj.insert(key.into(), json!(v));
            }
        }
    }
    if let Some(v) = overrides.get("captionStyle").and_then(|v| v.as_str()) {
        if matches!(v, "pop" | "karaoke" | "beast" | "minimal" | "none") {
            spec_obj.insert("captionStyle".into(), json!(v));
        }
    }
    if let Some(v) = overrides.get("captions") {
        if spec_obj.get("captionStyle").and_then(|s| s.as_str()) != Some("none") {
            match sanitize_captions(v, duration) {
                Some(c) => { spec_obj.insert("captions".into(), c); }
                None => {
                    if v.as_array().map(|a| a.is_empty()).unwrap_or(false) {
                        spec_obj.insert("captions".into(), json!([]));
                    }
                }
            }
        }
    }
    if let Some(v) = overrides.get("lowerThird") {
        match v {
            Value::Null => { spec_obj.insert("lowerThird".into(), Value::Null); }
            _ => {
                if let Some(lt) = sanitize_lower_third(v, duration) {
                    spec_obj.insert("lowerThird".into(), lt);
                }
            }
        }
    }
    if let Some(v) = overrides.get("zoomSegments") {
        match sanitize_zoom_segments(v, duration) {
            Some(z) => { spec_obj.insert("zoomSegments".into(), z); }
            None => {
                if v.as_array().map(|a| a.is_empty()).unwrap_or(false) {
                    spec_obj.insert("zoomSegments".into(), json!([]));
                }
            }
        }
    }
    if let Some(v) = overrides.get("callouts") {
        match sanitize_callouts(v, duration) {
            Some(c) => { spec_obj.insert("callouts".into(), c); }
            None => {
                if v.as_array().map(|a| a.is_empty()).unwrap_or(false) {
                    spec_obj.insert("callouts".into(), json!([]));
                }
            }
        }
    }
    if let Some(v) = overrides.get("shakeSegments") {
        match sanitize_shake_segments(v, duration) {
            Some(s) => { spec_obj.insert("shakeSegments".into(), s); }
            None => {
                if v.as_array().map(|a| a.is_empty()).unwrap_or(false) {
                    spec_obj.insert("shakeSegments".into(), json!([]));
                }
            }
        }
    }
}

/// Apply an AI-produced spec object (generation or chat revision) onto a
/// base spec, field-by-field through the same sanitisers. Unknown keys are
/// recorded in `warnings`; captionStyle stays user-authoritative.
fn apply_ai_spec(obj: &mut Map<String, Value>, g: &Map<String, Value>, duration: f64) {
    const KNOWN_KEYS: &[&str] = &[
        "hookTitle", "hookUntilSec", "accentColor", "titleColor",
        "backgroundColor", "captionStyle", "captions", "lowerThird",
        "zoomSegments", "callouts", "shakeSegments",
    ];
    for key in g.keys() {
        if !KNOWN_KEYS.contains(&key.as_str()) {
            push_warning(obj, format!("ignored unknown field: {}", key));
        }
    }
    if let Some(v) = g.get("hookTitle").and_then(|v| v.as_str()) {
        if !v.trim().is_empty() { obj.insert("hookTitle".into(), json!(truncate_chars(v.trim(), 120))); }
    }
    if let Some(v) = g.get("hookUntilSec").and_then(|v| v.as_f64()) {
        obj.insert("hookUntilSec".into(), json!(v.clamp(0.5, duration.max(0.5))));
    }
    for key in ["accentColor", "titleColor", "backgroundColor"] {
        if let Some(v) = g.get(key).and_then(|v| v.as_str()) {
            if is_hex_color(v) { obj.insert(key.into(), json!(v)); }
        }
    }
    if let Some(v) = g.get("captions") {
        if let Some(c) = sanitize_captions(v, duration) { obj.insert("captions".into(), c); }
    }
    match g.get("lowerThird") {
        Some(Value::Null) => { obj.insert("lowerThird".into(), Value::Null); }
        Some(lt) => {
            if let Some(sanitized) = sanitize_lower_third(lt, duration) {
                obj.insert("lowerThird".into(), sanitized);
            }
        }
        None => {}
    }
    if let Some(v) = g.get("zoomSegments") {
        if let Some(z) = sanitize_zoom_segments(v, duration) { obj.insert("zoomSegments".into(), z); }
    }
    if let Some(v) = g.get("callouts") {
        if let Some(c) = sanitize_callouts(v, duration) { obj.insert("callouts".into(), c); }
    }
    if let Some(v) = g.get("shakeSegments") {
        if let Some(s) = sanitize_shake_segments(v, duration) { obj.insert("shakeSegments".into(), s); }
    }
}

/// Timestamped transcript phrases for AI prompts, from the source task's
/// stored word timings (Narrate-Direct plan words, else clip words).
/// Empty string when no word timings are available. Times are as stored
/// (clip-relative for clip words, source-relative for direct plans).
async fn transcript_context(
    state: &AppState,
    source_task_id: Option<&str>,
    source_clip_id: Option<&str>,
) -> String {
    let mut raw: Option<String> = None;
    if let Some(tid) = source_task_id {
        if let Ok(Some(row)) = sqlx::query(
            "SELECT source_words_json FROM narrate_direct_plans WHERE task_id = ?",
        )
        .bind(tid)
        .fetch_optional(&state.db)
        .await
        {
            raw = row.get::<Option<String>, _>(0);
        }
    }
    if raw.is_none() {
        if let Some(cid) = source_clip_id {
            if let Ok(Some(row)) = sqlx::query(
                "SELECT words_json FROM generated_clips WHERE id = ?",
            )
            .bind(cid)
            .fetch_optional(&state.db)
            .await
            {
                raw = row.get::<Option<String>, _>(0);
            }
        }
    }
    if raw.is_none() {
        if let Some(tid) = source_task_id {
            if let Ok(Some(row)) = sqlx::query(
                "SELECT words_json FROM generated_clips WHERE task_id = ? ORDER BY clip_order ASC LIMIT 1",
            )
            .bind(tid)
            .fetch_optional(&state.db)
            .await
            {
                raw = row.get::<Option<String>, _>(0);
            }
        }
    }
    let Some(raw) = raw.filter(|s| !s.trim().is_empty()) else { return String::new() };
    let Ok(Value::Array(words)) = serde_json::from_str::<Value>(&raw) else { return String::new() };
    let mut lines: Vec<String> = Vec::new();
    let mut phrase: Vec<String> = Vec::new();
    let mut p_start = 0.0f64;
    let mut p_end = 0.0f64;
    let mut last_end: Option<f64> = None;
    let mut flush = |phrase: &mut Vec<String>, lines: &mut Vec<String>, start: f64, end: f64| {
        if !phrase.is_empty() {
            lines.push(format!("[{:.1}-{:.1}] {}", start, end, phrase.join(" ")));
            phrase.clear();
        }
    };
    for w in &words {
        let Some(text) = w.get("punctuated_word").and_then(|v| v.as_str())
            .or_else(|| w.get("word").and_then(|v| v.as_str()))
            .or_else(|| w.get("text").and_then(|v| v.as_str()))
        else { continue };
        let start = w.get("start").and_then(|v| v.as_f64()).unwrap_or(0.0);
        let end = w.get("end").and_then(|v| v.as_f64()).unwrap_or(start);
        if phrase.is_empty() { p_start = start; }
        if last_end.map(|le| start - le > 0.7).unwrap_or(false) && !phrase.is_empty() {
            flush(&mut phrase, &mut lines, p_start, p_end);
            p_start = start;
        }
        phrase.push(text.trim().to_string());
        p_end = end;
        last_end = Some(end);
        let sentence_end = text.trim_end().ends_with(['.', '!', '?']);
        if sentence_end || phrase.len() >= 14 {
            flush(&mut phrase, &mut lines, p_start, p_end);
        }
    }
    flush(&mut phrase, &mut lines, p_start, p_end);
    let mut out = String::new();
    for line in lines {
        if out.len() + line.len() > 6000 { break; }
        if !out.is_empty() { out.push('\n'); }
        out.push_str(&line);
    }
    out
}

async fn generate_spec(
    State(state): State<AppState>,
    Path(id): Path<String>,
    body: Option<Json<Value>>,
) -> Result<Json<Value>, ApiErr> {
    let row = fetch_row(&state, &id).await?;
    let brief = row.get::<String, _>("brief");
    let caption_style = row.get::<String, _>("caption_style");
    let quality = row.get::<String, _>("quality");
    let source_mode = row.get::<String, _>("source_mode");
    let source_file = row.get::<Option<String>, _>("source_file");
    let source_task_id = row.get::<Option<String>, _>("source_task_id");
    let existing_spec: Option<Value> = row.get::<Option<String>, _>("spec_json")
        .as_deref()
        .and_then(|s| serde_json::from_str::<Value>(s).ok())
        .filter(|v| v.is_object());

    // Optional JSON body: {} / {gemini_key} / no body -> generate fresh as before.
    let body_val: Value = match body {
        Some(Json(v)) => v,
        None => Value::Null,
    };
    let overrides: Option<Map<String, Value>> = body_val.get("overrides")
        .and_then(|v| v.as_object()).cloned();
    let regenerate = body_val.get("regenerate")
        .and_then(|v| v.as_bool()).unwrap_or(false);
    let use_existing = overrides.is_some() && existing_spec.is_some() && !regenerate;

    // Source-coordinate duration (captions/lowerThird/zoom timings are in this space).
    let mut duration = 8.0;
    if let Some(sf) = &source_file {
        let probed = novaclip_worker::pipeline::download::get_video_duration(StdPath::new(sf)).await.unwrap_or(0.0);
        duration = if probed > 0.0 { probed } else { 10.0 };
    } else if use_existing {
        // Describe mode + previously trimmed spec: durationInSeconds was the
        // trimmed length, so reconstruct an approximate source duration.
        if let Some(es) = &existing_spec {
            let cur = es.get("durationInSeconds").and_then(|v| v.as_f64()).unwrap_or(0.0);
            let t_start = es.get("trimStartSec").and_then(|v| v.as_f64()).unwrap_or(0.0);
            let t_end = es.get("trimEndSec").and_then(|v| v.as_f64());
            let est = match t_end {
                Some(e) => cur.max(e),
                None => cur + t_start,
            };
            if est > 0.0 { duration = est; }
        }
    }
    // durationSeconds override only applies in describe mode (no source file).
    if source_file.is_none() {
        if let Some(d) = overrides.as_ref()
            .and_then(|ov| ov.get("durationSeconds"))
            .and_then(|v| v.as_f64())
        {
            duration = d.clamp(1.0, 600.0);
        }
    }
    let (height, width) = quality_dims(&quality);

    let mut spec: Value;
    let mut spec_source: &str;
    if use_existing {
        spec = existing_spec.clone().unwrap();
        {
            let obj = spec.as_object_mut().expect("spec object");
            if !matches!(obj.get("warnings"), Some(Value::Array(_))) {
                obj.insert("warnings".into(), json!([]));
            }
            apply_overrides(obj, overrides.as_ref().unwrap(), duration);
        }
        spec_source = "edited";
    } else {
        let hook_title = {
            let first = brief.lines().map(|l| l.trim()).find(|l| !l.is_empty()).unwrap_or("");
            if first.is_empty() { "HOOK".to_string() } else { truncate_chars(first, 60) }
        };
        let source_src = source_file.as_ref().map(|s| {
            StdPath::new(s).file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| s.clone())
        });
        spec = json!({
            "width": width,
            "height": height,
            "durationInSeconds": duration,
            "durationInFrames": (duration * 30.0).round() as i64,
            "fps": 30,
            "hookTitle": hook_title,
            "hookUntilSec": (duration / 3.0).min(3.0),
            "accentColor": "#FFD400",
            "titleColor": "#FFFFFF",
            "backgroundColor": "#111111",
            "captionStyle": caption_style,
            "captions": json!([]),
            "lowerThird": Value::Null,
            "zoomSegments": json!([]),
            "callouts": json!([]),
            "shakeSegments": json!([]),
            "trimStartSec": Value::Null,
            "trimEndSec": Value::Null,
            "warnings": json!([]),
            "sourceSrc": source_src,
        });

        let source_title = match &source_task_id {
            Some(tid) => {
                let t: Option<String> = sqlx::query_scalar("SELECT source_title FROM tasks WHERE id = ?")
                    .bind(tid).fetch_optional(&state.db).await.ok().flatten();
                t.unwrap_or_default()
            }
            None => String::new(),
        };
        let system = "You are a short-video design director. Return ONLY JSON matching this schema keys: \
            hookTitle (string), hookUntilSec (number seconds), accentColor (#RRGGBB), titleColor (#RRGGBB), \
            backgroundColor (#RRGGBB), captionStyle (one of pop|karaoke|beast|minimal|none), \
            captions (array of {text,start,end} seconds within duration), \
            lowerThird (null or {name,role,fromSec,toSec}), zoomSegments (array of {fromSec,toSec,scale}), \
            callouts (array of {text,fromSec,toSec,x,y} with x,y fractions 0..1), \
            shakeSegments (array of {fromSec,toSec}). No markdown, no extra keys. \
            When a timestamped transcript is provided, base captions on its EXACT phrases and timestamps, \
            and anchor zoomSegments/callouts/lowerThird to the moments the transcript describes.";
        let transcript = transcript_context(
            &state,
            row.get::<Option<String>, _>("source_task_id").as_deref(),
            row.get::<Option<String>, _>("source_clip_id").as_deref(),
        ).await;
        let transcript_part = if transcript.is_empty() {
            "(none available)".to_string()
        } else {
            transcript
        };
        let user = format!(
            "mode={}\nbrief={}\nsource_title={}\ndurationInSeconds={}\nwidth={} height={} (quality {})\ncaptionStyle={}\ntranscript:\n{}",
            source_mode, brief, source_title, duration, width, height, quality, caption_style, transcript_part
        );
        spec_source = "fallback";
        if let Ok(gemini) = gemini_json(&state, system, user).await {
            if let Some(g) = gemini.as_object() {
                spec_source = "gemini";
                let obj = spec.as_object_mut().expect("spec object");
                apply_ai_spec(obj, g, duration);
            }
        }

        if let Some(ov) = &overrides {
            let obj = spec.as_object_mut().expect("spec object");
            apply_overrides(obj, ov, duration);
        }
    }

    // Finalise: aspect dims, trim -> effective duration, captionStyle=none, defaults.
    {
        let obj = spec.as_object_mut().expect("spec object");
        if let Some(aspect) = overrides.as_ref()
            .and_then(|ov| ov.get("aspect"))
            .and_then(|v| v.as_str())
        {
            let short: i64 = match quality.as_str() {
                "1080p" => 1080,
                "4k" => 2160,
                _ => 720,
            };
            let dims = match aspect {
                "9:16" => Some((short, short * 16 / 9)),
                "1:1" => Some((short, short)),
                "16:9" => Some((short * 16 / 9, short)),
                _ => None,
            };
            if let Some((w, h)) = dims {
                obj.insert("width".into(), json!(w));
                obj.insert("height".into(), json!(h));
            }
        }

        let mut trim_start: Option<f64> = None;
        let mut trim_end: Option<f64> = None;
        let mut effective = duration;
        let ov_has_trim = overrides.as_ref()
            .map(|ov| ov.contains_key("trimStartSec") || ov.contains_key("trimEndSec"))
            .unwrap_or(false);
        if ov_has_trim {
            let ov = overrides.as_ref().unwrap();
            let s_raw = ov.get("trimStartSec").and_then(|v| v.as_f64());
            let e_raw = ov.get("trimEndSec").and_then(|v| v.as_f64());
            let s = s_raw.unwrap_or(0.0).clamp(0.0, duration);
            let e = e_raw.unwrap_or(duration).clamp(0.0, duration);
            if e > s {
                trim_start = s_raw.map(|_| s);
                trim_end = e_raw.map(|_| e);
                effective = e - s;
            }
        } else if use_existing {
            if let Some(es) = &existing_spec {
                let s_raw = es.get("trimStartSec").and_then(|v| v.as_f64());
                let e_raw = es.get("trimEndSec").and_then(|v| v.as_f64());
                if s_raw.is_some() || e_raw.is_some() {
                    let s = s_raw.unwrap_or(0.0).clamp(0.0, duration);
                    let e = e_raw.unwrap_or(duration).clamp(0.0, duration);
                    if e > s {
                        trim_start = s_raw.map(|_| s);
                        trim_end = e_raw.map(|_| e);
                        effective = e - s;
                    }
                }
            }
        }
        if effective <= 0.0 { effective = duration; }
        obj.insert("trimStartSec".into(), match trim_start {
            Some(v) => json!(v),
            None => Value::Null,
        });
        obj.insert("trimEndSec".into(), match trim_end {
            Some(v) => json!(v),
            None => Value::Null,
        });
        obj.insert("durationInSeconds".into(), json!(effective));
        obj.insert("durationInFrames".into(), json!((effective * 30.0).round() as i64));
        if !matches!(obj.get("warnings"), Some(Value::Array(_))) {
            obj.insert("warnings".into(), json!([]));
        }
        for key in ["callouts", "shakeSegments", "zoomSegments"] {
            if !obj.contains_key(key) {
                obj.insert(key.into(), json!([]));
            }
        }
        if obj.get("captionStyle").and_then(|s| s.as_str()) == Some("none") {
            obj.insert("captions".into(), json!([]));
        }
    }

    // Design service resolves the source via sourceFileRel basename search.
    spec["sourceSrc"] = Value::Null;
    let spec_str = serde_json::to_string(&spec).unwrap_or_default();
    sqlx::query("UPDATE design_jobs SET spec_json = ?, spec_source = ?, status = 'spec_ready', error = NULL, updated_at = datetime('now') WHERE id = ?")
        .bind(&spec_str)
        .bind(spec_source)
        .bind(&id)
        .execute(&state.db)
        .await
        .map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;

    Ok(Json(json!({"job": fetch_job(&state, &id).await?, "spec_source": spec_source})))
}

#[derive(Deserialize)]
struct PlanChatRequest {
    message: String,
    #[allow(dead_code)]
    gemini_key: Option<String>,
}

/// Planning-chat revision loop: the user instructs in natural language, the
/// AI replies with a plain-language summary of its plan plus a FULL revised
/// spec (validated by the same sanitisers as generation). The revised spec
/// replaces the job's spec (spec_source="chat") and stills are invalidated;
/// the user approves by proceeding to stills/render, or keeps revising.
/// History persists in plan_chat_json.
async fn plan_chat(
    State(state): State<AppState>,
    Path(id): Path<String>,
    body: Option<Json<PlanChatRequest>>,
) -> Result<Json<Value>, ApiErr> {
    let req = body.ok_or_else(|| err(StatusCode::BAD_REQUEST, "message is required"))?.0;
    let message = req.message.trim().to_string();
    if message.is_empty() || message.chars().count() > 2000 {
        return Err(err(StatusCode::BAD_REQUEST, "message must be 1-2000 characters"));
    }
    let row = fetch_row(&state, &id).await?;
    let status: String = row.get("status");
    if status == "rendering" {
        return Err(err(StatusCode::CONFLICT, "Job is rendering — revise after it finishes, or delete the job"));
    }
    let brief: String = row.get("brief");
    let caption_style: String = row.get("caption_style");
    let source_file: Option<String> = row.get("source_file");
    let existing_spec: Value = row.get::<Option<String>, _>("spec_json")
        .as_deref()
        .and_then(|s| serde_json::from_str::<Value>(s).ok())
        .filter(|v| v.is_object())
        .ok_or_else(|| err(StatusCode::CONFLICT, "Generate a spec first, then revise it here"))?;
    let mut history: Vec<Value> = row.get::<Option<String>, _>("plan_chat_json")
        .as_deref()
        .and_then(|s| serde_json::from_str::<Vec<Value>>(s).ok())
        .unwrap_or_default();

    let mut duration = existing_spec.get("durationInSeconds").and_then(|v| v.as_f64()).unwrap_or(8.0);
    if let Some(sf) = &source_file {
        if let Ok(p) = novaclip_worker::pipeline::download::get_video_duration(StdPath::new(sf)).await {
            if p > 0.0 { duration = p; }
        }
    }
    if duration <= 0.0 { duration = 8.0; }

    let source_title = match row.get::<Option<String>, _>("source_task_id") {
        Some(tid) => {
            let t: Option<String> = sqlx::query_scalar("SELECT source_title FROM tasks WHERE id = ?")
                .bind(&tid).fetch_optional(&state.db).await.ok().flatten();
            t.unwrap_or_default()
        }
        None => String::new(),
    };
    let transcript = transcript_context(
        &state,
        row.get::<Option<String>, _>("source_task_id").as_deref(),
        row.get::<Option<String>, _>("source_clip_id").as_deref(),
    ).await;
    let transcript_part = if transcript.is_empty() { "(none available)".to_string() } else { transcript };

    let convo: Vec<String> = history.iter().skip(history.len().saturating_sub(10)).filter_map(|m| {
        let role = m.get("role").and_then(|v| v.as_str())?;
        let text = m.get("text").and_then(|v| v.as_str())?;
        Some(format!("{}: {}", role, text))
    }).collect();

    let system = "You are a short-video design director revising an existing design spec with the user, over chat. \
        Return ONLY JSON: {\"reply\": string, \"spec\": {...}}. reply: a concise plain-language summary of exactly what you changed and why (2-5 short sentences; mention timings in seconds; say plainly if something requested is not supported). \
        spec: the FULL revised spec (not a diff) with these keys: hookTitle (string), hookUntilSec (number seconds), accentColor (#RRGGBB), titleColor (#RRGGBB), backgroundColor (#RRGGBB), captionStyle (one of pop|karaoke|beast|minimal|none), captions (array of {text,start,end} seconds within duration), lowerThird (null or {name,role,fromSec,toSec}), zoomSegments (array of {fromSec,toSec,scale}), callouts (array of {text,fromSec,toSec,x,y} with x,y fractions 0..1), shakeSegments (array of {fromSec,toSec}). \
        Keep fields the user did not ask to change exactly as they are. When a timestamped transcript is provided, base captions on its EXACT phrases and timestamps, and anchor zooms/callouts/lower-third to the moments described. No markdown, no extra keys in spec.";
    let user = format!(
        "brief={}\nsource_title={}\ndurationInSeconds={}\ncaptionStyle={}\ntranscript:\n{}\ncurrent spec:\n{}\nconversation so far:\n{}\nuser instruction:\n{}",
        brief,
        source_title,
        duration,
        caption_style,
        transcript_part,
        serde_json::to_string(&existing_spec).unwrap_or_default(),
        if convo.is_empty() { "(none)".to_string() } else { convo.join("\n") },
        message,
    );
    let env = gemini_json(&state, system, user).await?;
    let reply_raw = env.get("reply").and_then(|v| v.as_str()).unwrap_or("").trim().to_string();
    let reply = if reply_raw.is_empty() {
        "Plan updated — check the spec editor, then render stills to approve the look.".to_string()
    } else {
        truncate_chars(&reply_raw, 2000)
    };
    let raw_spec = env.get("spec").and_then(|v| v.as_object()).cloned()
        .ok_or_else(|| err(StatusCode::BAD_GATEWAY, "AI reply had no valid spec"))?;

    let mut obj = existing_spec.as_object().cloned()
        .ok_or_else(|| err(StatusCode::INTERNAL_SERVER_ERROR, "existing spec is not an object"))?;
    if !matches!(obj.get("warnings"), Some(Value::Array(_))) {
        obj.insert("warnings".into(), json!([]));
    }
    apply_ai_spec(&mut obj, &raw_spec, duration);
    if obj.get("captionStyle").and_then(|s| s.as_str()) == Some("none") {
        obj.insert("captions".into(), json!([]));
    }
    let spec = Value::Object(obj);
    let spec_str = serde_json::to_string(&spec).unwrap_or_default();

    history.push(json!({"role": "user", "text": message}));
    history.push(json!({"role": "assistant", "text": reply.clone()}));
    let chat_str = serde_json::to_string(&history).unwrap_or_default();

    sqlx::query("UPDATE design_jobs SET spec_json = ?, spec_source = 'chat', plan_chat_json = ?, stills_json = NULL, status = 'spec_ready', error = NULL, updated_at = datetime('now') WHERE id = ?")
        .bind(&spec_str)
        .bind(&chat_str)
        .bind(&id)
        .execute(&state.db)
        .await
        .map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;

    Ok(Json(json!({"job": fetch_job(&state, &id).await?, "reply": reply})))
}

fn basename_of(path: &str) -> Option<String> {
    StdPath::new(path).file_name().map(|n| n.to_string_lossy().to_string())
}

async fn design_post(state: &AppState, suffix: &str, body: Value) -> Result<Value, ApiErr> {
    let url = format!("{}{}", state.config.design_api_url.trim_end_matches('/'), suffix);
    let resp = reqwest::Client::new().post(&url)
        .json(&body)
        .timeout(std::time::Duration::from_secs(300))
        .send().await
        .map_err(|e| err(StatusCode::BAD_GATEWAY, format!("Design service error: {}", e)))?;
    let status = resp.status();
    let text = resp.text().await
        .map_err(|e| err(StatusCode::BAD_GATEWAY, format!("Design service read error: {}", e)))?;
    let v: Value = serde_json::from_str(&text).unwrap_or_else(|_| json!({"raw": text}));
    if !status.is_success() {
        let msg = v.get("error").and_then(|e| e.as_str()).map(|s| s.to_string())
            .unwrap_or_else(|| text.chars().take(500).collect());
        return Err(err(StatusCode::BAD_GATEWAY, msg));
    }
    Ok(v)
}

async fn set_job_error(state: &AppState, id: &str, msg: &str) {
    sqlx::query("UPDATE design_jobs SET error = ?, updated_at = datetime('now') WHERE id = ?")
        .bind(msg).bind(id).execute(&state.db).await.ok();
}

async fn render_stills(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<Value>, ApiErr> {
    let row = fetch_row(&state, &id).await?;
    let spec_str = row.get::<Option<String>, _>("spec_json")
        .ok_or_else(|| err(StatusCode::BAD_REQUEST, "Generate a spec first"))?;
    let spec: Value = serde_json::from_str(&spec_str).unwrap_or(Value::Null);
    if spec.is_null() {
        return Err(err(StatusCode::BAD_REQUEST, "Generate a spec first"));
    }
    let source_file = row.get::<Option<String>, _>("source_file");
    let duration = spec.get("durationInSeconds").and_then(|v| v.as_f64()).unwrap_or(10.0);
    let hook_until = spec.get("hookUntilSec").and_then(|v| v.as_f64()).unwrap_or(3.0);
    let mut times: Vec<f64> = Vec::new();
    for t in [0.5, (hook_until + 0.3).min((duration - 0.2).max(0.5)), (duration - 1.0).max(0.6)] {
        if !times.iter().any(|x| (x - t).abs() < 0.05) {
            times.push(t);
        }
    }
    let source_rel = match &source_file {
        Some(sf) => Some(stage_design_source(&state, sf).await?),
        None => None,
    };
    let mut files: Vec<String> = Vec::new();
    let mut results: Vec<Value> = Vec::new();
    for t in &times {
        let body = json!({
            "jobId": id,
            "timeSec": t,
            "props": spec,
            "sourceFileRel": source_rel,
        });
        match design_post(&state, "/still", body).await {
            Ok(v) => {
                let file = v.get("file").or_else(|| v.get("filename")).or_else(|| v.get("output"))
                    .or_else(|| v.get("path")).or_else(|| v.get("name"))
                    .and_then(|f| f.as_str()).map(|s| s.to_string())
                    .unwrap_or_else(|| format!("{}-{}.png", id, t));
                files.push(file.clone());
                results.push(json!({"file": file, "timeSec": t}));
            }
            Err(e) => {
                set_job_error(&state, &id, &err_msg(&e)).await;
                return Err(e);
            }
        }
    }
    let stills_str = serde_json::to_string(&files).unwrap_or_default();
    sqlx::query("UPDATE design_jobs SET stills_json = ?, status = 'stills_ready', updated_at = datetime('now') WHERE id = ?")
        .bind(&stills_str).bind(&id).execute(&state.db).await
        .map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    Ok(Json(json!({"job": fetch_job(&state, &id).await?, "stills": results})))
}

async fn start_render(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<Value>, ApiErr> {
    let row = fetch_row(&state, &id).await?;
    let status = row.get::<String, _>("status");
    if status != "spec_ready" && status != "stills_ready" {
        return Err(err(StatusCode::BAD_REQUEST, "Job must be spec_ready or stills_ready to render"));
    }
    let spec_str = row.get::<Option<String>, _>("spec_json")
        .ok_or_else(|| err(StatusCode::BAD_REQUEST, "Generate a spec first"))?;
    let spec: Value = serde_json::from_str(&spec_str).unwrap_or(Value::Null);
    let source_file = row.get::<Option<String>, _>("source_file");
    if state.config.design_render_mode.eq_ignore_ascii_case("github") {
        return start_render_github(&state, &id, &source_file).await;
    }
    let source_rel = match &source_file {
        Some(sf) => Some(stage_design_source(&state, sf).await?),
        None => None,
    };
    let body = json!({
        "jobId": id,
        "props": spec,
        "sourceFileRel": source_rel,
    });
    let v = match design_post(&state, "/render", body).await {
        Ok(v) => v,
        Err(e) => {
            set_job_error(&state, &id, &err_msg(&e)).await;
            return Err(e);
        }
    };
    if entry_error(&v).is_some() || v.get("status").and_then(|s| s.as_str()) == Some("error") {
        let msg = entry_error(&v).unwrap_or_else(|| "Render failed".to_string());
        set_job_error(&state, &id, &msg).await;
        sqlx::query("UPDATE design_jobs SET status = 'error', updated_at = datetime('now') WHERE id = ?")
            .bind(&id).execute(&state.db).await.ok();
        return Err(err(StatusCode::BAD_GATEWAY, msg));
    }
    let render_id = v.get("render_id").or_else(|| v.get("renderId")).or_else(|| v.get("id"))
        .and_then(|r| r.as_str()).map(|s| s.to_string())
        .unwrap_or_else(|| id.clone());
    let output_file = v.get("output_file").or_else(|| v.get("outputFile")).or_else(|| v.get("file"))
        .and_then(|f| f.as_str()).map(|s| s.to_string())
        .unwrap_or_else(|| format!("{}.mp4", id));
    sqlx::query("UPDATE design_jobs SET render_id = ?, output_file = ?, status = 'rendering', error = NULL, updated_at = datetime('now') WHERE id = ?")
        .bind(&render_id).bind(&output_file).bind(&id)
        .execute(&state.db).await
        .map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    Ok(Json(fetch_job(&state, &id).await?))
}

// ---------------------------------------------------------------------------
// GitHub Actions render dispatch (DESIGN_RENDER_MODE=github)
//
// Full-video renders run on GitHub-hosted runners (16GB RAM) instead of the
// 2GB VPS. The runner authenticates to the dispatch endpoints below with a
// short-lived GitHub OIDC JWT (repo public => no shared secrets in inputs).
// The first authenticated request binds the job to the workflow run_id from
// the token claims; later requests must present the same run_id.

#[derive(serde::Deserialize)]
struct GhOidcClaims {
    iss: String,
    #[allow(dead_code)]
    aud: Value,
    #[allow(dead_code)]
    exp: i64,
    repository: String,
    run_id: Value,
}

const GH_OIDC_ISSUER: &str = "https://token.actions.githubusercontent.com";
const GH_OIDC_AUDIENCE: &str = "novaclip-design";

async fn verify_dispatch_oidc(
    state: &AppState,
    headers: &HeaderMap,
    job_id: &str,
) -> Result<String, ApiErr> {
    let unauthorized = |msg: &str| err(StatusCode::UNAUTHORIZED, msg.to_string());
    let token = headers
        .get(axum::http::header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
        .ok_or_else(|| unauthorized("missing bearer token"))?
        .to_string();
    let header = jsonwebtoken::decode_header(&token).map_err(|_| unauthorized("bad token"))?;
    let kid = header.kid.ok_or_else(|| unauthorized("token has no kid"))?;

    // Fetch GitHub's JWKS and pick the signing key by kid.
    // NOTE: jwks_uri from the discovery doc is /.well-known/jwks (no .json).
    let jwks: Value = reqwest::Client::new()
        .get(format!("{}/.well-known/jwks", GH_OIDC_ISSUER))
        .header("User-Agent", "novaclip-vps-dispatch")
        .timeout(std::time::Duration::from_secs(15))
        .send().await
        .map_err(|_| unauthorized("failed to fetch OIDC keys"))?
        .json().await
        .map_err(|_| unauthorized("bad OIDC keys response"))?;
    let jwk_value = jwks.get("keys").and_then(|k| k.as_array())
        .and_then(|keys| keys.iter().find(|k| {
            k.get("kid").and_then(|v| v.as_str()) == Some(kid.as_str())
        }))
        .ok_or_else(|| unauthorized("unknown signing key"))?
        .clone();
    let jwk: jsonwebtoken::jwk::Jwk = serde_json::from_value(jwk_value)
        .map_err(|_| unauthorized("bad signing key"))?;
    let key = jsonwebtoken::DecodingKey::from_jwk(&jwk)
        .map_err(|_| unauthorized("bad signing key"))?;
    let mut validation = jsonwebtoken::Validation::new(jsonwebtoken::Algorithm::RS256);
    validation.validate_exp = true;
    validation.validate_aud = true;
    validation.set_audience(&[GH_OIDC_AUDIENCE]);
    let data = jsonwebtoken::decode::<GhOidcClaims>(&token, &key, &validation)
        .map_err(|_| unauthorized("token verification failed"))?;
    let claims = data.claims;
    if claims.iss != GH_OIDC_ISSUER {
        return Err(unauthorized("wrong issuer"));
    }
    if claims.repository != state.config.github_repo {
        return Err(unauthorized("wrong repository"));
    }
    let run_id = match &claims.run_id {
        Value::Number(n) => n.to_string(),
        Value::String(s) => s.clone(),
        _ => return Err(unauthorized("token has no run_id")),
    };

    let row = fetch_row(state, job_id).await?;
    if row.get::<Option<String>, _>("render_mode").as_deref() != Some("github") {
        return Err(err(StatusCode::NOT_FOUND, "no GitHub dispatch for this job"));
    }
    if row.get::<String, _>("status") != "rendering" {
        return Err(err(StatusCode::CONFLICT, "job is not rendering"));
    }
    match row.get::<Option<String>, _>("gh_run_id") {
        Some(existing) if existing != run_id => {
            return Err(err(StatusCode::FORBIDDEN, "run_id mismatch for this job"));
        }
        Some(_) => {}
        None => {
            let url = format!(
                "https://github.com/{}/actions/runs/{}",
                state.config.github_repo, run_id
            );
            sqlx::query("UPDATE design_jobs SET gh_run_id = ?, gh_run_url = ?, updated_at = datetime('now') WHERE id = ?")
                .bind(&run_id).bind(&url).bind(job_id)
                .execute(&state.db).await.ok();
        }
    }
    Ok(run_id)
}

fn sanitize_job_id(id: &str) -> String {
    id.chars().filter(|c| c.is_alphanumeric() || *c == '-').collect()
}

async fn dispatch_spec(
    State(state): State<AppState>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> Result<Json<Value>, ApiErr> {
    verify_dispatch_oidc(&state, &headers, &id).await?;
    let row = fetch_row(&state, &id).await?;
    let spec_str = row.get::<Option<String>, _>("spec_json")
        .ok_or_else(|| err(StatusCode::NOT_FOUND, "no spec for job"))?;
    let spec: Value = serde_json::from_str(&spec_str)
        .map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    Ok(Json(spec))
}

async fn dispatch_source(
    State(state): State<AppState>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> Result<impl axum::response::IntoResponse, ApiErr> {
    verify_dispatch_oidc(&state, &headers, &id).await?;
    let row = fetch_row(&state, &id).await?;
    let source_file = row.get::<Option<String>, _>("source_file")
        .ok_or_else(|| err(StatusCode::CONFLICT, "job has no source file"))?;
    if !StdPath::new(&source_file).exists() {
        return Err(err(StatusCode::NOT_FOUND, "source file missing on VPS"));
    }
    let basename = StdPath::new(&source_file)
        .file_name().map(|n| n.to_string_lossy().to_string())
        .unwrap_or_else(|| "source.mp4".to_string())
        .replace('"', "");
    let file = tokio::fs::File::open(&source_file).await
        .map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    let body = axum::body::Body::from_stream(tokio_util::io::ReaderStream::new(file));
    let disp = HeaderValue::try_from(format!("attachment; filename=\"{}\"", basename))
        .unwrap_or_else(|_| HeaderValue::from_static("attachment"));
    Ok(axum::response::Response::builder()
        .status(StatusCode::OK)
        .header(axum::http::header::CONTENT_TYPE, "application/octet-stream")
        .header(axum::http::header::CONTENT_DISPOSITION, disp)
        .body(body)
        .map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?)
}

async fn dispatch_output(
    State(state): State<AppState>,
    Path(id): Path<String>,
    headers: HeaderMap,
    body: axum::body::Body,
) -> Result<Json<Value>, ApiErr> {
    use futures::StreamExt as _;
    use tokio::io::AsyncWriteExt as _;
    verify_dispatch_oidc(&state, &headers, &id).await?;
    let safe = sanitize_job_id(&id);
    let renders_dir = StdPath::new(&state.config.design_data_dir).join("outputs").join("renders");
    tokio::fs::create_dir_all(&renders_dir).await
        .map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    let tmp_path = renders_dir.join(format!("{}.mp4.tmp", safe));
    let final_path = renders_dir.join(format!("{}.mp4", safe));
    let mut file = tokio::fs::File::create(&tmp_path).await
        .map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    let mut stream = body.into_data_stream();
    let mut total: u64 = 0;
    while let Some(chunk) = stream.next().await {
        let chunk = match chunk {
            Ok(c) => c,
            Err(e) => {
                drop(file);
                tokio::fs::remove_file(&tmp_path).await.ok();
                return Err(err(StatusCode::BAD_REQUEST, format!("upload aborted: {}", e)));
            }
        };
        total += chunk.len() as u64;
        file.write_all(&chunk).await
            .map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    }
    file.flush().await.ok();
    drop(file);
    if total == 0 {
        tokio::fs::remove_file(&tmp_path).await.ok();
        return Err(err(StatusCode::BAD_REQUEST, "empty upload"));
    }
    tokio::fs::rename(&tmp_path, &final_path).await
        .map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    sqlx::query("UPDATE design_jobs SET status = 'done', error = NULL, output_file = ?, updated_at = datetime('now') WHERE id = ?")
        .bind(format!("{}.mp4", safe)).bind(&id)
        .execute(&state.db).await
        .map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    Ok(Json(json!({"ok": true, "bytes": total})))
}

async fn start_render_github(
    state: &AppState,
    id: &str,
    source_file: &Option<String>,
) -> Result<Json<Value>, ApiErr> {
    if state.config.github_dispatch_token.is_empty() {
        return Err(err(
            StatusCode::BAD_GATEWAY,
            "GitHub render mode is on but GITHUB_DISPATCH_TOKEN is not configured on the VPS",
        ));
    }
    if let Some(sf) = source_file {
        if !StdPath::new(sf).exists() {
            return Err(err(StatusCode::NOT_FOUND, format!("source file not found: {}", sf)));
        }
    }
    let repo = &state.config.github_repo;
    let api_base = state.config.design_github_api_base.trim_end_matches('/');
    let url = format!(
        "https://api.github.com/repos/{}/actions/workflows/render-design.yml/dispatches",
        repo
    );
    let resp = reqwest::Client::new()
        .post(&url)
        .bearer_auth(&state.config.github_dispatch_token)
        .header("User-Agent", "novaclip-vps-dispatch")
        .header("Accept", "application/vnd.github+json")
        .header("X-GitHub-Api-Version", "2022-11-28")
        .json(&json!({
            "ref": "main",
            "inputs": {"job_id": id, "api_base": api_base, "ref": "diet"},
        }))
        .timeout(std::time::Duration::from_secs(60))
        .send().await
        .map_err(|e| err(StatusCode::BAD_GATEWAY, format!("GitHub dispatch request failed: {}", e)))?;
    if !resp.status().is_success() {
        let status = resp.status();
        let text = resp.text().await.unwrap_or_default();
        let text: String = text.chars().take(300).collect();
        tracing::warn!("GitHub workflow dispatch failed ({}): {}", status, text);
        return Err(err(StatusCode::BAD_GATEWAY, format!("GitHub dispatch failed ({}): {}", status, text)));
    }
    // gh_run_id is bound later from the runner's OIDC claims (the dispatch
    // API returns no run id); poll_github_render reports "queued" until then.
    sqlx::query("UPDATE design_jobs SET render_id = ?, render_mode = 'github', gh_run_id = NULL, gh_run_url = NULL, output_file = ?, status = 'rendering', error = NULL, updated_at = datetime('now') WHERE id = ?")
        .bind(Uuid::new_v4().to_string())
        .bind(format!("{}.mp4", sanitize_job_id(id)))
        .bind(id)
        .execute(&state.db).await
        .map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    Ok(Json(fetch_job(state, id).await?))
}

async fn gh_get_json(state: &AppState, url: String) -> Option<Value> {
    reqwest::Client::new()
        .get(&url)
        .bearer_auth(&state.config.github_dispatch_token)
        .header("User-Agent", "novaclip-vps-dispatch")
        .header("Accept", "application/vnd.github+json")
        .header("X-GitHub-Api-Version", "2022-11-28")
        .timeout(std::time::Duration::from_secs(30))
        .send().await.ok()?.json::<Value>().await.ok()
}

async fn poll_github_render(
    state: &AppState,
    id: &str,
    gh_run_id: Option<String>,
    updated_at: &str,
) -> Option<Value> {
    let run_id = match gh_run_id {
        Some(r) if !r.trim().is_empty() => r,
        _ => {
            // Runner binds gh_run_id on its first OIDC-authenticated request.
            // If it never appears, the runner died before contacting us.
            let stale = chrono::NaiveDateTime::parse_from_str(updated_at, "%Y-%m-%d %H:%M:%S")
                .map(|t| chrono::Utc::now().naive_utc().signed_duration_since(t).num_minutes() > 15)
                .unwrap_or(false);
            if stale {
                let msg = "GitHub render never started (no run bound within 15 min); check Actions runs for render-design".to_string();
                sqlx::query("UPDATE design_jobs SET status = 'error', error = ?, updated_at = datetime('now') WHERE id = ?")
                    .bind(&msg).bind(id).execute(&state.db).await.ok();
                return None;
            }
            return Some(json!({"pct": 0, "stage": "Queued on GitHub…"}));
        }
    };
    if state.config.github_dispatch_token.is_empty() {
        return Some(json!({"pct": 0, "stage": "Rendering on GitHub…"}));
    }
    let repo = &state.config.github_repo;
    let final_url = format!("https://github.com/{}/actions/runs/{}", repo, run_id);
    let run = gh_get_json(state, format!(
        "https://api.github.com/repos/{}/actions/runs/{}",
        repo, run_id
    )).await?;
    let run_status = run.get("status").and_then(|v| v.as_str()).unwrap_or("").to_string();
    if run_status == "completed" {
        let conclusion = run.get("conclusion").and_then(|v| v.as_str()).unwrap_or("").to_string();
        if conclusion == "success" {
            // Ingest normally flips the job to done before the run ends; if
            // it is still rendering long after completion, the upload failed.
            let stale = chrono::NaiveDateTime::parse_from_str(updated_at, "%Y-%m-%d %H:%M:%S")
                .map(|t| chrono::Utc::now().naive_utc().signed_duration_since(t).num_minutes() > 10)
                .unwrap_or(false);
            if stale {
                sqlx::query("UPDATE design_jobs SET status = 'error', error = ?, updated_at = datetime('now') WHERE id = ?")
                    .bind(format!("GitHub render finished without delivering output: {}", final_url))
                    .bind(id).execute(&state.db).await.ok();
                return None;
            }
            return Some(json!({"pct": 0, "stage": "Finishing upload from GitHub…"}));
        }
        let msg = format!("GitHub render run failed ({}): {}", conclusion, final_url);
        sqlx::query("UPDATE design_jobs SET status = 'error', error = ?, updated_at = datetime('now') WHERE id = ?")
            .bind(&msg).bind(id).execute(&state.db).await.ok();
        return None;
    }
    if run_status == "in_progress" {
        // Best-effort current step name for the progress label.
        let mut stage = "Rendering on GitHub…".to_string();
        if let Some(jobs) = gh_get_json(state, format!(
            "https://api.github.com/repos/{}/actions/runs/{}/jobs?per_page=10",
            repo, run_id
        )).await {
            if let Some(steps) = jobs.get("jobs").and_then(|j| j.as_array()).and_then(|a| a.first())
                .and_then(|j| j.get("steps")).and_then(|s| s.as_array())
            {
                if let Some(step) = steps.iter().find(|s| s.get("status").and_then(|v| v.as_str()) == Some("in_progress"))
                    .and_then(|s| s.get("name")).and_then(|v| v.as_str())
                {
                    stage = format!("GitHub: {}", step);
                }
            }
        }
        return Some(json!({"pct": 0, "stage": stage}));
    }
    Some(json!({"pct": 0, "stage": "Queued on GitHub…"}))
}

fn entry_error(v: &Value) -> Option<String> {
    v.get("error").and_then(|e| e.as_str()).map(|s| s.to_string())
}

async fn serve_design_file(
    State(state): State<AppState>,
    Path((_id, filename)): Path<(String, String)>,
    headers: HeaderMap,
) -> Result<impl axum::response::IntoResponse, ApiErr> {
    let lower = filename.to_lowercase();
    if !(lower.ends_with(".png") || lower.ends_with(".mp4")) {
        return Err(err(StatusCode::NOT_FOUND, "Filename must end in .png or .mp4"));
    }
    if filename.contains('/') || filename.contains('\\') || filename.contains("..") {
        return Err(err(StatusCode::NOT_FOUND, "Invalid filename"));
    }
    let base = StdPath::new(&state.config.design_data_dir).join("outputs");
    let candidates = [base.join("stills").join(&filename), base.join("renders").join(&filename)];
    let path = candidates.into_iter().find(|p| p.exists())
        .ok_or_else(|| err(StatusCode::NOT_FOUND, "File not found"))?;
    let total = tokio::fs::metadata(&path).await
        .map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?
        .len();
    // Parse a single-range "bytes=start-end" header (also suffix / open-ended).
    let range: Option<(u64, u64)> = if total == 0 {
        None
    } else {
        headers.get(axum::http::header::RANGE)
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.strip_prefix("bytes="))
            .and_then(|v| v.split(',').next())
            .and_then(|range| {
                let mut parts = range.splitn(2, '-');
                let start_s = parts.next()?.trim();
                let end_s = parts.next()?.trim();
                if start_s.is_empty() {
                    // Suffix range: last N bytes.
                    let suffix: u64 = end_s.parse().ok()?;
                    if suffix == 0 { return None; }
                    let start = total.saturating_sub(suffix);
                    Some((start, total - 1))
                } else {
                    let start: u64 = start_s.parse().ok()?;
                    let end: u64 = if end_s.is_empty() {
                        total - 1
                    } else {
                        end_s.parse().ok()?
                    };
                    let end = end.min(total - 1);
                    if start >= total || end < start { None } else { Some((start, end)) }
                }
            })
    };
    let (status, start, length) = match range {
        Some((s, e)) => (StatusCode::PARTIAL_CONTENT, s, e - s + 1),
        None => (StatusCode::OK, 0u64, total),
    };
    let mut file = tokio::fs::File::open(&path).await
        .map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    if start > 0 {
        file.seek(SeekFrom::Start(start)).await
            .map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    }
    let stream = tokio_util::io::ReaderStream::new(file.take(length));
    let body = axum::body::Body::from_stream(stream);
    let content_type: HeaderValue = if lower.ends_with(".png") {
        HeaderValue::from_static("image/png")
    } else {
        HeaderValue::from_static("video/mp4")
    };
    let content_disp = HeaderValue::try_from(format!("inline; filename=\"{}\"", filename))
        .unwrap_or_else(|_| HeaderValue::from_static("inline"));
    let mut builder = axum::response::Response::builder()
        .status(status)
        .header(axum::http::header::CONTENT_TYPE, content_type)
        .header(axum::http::header::CONTENT_DISPOSITION, content_disp)
        .header(axum::http::header::ACCEPT_RANGES, "bytes")
        .header(axum::http::header::CONTENT_LENGTH, length);
    if status == StatusCode::PARTIAL_CONTENT {
        builder = builder.header(
            axum::http::header::CONTENT_RANGE,
            format!("bytes {}-{}/{}", start, start + length - 1, total),
        );
    }
    builder.body(body)
        .map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))
}

async fn list_sources(State(state): State<AppState>) -> Result<Json<Value>, ApiErr> {
    let tasks = sqlx::query("SELECT id, source_title, source_type FROM tasks WHERE status = 'completed' ORDER BY created_at DESC LIMIT 20")
        .fetch_all(&state.db)
        .await
        .map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    let mut out: Vec<Value> = Vec::new();
    for t in &tasks {
        let task_id = t.get::<String, _>("id");
        let clips = sqlx::query("SELECT id, filename, duration FROM generated_clips WHERE task_id = ? ORDER BY clip_order ASC")
            .bind(&task_id)
            .fetch_all(&state.db)
            .await
            .map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
        let clip_vals: Vec<Value> = clips.iter().map(|c| json!({
            "clip_id": c.get::<String, _>("id"),
            "filename": c.get::<String, _>("filename"),
            "duration": c.get::<f64, _>("duration"),
        })).collect();
        out.push(json!({
            "task_id": task_id,
            "title": t.get::<Option<String>, _>("source_title").unwrap_or_default(),
            "source_type": t.get::<String, _>("source_type"),
            "clips": clip_vals,
        }));
    }
    Ok(Json(json!(out)))
}
