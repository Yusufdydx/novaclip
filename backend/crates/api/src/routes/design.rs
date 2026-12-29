use axum::{
    extract::{Path, State},
    http::{HeaderValue, StatusCode},
    routing::{delete, get, post},
    Json, Router,
};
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
        .route("/design/jobs/{id}/stills", post(render_stills))
        .route("/design/jobs/{id}/render", post(start_render))
        .route("/design/{id}/file/{filename}", get(serve_design_file))
        .route("/design/sources", get(list_sources))
}

const JOB_COLUMNS: &str = "id, source_mode, source_task_id, source_clip_id, source_url, source_file, brief, caption_style, quality, status, spec_json, stills_json, render_id, output_file, error, created_at, updated_at";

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
        _ => "pop",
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
        .timeout(std::time::Duration::from_secs(30))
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
        if let Some(rid) = render_id {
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

fn clamp_timing(obj: &mut Map<String, Value>, start_key: &str, end_key: &str, duration: f64) {
    let start = obj.get(start_key).and_then(|v| v.as_f64()).unwrap_or(0.0).clamp(0.0, duration);
    let mut end = obj.get(end_key).and_then(|v| v.as_f64()).unwrap_or(duration).clamp(0.0, duration);
    if end <= start {
        end = (start + 0.1).min(duration).max(start);
        if end <= start {
            obj.insert(start_key.to_string(), json!(start));
            obj.insert(end_key.to_string(), json!(end));
            return;
        }
    }
    obj.insert(start_key.to_string(), json!(start));
    obj.insert(end_key.to_string(), json!(end));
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

fn sanitize_segments(raw: &Value, duration: f64) -> Option<Value> {
    let arr = raw.as_array()?;
    let mut out: Vec<Value> = Vec::new();
    for item in arr {
        let Some(obj) = item.as_object() else { continue };
        let mut o = obj.clone();
        for (sk, ek) in [("start", "end"), ("fromSec", "toSec")] {
            if o.contains_key(sk) && o.contains_key(ek) {
                clamp_timing(&mut o, sk, ek, duration);
                out.push(Value::Object(o));
                break;
            }
        }
    }
    if out.is_empty() { None } else { Some(json!(out)) }
}

async fn generate_spec(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<Value>, ApiErr> {
    let row = fetch_row(&state, &id).await?;
    let brief = row.get::<String, _>("brief");
    let caption_style = row.get::<String, _>("caption_style");
    let quality = row.get::<String, _>("quality");
    let source_mode = row.get::<String, _>("source_mode");
    let source_file = row.get::<Option<String>, _>("source_file");
    let source_task_id = row.get::<Option<String>, _>("source_task_id");

    let mut duration = 8.0;
    if let Some(sf) = &source_file {
        let probed = novaclip_worker::pipeline::download::get_video_duration(StdPath::new(sf)).await.unwrap_or(0.0);
        duration = if probed > 0.0 { probed } else { 10.0 };
    }
    let (height, width) = quality_dims(&quality);

    let hook_title = {
        let first = brief.lines().map(|l| l.trim()).find(|l| !l.is_empty()).unwrap_or("");
        let first = first.split(['.', '!', '?']).next().unwrap_or("").trim();
        if first.is_empty() { "HOOK".to_string() } else { truncate_chars(first, 60) }
    };
    let captions: Vec<Value> = {
        let words: Vec<&str> = brief.split_whitespace().collect();
        if words.is_empty() {
            vec![json!({"text": "Hello", "start": 0.2, "end": 0.8})]
        } else {
            words.iter().enumerate().map(|(i, w)| {
                let start = 0.2 + i as f64 * 0.4;
                let end = (start + 0.35).min(duration).max(start);
                json!({"text": w, "start": start, "end": end})
            }).collect()
        }
    };
    let source_src = source_file.as_ref().map(|s| {
        StdPath::new(s).file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| s.clone())
    });
    let mut spec = json!({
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
        "captions": captions,
        "lowerThird": Value::Null,
        "zoomSegments": json!([]),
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
        backgroundColor (#RRGGBB), captionStyle (one of pop|karaoke|beast|minimal), \
        captions (array of {text,start,end} seconds within duration), \
        lowerThird (null or {name,role,fromSec,toSec}), zoomSegments (array of {start,end} seconds). \
        No markdown, no extra keys.";
    let user = format!(
        "mode={}\nbrief={}\nsource_title={}\ndurationInSeconds={}\nwidth={} height={} (quality {})\ncaptionStyle={}",
        source_mode, brief, source_title, duration, width, height, quality, caption_style
    );
    let mut spec_source = "fallback";
    if let Ok(gemini) = gemini_json(&state, system, user).await {
        if let Some(g) = gemini.as_object() {
            spec_source = "gemini";
            let obj = spec.as_object_mut().expect("spec object");
            if let Some(v) = g.get("hookTitle").and_then(|v| v.as_str()) {
                if !v.trim().is_empty() { obj.insert("hookTitle".into(), json!(truncate_chars(v.trim(), 120))); }
            }
            if let Some(v) = g.get("hookUntilSec").and_then(|v| v.as_f64()) {
                obj.insert("hookUntilSec".into(), json!(v.clamp(0.5, duration)));
            }
            for key in ["accentColor", "titleColor", "backgroundColor"] {
                if let Some(v) = g.get(key).and_then(|v| v.as_str()) {
                    if v.starts_with('#') && v.len() <= 32 { obj.insert(key.into(), json!(v)); }
                }
            }
            if let Some(v) = g.get("captionStyle").and_then(|v| v.as_str()) {
                let s = whitelist_caption_style(Some(v));
                obj.insert("captionStyle".into(), json!(s));
            }
            if let Some(v) = g.get("captions") {
                if let Some(c) = sanitize_captions(v, duration) { obj.insert("captions".into(), c); }
            }
            match g.get("lowerThird") {
                Some(Value::Null) => { obj.insert("lowerThird".into(), Value::Null); }
                Some(lt) if lt.is_object() => {
                    let mut o = lt.as_object().cloned().unwrap_or_default();
                    if o.get("name").and_then(|v| v.as_str()).is_some() && o.get("role").and_then(|v| v.as_str()).is_some() {
                        if o.contains_key("fromSec") && o.contains_key("toSec") {
                            clamp_timing(&mut o, "fromSec", "toSec", duration);
                        }
                        obj.insert("lowerThird".into(), Value::Object(o));
                    }
                }
                _ => {}
            }
            if let Some(v) = g.get("zoomSegments") {
                if let Some(z) = sanitize_segments(v, duration) { obj.insert("zoomSegments".into(), z); }
            }
        }
    }

    // Design service resolves the source via sourceFileRel basename search.
    spec["sourceSrc"] = Value::Null;
    let spec_str = serde_json::to_string(&spec).unwrap_or_default();
    sqlx::query("UPDATE design_jobs SET spec_json = ?, status = 'spec_ready', error = NULL, updated_at = datetime('now') WHERE id = ?")
        .bind(&spec_str)
        .bind(&id)
        .execute(&state.db)
        .await
        .map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;

    Ok(Json(json!({"job": fetch_job(&state, &id).await?, "spec_source": spec_source})))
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
    let source_rel = source_file.as_deref().and_then(basename_of);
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
    let source_rel = source_file.as_deref().and_then(basename_of);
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

fn entry_error(v: &Value) -> Option<String> {
    v.get("error").and_then(|e| e.as_str()).map(|s| s.to_string())
}

async fn serve_design_file(
    State(state): State<AppState>,
    Path((_id, filename)): Path<(String, String)>,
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
    let file = tokio::fs::File::open(&path).await
        .map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    let stream = tokio_util::io::ReaderStream::new(file);
    let body = axum::body::Body::from_stream(stream);
    let content_type: HeaderValue = if lower.ends_with(".png") {
        HeaderValue::from_static("image/png")
    } else {
        HeaderValue::from_static("video/mp4")
    };
    let content_disp = HeaderValue::try_from(format!("inline; filename=\"{}\"", filename))
        .unwrap_or_else(|_| HeaderValue::from_static("inline"));
    Ok((
        [
            (axum::http::header::CONTENT_TYPE, content_type),
            (axum::http::header::CONTENT_DISPOSITION, content_disp),
        ],
        body,
    ))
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
