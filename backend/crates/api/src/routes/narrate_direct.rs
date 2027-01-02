use axum::{
    extract::{Path, Query, State},
    routing::{get, patch, post},
    Json, Router,
};
use axum::http::StatusCode;
use serde::Deserialize;
use serde_json::{json, Value};
use uuid::Uuid;

use crate::state::AppState;

pub fn narrate_direct_router() -> Router<AppState> {
    Router::new()
        .route("/narrate-direct/jobs", post(create_job))
        .route("/narrate-direct/jobs/{id}/plan", get(get_plan).post(retry_plan))
        .route("/narrate-direct/jobs/{id}/edl", patch(patch_edl))
        .route("/narrate-direct/jobs/{id}/render", post(render_job))
        .route("/narrate-direct/jobs/{id}/correction", post(submit_correction))
        .route("/narrate-direct/jobs/{id}/moments/{idx}/chat", post(moment_chat))
        .route("/narrate-direct/jobs/{id}/moments/{idx}/apply-proposal", post(apply_moment_proposal))
        .route("/narrate-direct/jobs/{id}/defects/chat", post(defect_chat))
        .route("/narrate-direct/jobs/{id}/defects/apply-resolution", post(apply_defect_resolution))
        .route("/narrate-direct/jobs/{id}/frame", get(evidence_frame))
        .route("/narrate-direct/jobs/{id}/segment-bundle", get(segment_bundle))
        .route("/narrate-direct/jobs/{id}/job-bundle", get(job_bundle))
        .route("/narrate-direct/jobs/{id}/export-drive", post(export_drive_start))
        .route("/narrate-direct/jobs/{id}/export-drive/{export_id}/status", get(export_drive_status))
        .route("/narrate-direct/jobs/{id}/export-drive/{export_id}/cancel", post(export_drive_cancel))
        .route("/narrate-direct/jobs/{id}/import-drive-tracking", post(import_drive_tracking))
        .route("/narrate-direct/kaggle-bundle/{token}", get(kaggle_bundle_download))
        .route("/narrate-direct/jobs/{id}/kaggle-track", post(kaggle_track_start))
        .route("/narrate-direct/jobs/{id}/kaggle-track/status", get(kaggle_track_status))
        .route("/narrate-direct/jobs/{id}/agent/explain", post(agent_explain))
}

/// Rough download-size estimate per quality cap (disk-gate sizing).
pub fn estimated_download_bytes(quality: &str) -> u64 {
    match quality {
        "480" => 200_000_000,
        "720" => 350_000_000,
        "1080" => 600_000_000,
        "1440" => 900_000_000,
        "2160" => 2_000_000_000,
        "best" => 2_500_000_000,
        _ => 1_400_000_000,
    }
}

#[derive(Deserialize)]
struct CreateJobRequest {
    url: String,
    /// upload:// ref from POST /media/upload (field "video"), or a bare filename.
    vo_ref: String,
    script_text: Option<String>,
    source_quality: Option<String>,
    aspect_ratio: Option<String>,
    crop_position: Option<String>,
    layout: Option<String>,
    add_subtitles: Option<bool>,
    caption_template: Option<String>,
    font_family: Option<String>,
    font_size: Option<i32>,
    font_color: Option<String>,
    highlight_color: Option<String>,
    caption_animation: Option<String>,
    caption_pos_x: Option<f64>,
    caption_pos_y: Option<f64>,
    gemini_key: Option<String>,
    deepgram_key: Option<String>,
    branding: Option<Value>,
}

async fn create_job(
    State(state): State<AppState>,
    Json(req): Json<CreateJobRequest>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    let url = req.url.trim().to_string();
    if !(url.starts_with("http://") || url.starts_with("https://")) {
        return Err((StatusCode::BAD_REQUEST, Json(json!({"error": "url must be an http(s) YouTube link"}))));
    }
    if req.vo_ref.trim().is_empty() {
        return Err((StatusCode::BAD_REQUEST, Json(json!({"error": "vo_ref is required (upload the narration audio via /media/upload first)"}))));
    }
    let aspect_ratio = match req.aspect_ratio.as_deref() {
        Some("1:1") => "1:1",
        Some("16:9") => "16:9",
        Some("4:3") => "4:3",
        Some("original") => "original",
        _ => "9:16",
    };
    let crop_position = match req.crop_position.as_deref() {
        Some("left") => "left",
        Some("right") => "right",
        Some("auto") => "auto",
        Some("ai") => "ai",
        Some("colab") => "colab",
        _ => "center",
    };
    let layout = match req.layout.as_deref() {
        Some("split") => "split",
        Some("split_tb") => "split_tb",
        Some("auto") => "auto",
        Some("auto_tb") => "auto_tb",
        _ => "single",
    };
    let source_quality = match req.source_quality.as_deref() {
        Some("480") => "480",
        Some("720") => "720",
        Some("1080") => "1080",
        Some("1440") => "1440",
        Some("2160") => "2160",
        _ => "best",
    };
    let _estimated_bytes = estimated_download_bytes(source_quality);
    let task_id = Uuid::new_v4();
    let id_str = task_id.to_string();
    let gemini_key = req.gemini_key.clone().filter(|k| !k.trim().is_empty())
        .unwrap_or_else(|| state.config.gemini_api_key.clone());
    let deepgram_key = req.deepgram_key.clone().filter(|k| !k.trim().is_empty())
        .unwrap_or_else(|| state.config.deepgram_api_key.clone());

    sqlx::query(
        r#"INSERT INTO tasks
           (id, source_url, source_title, source_type, aspect_ratio, crop_position, source_quality,
            num_clips, font_family, font_size, font_color, caption_template, add_subtitles,
            include_broll, processing_mode, cut_long_pauses, pause_threshold_ms, remove_filler_words,
            filtered_words, gemini_api_key, deepgram_api_key, stt_provider, auto_vertical_reframe,
            reframe_preset, reframe_frame_skip, reframe_layout, speaker_active_switch, split_divider,
            originality_boost, translate_language, highlight_color, caption_animation, auto_emojis,
            watermark_position, watermark_opacity, llm_provider, caption_pos_x, caption_pos_y)
           VALUES (?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?)"#,
    )
    .bind(&id_str)
    .bind(&url)
    .bind(&url)
    .bind("narrate-direct")
    .bind(aspect_ratio)
    .bind(crop_position)
    .bind(source_quality)
    .bind(1i32)
    .bind(req.font_family.as_deref().unwrap_or("THEBOLDFONT"))
    .bind(req.font_size.unwrap_or(80).clamp(12, 200))
    .bind(req.font_color.as_deref().unwrap_or("#FFFFFF"))
    .bind(req.caption_template.as_deref().unwrap_or("default"))
    .bind(if req.add_subtitles.unwrap_or(true) { 1 } else { 0 })
    .bind(0)
    .bind("fast")
    .bind(0)
    .bind(900)
    .bind(0)
    .bind("[]")
    .bind(&gemini_key)
    .bind(&deepgram_key)
    .bind("deepgram")
    .bind(0)
    .bind("")
    .bind(1)
    .bind(layout)
    .bind(0)
    .bind(0)
    .bind("none")
    .bind("")
    .bind(req.highlight_color.as_deref().unwrap_or("#FFE000"))
    .bind(req.caption_animation.as_deref().unwrap_or("word_pop"))
    .bind(0)
    .bind("top_right")
    .bind(0.8f64)
    .bind("gemini-3.1-flash-lite")
    .bind(req.caption_pos_x.unwrap_or(0.5).clamp(0.05, 0.95))
    .bind(req.caption_pos_y.unwrap_or(-1.0))
    .execute(&state.db)
    .await
    .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({"error": e.to_string()}))))?;

    sqlx::query(
        "INSERT INTO narrate_direct_plans (task_id, vo_path, script_text, branding_json, status) VALUES (?, ?, ?, ?, 'planning')",
    )
    .bind(&id_str)
    .bind(req.vo_ref.trim())
    .bind(req.script_text.as_deref().unwrap_or(""))
    .bind(req.branding.as_ref().map(|b| serde_json::to_string(b).unwrap_or_default()).unwrap_or_else(|| "{}".to_string()))
    .execute(&state.db)
    .await
    .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({"error": e.to_string()}))))?;

    // Name the task from the real YouTube title right after submit (non-blocking:
    // yt-dlp metadata fetch in the background, only while source_title is still
    // the raw URL placeholder). The worker re-checks before deriving filenames.
    {
        let db = state.db.clone();
        let tid = id_str.clone();
        let placeholder = url.clone();
        let src = url.clone();
        tokio::spawn(async move {
            if let Some(t) = novaclip_worker::pipeline::download::fetch_video_title(&src).await {
                let _ = sqlx::query(
                    "UPDATE tasks SET source_title = ? WHERE id = ? AND source_title = ?",
                )
                .bind(&t)
                .bind(&tid)
                .bind(&placeholder)
                .execute(&db)
                .await;
            }
        });
    }

    match state.job_tx.send(task_id).await {
        Ok(()) => Ok(Json(json!({"task_id": id_str, "message": "Direct narration job created and queued"}))),
        Err(_) => Err((StatusCode::SERVICE_UNAVAILABLE, Json(json!({"error": "Worker not available"})))),
    }
}

type PlanRowOut = (
    Option<String>, Option<String>, Option<String>, Option<String>, Option<String>,
    Option<String>, Option<String>, Option<String>, Option<String>, Option<String>, Option<String>,
    i64,
);

async fn load_side(state: &AppState, id: &str) -> Result<PlanRowOut, (StatusCode, Json<Value>)> {
    sqlx::query_as(
        "SELECT status, source_path, vo_path, source_sentences_json, script_alignment_json, segment_plan_json, defects_json, matches_json, edl_json, provider_error_json, script_text, edl_version FROM narrate_direct_plans WHERE task_id = ?",
    )
    .bind(id)
    .fetch_optional(&state.db)
    .await
    .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({"error": e.to_string()}))))?
    .ok_or_else(|| (StatusCode::NOT_FOUND, Json(json!({"error": "Direct job not found"}))))
}

fn parse_json(s: &Option<String>) -> Value {
    s.as_deref()
        .and_then(|t| serde_json::from_str::<Value>(t).ok())
        .unwrap_or(Value::Null)
}

async fn get_plan(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    let (status, _source_path, _vo_path, sentences, alignment, segment_plan, defects, matches, edl, provider_error, _script, edl_version) =
        load_side(&state, &id).await?;
    let task: Option<(String, i32, Option<String>)> = sqlx::query_as(
        "SELECT status, progress, progress_message FROM tasks WHERE id = ?",
    )
    .bind(&id)
    .fetch_optional(&state.db)
    .await
    .ok()
    .flatten();
    let (task_status, progress, progress_message) = task.unwrap_or_default();
    let defect_chat_raw: Option<String> = sqlx::query_scalar(
        "SELECT defect_chat_json FROM narrate_direct_plans WHERE task_id = ?",
    ).bind(&id).fetch_optional(&state.db).await.ok().flatten().flatten();
    let vo_sentences_raw: Option<String> = sqlx::query_scalar(
        "SELECT vo_sentences_json FROM narrate_direct_plans WHERE task_id = ?",
    ).bind(&id).fetch_optional(&state.db).await.ok().flatten().flatten();
    let aligned_raw: Option<String> = sqlx::query_scalar(
        "SELECT aligned_texts_json FROM narrate_direct_plans WHERE task_id = ?",
    ).bind(&id).fetch_optional(&state.db).await.ok().flatten().flatten();
    Ok(Json(json!({
        "task_id": id,
        "status": status,
        "task_status": task_status,
        "progress": progress,
        "progress_message": progress_message,
        "edl_version": edl_version,
        "source_sentences": parse_json(&sentences),
        "script_alignment": parse_json(&alignment),
        "segment_plan": parse_json(&segment_plan),
        "defects": parse_json(&defects),
        "matches": parse_json(&matches),
        "edl": parse_json(&edl),
        "provider_error": parse_json(&provider_error),
        "defect_chat": parse_json(&defect_chat_raw),
        "vo_sentences": parse_json(&vo_sentences_raw),
        "aligned_texts": parse_json(&aligned_raw),
    })))
}

#[derive(Deserialize)]
struct PatchEdlRequest {
    edl: Value,
}

async fn patch_edl(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(req): Json<PatchEdlRequest>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    if req.edl["segments"].as_array().is_none() {
        return Err((StatusCode::BAD_REQUEST, Json(json!({"error": "edl.segments array is required"}))));
    }
    // validate evidence ranges are sane (whole sentences live worker-side;
    // here we only enforce ordering + the cap on stored ranges). The actual
    // cut stays at 20s (worker + frontend); validation allows 21s as FLOAT
    // TOLERANCE only — the frontend recomputes ends as `start + 20`, which
    // in f64 can be 20.000000000000004s and must not false-reject the save.
    if let Some(segs) = req.edl["segments"].as_array() {
        for seg in segs {
            if seg["type"] == "evidence" {
                let st = seg["source_start"].as_f64().unwrap_or(0.0);
                let en = seg["source_end"].as_f64().unwrap_or(0.0);
                if en <= st {
                    return Err((StatusCode::BAD_REQUEST, Json(json!({"error": "evidence segment end must be after start"}))));
                }
                if en - st > 21.0 {
                    return Err((StatusCode::BAD_REQUEST, Json(json!({"error": "evidence segment exceeds the 20s cap"}))));
                }
            }
        }
    }
    let _ = load_side(&state, &id).await?;
    let updated = sqlx::query(
        "UPDATE narrate_direct_plans SET edl_json=?, edl_version=edl_version+1, status='ready', updated_at=datetime('now') WHERE task_id=? RETURNING edl_version",
    )
    .bind(serde_json::to_string(&req.edl).unwrap_or_default())
    .bind(&id)
    .fetch_one(&state.db)
    .await
    .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({"error": e.to_string()}))))?;
    use sqlx::Row;
    let version: i64 = updated.try_get("edl_version").unwrap_or(0);
    Ok(Json(json!({"task_id": id, "edl_version": version, "message": "EDL updated"})))
}

async fn enqueue_render(state: &AppState, id: &str) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    let (_status, _sp, _vp, _sent, _align, _segplan, defects, _matches, edl_raw, _perr, _script, _ver) =
        load_side(state, id).await?;
    let defects_v = parse_json(&defects);
    if let Some(arr) = defects_v.as_array() {
        if arr.iter().any(|d| d["blocking"].as_bool() == Some(true)) {
            return Err((StatusCode::CONFLICT, Json(json!({
                "error": "Blocking defects present — fix the recording (needs_rerecord) before rendering",
                "defects": defects_v,
            }))));
        }
    }
    let edl_v = parse_json(&edl_raw);
    if let Some(segs) = edl_v["segments"].as_array() {
        let unacked: Vec<Value> = segs.iter()
            .filter(|s| s["type"] == "evidence")
            .filter(|s| s["confidence"].as_f64().unwrap_or(1.0) < 0.65 && s["acked"].as_bool() != Some(true))
            .map(|s| s["instruction_index"].clone())
            .collect();
        if !unacked.is_empty() {
            return Err((StatusCode::CONFLICT, Json(json!({
                "error": "Unacknowledged low-confidence evidence segments must be reviewed first",
                "unacked_instructions": unacked,
            }))));
        }
    } else {
        return Err((StatusCode::CONFLICT, Json(json!({"error": "No EDL yet — run planning first"}))));
    }
    sqlx::query(
        "UPDATE narrate_direct_plans SET status='render', updated_at=datetime('now') WHERE task_id=?",
    )
    .bind(id)
    .execute(&state.db)
    .await
    .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({"error": e.to_string()}))))?;
    sqlx::query(
        "UPDATE tasks SET status='queued', progress=0, progress_message='Rendering…', cancel_requested=0, error_message=NULL, completed_at=NULL, updated_at=datetime('now') WHERE id=?",
    )
    .bind(id)
    .execute(&state.db)
    .await
    .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({"error": e.to_string()}))))?;
    let uid: Uuid = id.parse().map_err(|_| (StatusCode::BAD_REQUEST, Json(json!({"error": "invalid task id"}))))?;
    state.job_tx.send(uid).await
        .map_err(|_| (StatusCode::SERVICE_UNAVAILABLE, Json(json!({"error": "Worker not available"}))))?;
    Ok(Json(json!({"task_id": id, "message": "Render queued"})))
}

async fn render_job(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    enqueue_render(&state, &id).await
}

#[derive(Deserialize)]
struct CorrectionRequest {
    instruction_index: usize,
    text: String,
}

/// Save a per-bracket user correction (transcript-mishearing guidance) and
/// re-queue planning. Checkpointed brackets with a match are kept; only
/// unmatched brackets re-run Call B with the correction in the prompt.
/// Timestamps are never touched — corrections are a text-layer fix (P2/D7).
async fn submit_correction(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(req): Json<CorrectionRequest>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    let text = req.text.trim().to_string();
    if text.is_empty() || text.chars().count() > 2000 {
        return Err((StatusCode::BAD_REQUEST, Json(json!({"error": "Correction text must be 1-2000 characters"}))));
    }
    let (_status, _sp, _vp, _ss, _sa, _seg, _defects, matches_raw, _edl, _pe, _script, _ver) = load_side(&state, &id).await?;
    let mut matches: Vec<Value> = matches_raw.as_deref()
        .and_then(|s| serde_json::from_str::<Vec<Value>>(s).ok())
        .unwrap_or_default();
    if matches.iter().any(|m| m["instruction_index"].as_u64() == Some(req.instruction_index as u64) && m["source_start"].is_number()) {
        return Err((StatusCode::CONFLICT, Json(json!({"error": "This moment already matched — no correction needed"}))));
    }
    matches.retain(|m| m["instruction_index"].as_u64() != Some(req.instruction_index as u64));
    matches.push(json!({"instruction_index": req.instruction_index, "user_correction": text}));
    sqlx::query(
        "UPDATE narrate_direct_plans SET matches_json=?, status='planning', provider_error_json=NULL, updated_at=datetime('now') WHERE task_id=?",
    )
    .bind(serde_json::to_string(&matches).unwrap_or_default())
    .bind(&id)
    .execute(&state.db)
    .await
    .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({"error": e.to_string()}))))?;
    sqlx::query(
        "UPDATE tasks SET status='queued', progress=0, progress_message='Re-planning with your correction…', cancel_requested=0, error_message=NULL, completed_at=NULL, updated_at=datetime('now') WHERE id=?",
    )
    .bind(&id)
    .execute(&state.db)
    .await
    .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({"error": e.to_string()}))))?;
    let uid: Uuid = id.parse().map_err(|_| (StatusCode::BAD_REQUEST, Json(json!({"error": "invalid task id"}))))?;
    state.job_tx.send(uid).await
        .map_err(|_| (StatusCode::SERVICE_UNAVAILABLE, Json(json!({"error": "Worker not available"}))))?;
    Ok(Json(json!({"task_id": id, "message": "Correction saved; planning re-queued"})))
}


// ---------- Moment chat: conversational fix for one evidence bracket ----------

async fn gemini_json_chat(
    state: &AppState,
    system: &str,
    user: String,
) -> Result<Value, (StatusCode, Json<Value>)> {
    let key = std::env::var("GEMINI_API_KEY").ok().filter(|k| !k.trim().is_empty())
        .or_else(|| if state.config.gemini_api_key.trim().is_empty() { None } else { Some(state.config.gemini_api_key.clone()) })
        .ok_or_else(|| (StatusCode::BAD_REQUEST, Json(json!({"error": "Gemini API key required"}))))?;
    let model = std::env::var("GEMINI_MODEL").unwrap_or_else(|_| "gemini-3.1-flash-lite".into());
    let body = json!({
        "systemInstruction": {"parts": [{"text": system}]},
        "contents": [{"role": "user", "parts": [{"text": user}]}],
        "generationConfig": {"temperature": 0.3, "maxOutputTokens": 2048, "responseMimeType": "application/json"}
    });
    let url = format!("https://generativelanguage.googleapis.com/v1beta/models/{}:generateContent", model);
    let resp = reqwest::Client::new()
        .post(&url)
        .header("x-goog-api-key", &key)
        .json(&body)
        .timeout(std::time::Duration::from_secs(90))
        .send()
        .await
        .map_err(|e| (StatusCode::BAD_GATEWAY, Json(json!({"error": format!("Gemini error: {}", e)}))))?;
    let text = resp.text().await
        .map_err(|e| (StatusCode::BAD_GATEWAY, Json(json!({"error": format!("Gemini read error: {}", e)}))))?;
    let parsed: Value = serde_json::from_str(&text).unwrap_or(json!({}));
    if let Some(err) = parsed.get("error") {
        return Err((StatusCode::BAD_GATEWAY, Json(json!({"error": format!("Gemini error: {}", err)}))));
    }
    let content = parsed.pointer("/candidates/0/content/parts/0/text").and_then(|v| v.as_str()).unwrap_or("")
        .trim().trim_start_matches("```json").trim_start_matches("```").trim_end_matches("```").trim().to_string();
    serde_json::from_str(&content)
        .map_err(|e| (StatusCode::BAD_GATEWAY, Json(json!({"error": format!("Parse error: {} — raw: {}", e, content.chars().take(300).collect::<String>())}))))
}

fn fmt_mmss(secs: f64) -> String {
    let s = secs.max(0.0) as u64;
    format!("{}:{:02}", s / 60, s % 60)
}

fn moment_entry_mut<'a>(matches: &'a mut Vec<Value>, idx: usize) -> &'a mut Value {
    if let Some(pos) = matches.iter().position(|m| m["instruction_index"].as_u64() == Some(idx as u64)) {
        return &mut matches[pos];
    }
    matches.push(json!({"instruction_index": idx, "chat": []}));
    matches.last_mut().unwrap()
}

async fn save_matches(state: &AppState, id: &str, matches: &Vec<Value>) -> Result<(), (StatusCode, Json<Value>)> {
    sqlx::query("UPDATE narrate_direct_plans SET matches_json=?, updated_at=datetime('now') WHERE task_id=?")
        .bind(serde_json::to_string(matches).map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({"error": e.to_string()}))))?)
        .bind(id)
        .execute(&state.db)
        .await
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({"error": e.to_string()}))))?;
    Ok(())
}

async fn requeue_planning(state: &AppState, id: &str, message: &str) -> Result<(), (StatusCode, Json<Value>)> {
    sqlx::query("UPDATE narrate_direct_plans SET status='planning', provider_error_json=NULL, updated_at=datetime('now') WHERE task_id=?")
        .bind(id).execute(&state.db).await
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({"error": e.to_string()}))))?;
    sqlx::query("UPDATE tasks SET status='queued', progress=0, progress_message=?, cancel_requested=0, error_message=NULL, completed_at=NULL, updated_at=datetime('now') WHERE id=?")
        .bind(message).bind(id).execute(&state.db).await
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({"error": e.to_string()}))))?;
    let uid: Uuid = id.parse().map_err(|_| (StatusCode::BAD_REQUEST, Json(json!({"error": "invalid task id"}))))?;
    state.job_tx.send(uid).await
        .map_err(|_| (StatusCode::SERVICE_UNAVAILABLE, Json(json!({"error": "Worker not available"}))))?;
    Ok(())
}

#[derive(Deserialize)]
struct MomentChatRequest { message: String }

async fn moment_chat(
    State(state): State<AppState>,
    Path((id, idx_raw)): Path<(String, String)>,
    Json(req): Json<MomentChatRequest>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    let idx: usize = idx_raw.parse().map_err(|_| (StatusCode::BAD_REQUEST, Json(json!({"error": "invalid moment index"}))))?;
    let message = req.message.trim().to_string();
    if message.is_empty() || message.chars().count() > 2000 {
        return Err((StatusCode::BAD_REQUEST, Json(json!({"error": "Message must be 1-2000 characters"}))));
    }
    let (_st, _sp, _vp, sentences_raw, _sa, _seg, defects_raw, matches_raw, edl_raw, _pe, _script, _ver) = load_side(&state, &id).await?;
    let sentences: Vec<Value> = parse_json(&sentences_raw).as_array().cloned().unwrap_or_default();
    if sentences.is_empty() {
        return Err((StatusCode::CONFLICT, Json(json!({"error": "Source transcript not available yet — run planning first"}))));
    }
    let mut matches: Vec<Value> = matches_raw.as_deref().and_then(|s| serde_json::from_str::<Vec<Value>>(s).ok()).unwrap_or_default();
    let defects: Vec<Value> = parse_json(&defects_raw).as_array().cloned().unwrap_or_default();
    let edl = parse_json(&edl_raw);

    // Instruction text for this bracket (best available source).
    let entry_snapshot = matches.iter().find(|m| m["instruction_index"].as_u64() == Some(idx as u64)).cloned().unwrap_or(json!({}));
    let mut instruction_text = entry_snapshot["instruction_text"].as_str().unwrap_or("").to_string();
    if instruction_text.is_empty() {
        if let Some(segs) = edl["segments"].as_array() {
            for seg in segs {
                if seg["instruction_index"].as_u64() == Some(idx as u64) {
                    instruction_text = seg["instruction_text"].as_str().unwrap_or("").to_string();
                    break;
                }
            }
        }
    }
    if instruction_text.is_empty() {
        for d in &defects {
            if d["instruction_index"].as_u64() == Some(idx as u64) {
                let msg = d["message"].as_str().unwrap_or("");
                if let Some(q1) = msg.find('"') {
                    if let Some(q2) = msg[q1 + 1..].find('"') {
                        instruction_text = msg[q1 + 1..q1 + 1 + q2].to_string();
                    }
                }
                break;
            }
        }
    }

    let cur_matched = entry_snapshot["matched_text"].as_str().unwrap_or("");
    let cur_ss = entry_snapshot["start_sentence"].as_u64();
    let cur_es = entry_snapshot["end_sentence"].as_u64();
    let cur_conf = entry_snapshot["confidence"].as_f64();
    let cur_reasoning = entry_snapshot["reasoning"].as_str().unwrap_or("");
    let last_proposal = entry_snapshot["chat"].as_array()
        .and_then(|c| c.iter().rev().find(|m| m["proposal"].is_object()))
        .map(|m| m["proposal"].clone());

    // Transcript window: around the current match (or last proposal), else
    // the sentences most overlapping the instruction wording.
    let win_center: Option<usize> = cur_ss.map(|v| v as usize).or_else(|| last_proposal.as_ref().and_then(|p| p["start_sentence"].as_u64()).map(|v| v as usize));
    let window: Vec<&Value> = match win_center {
        Some(c) => sentences.iter().filter(|s| {
            let i = s["index"].as_u64().unwrap_or(0) as usize;
            i + 12 >= c && i <= c.saturating_add(40)
        }).collect(),
        None => {
            let words: Vec<String> = instruction_text.to_lowercase().split(|ch: char| !ch.is_alphanumeric())
                .filter(|w| w.len() > 3).map(|w| w.to_string()).collect();
            let mut scored: Vec<(usize, &Value)> = sentences.iter().filter_map(|s| {
                let i = s["index"].as_u64().unwrap_or(0) as usize;
                let text = s["text"].as_str().unwrap_or("").to_lowercase();
                let score = words.iter().filter(|w| text.contains(w.as_str())).count();
                if score > 0 { Some((score, s)) } else { None }
            }).collect();
            scored.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1["index"].as_u64().unwrap_or(0).cmp(&b.1["index"].as_u64().unwrap_or(0))));
            scored.truncate(30);
            scored.sort_by_key(|(_, s)| s["index"].as_u64().unwrap_or(0));
            scored.into_iter().map(|(_, s)| s).collect()
        }
    };
    let listing: Vec<String> = window.iter().map(|s| {
        format!("[{}] {} {}", s["index"].as_u64().unwrap_or(0), fmt_mmss(s["start"].as_f64().unwrap_or(0.0)), s["text"].as_str().unwrap_or(""))
    }).collect();

    let history: Vec<Value> = entry_snapshot["chat"].as_array().cloned().unwrap_or_default().iter().rev().take(12).rev().cloned().collect();
    let history_text: Vec<String> = history.iter().map(|m| {
        format!("{}: {}", m["role"].as_str().unwrap_or("user"), m["text"].as_str().unwrap_or(""))
    }).collect();

    let system = "You help fix ONE moment of a narrated video edit. The user speaks instructions between 'clip clip clip' markers; for each instruction the system must find the exact source-video moment it describes. You are chatting with the user about THIS one moment. Reply with ONLY JSON: {\"reply\": string, \"proposal\": null | {\"found\": bool, \"start_sentence\": int, \"end_sentence\": int, \"confidence\": 0..1, \"matched_text\": string, \"reasoning\": string}}. Sentence indices MUST come from the transcript list given. matched_text MUST copy the cited sentences VERBATIM, shortest span (at most ~240 chars), never whole long sentences. The transcript may mishear names/words — trust the user's corrections about the real wording. If the right span is in the list, propose it (found=true). If it is not in the list (list is a window, not the whole transcript), set proposal=null and in reply say what you need (e.g. an approximate timestamp or the exact words spoken) and where you would look next. Keep reply short and concrete: explain what is wrong with the current match, if anything.";
    let user = format!(
        "INSTRUCTION (what the user said):\n{}\n\nCURRENT MATCH: {}\nstart_sentence: {:?}, end_sentence: {:?}, confidence: {:?}, reasoning: {}\n\nLAST PROPOSAL IN CHAT: {}\n\nCHAT SO FAR:\n{}\n\nUSER MESSAGE:\n{}\n\nTRANSCRIPT WINDOW (partial — sentences near the current match or best keyword hits):\n{}",
        instruction_text,
        if cur_matched.is_empty() { "none (moment not found yet)".to_string() } else { format!("\"{}\"", cur_matched) },
        cur_ss, cur_es, cur_conf, cur_reasoning,
        last_proposal.as_ref().map(|p| p.to_string()).unwrap_or_else(|| "null".to_string()),
        if history_text.is_empty() { "(none)".to_string() } else { history_text.join("\n") },
        message,
        listing.join("\n")
    );
    let v = gemini_json_chat(&state, system, user).await?;
    let reply = v["reply"].as_str().unwrap_or("").trim().to_string();
    let reply = if reply.is_empty() { "(no reply)".to_string() } else { reply };

    // Validate any proposal against the sentence index space.
    let mut proposal: Value = json!(null);
    if let Some(p) = v["proposal"].as_object() {
        let ss = p["start_sentence"].as_u64();
        let es = p["end_sentence"].as_u64();
        let max_idx = sentences.iter().map(|s| s["index"].as_u64().unwrap_or(0)).max().unwrap_or(0);
        if let (Some(ss), Some(es)) = (ss, es) {
            if ss <= es && es <= max_idx {
                let mut matched_text = p["matched_text"].as_str().unwrap_or("").trim().to_string();
                if matched_text.is_empty() || matched_text.chars().count() > 400 {
                    matched_text = sentences.iter()
                        .filter(|s| { let i = s["index"].as_u64().unwrap_or(0); i >= ss && i <= es })
                        .map(|s| s["text"].as_str().unwrap_or(""))
                        .collect::<Vec<_>>().join(" ");
                    if matched_text.chars().count() > 400 { matched_text = matched_text.chars().take(400).collect(); }
                }
                proposal = json!({
                    "found": p["found"].as_bool().unwrap_or(true),
                    "start_sentence": ss, "end_sentence": es,
                    "confidence": p["confidence"].as_f64().unwrap_or(0.0),
                    "matched_text": matched_text,
                    "reasoning": p["reasoning"].as_str().unwrap_or(""),
                });
            }
        }
    }

    let now = chrono::Utc::now().to_rfc3339();
    let entry = moment_entry_mut(&mut matches, idx);
    if entry["chat"].as_array().is_none() { entry["chat"] = json!([]); }
    if let Some(arr) = entry["chat"].as_array_mut() {
        arr.push(json!({"role": "user", "text": message.clone(), "ts": now}));
        arr.push(json!({"role": "assistant", "text": reply.clone(), "proposal": proposal.clone(), "ts": now}));
    }
    let chat_out = entry["chat"].clone();
    save_matches(&state, &id, &matches).await?;
    Ok(Json(json!({"chat": chat_out, "proposal": proposal, "reply": reply, "instruction_index": idx})))
}

#[derive(Deserialize)]
struct ApplyProposalRequest {
    proposal: Option<Value>,
}

async fn apply_moment_proposal(
    State(state): State<AppState>,
    Path((id, idx_raw)): Path<(String, String)>,
    Json(req): Json<ApplyProposalRequest>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    let idx: usize = idx_raw.parse().map_err(|_| (StatusCode::BAD_REQUEST, Json(json!({"error": "invalid moment index"}))))?;
    let (_st, _sp, _vp, sentences_raw, _sa, _seg, _def, matches_raw, _edl, _pe, _script, _ver) = load_side(&state, &id).await?;
    let sentences: Vec<Value> = parse_json(&sentences_raw).as_array().cloned().unwrap_or_default();
    let max_idx = sentences.iter().map(|s| s["index"].as_u64().unwrap_or(0)).max().unwrap_or(0);
    let mut matches: Vec<Value> = matches_raw.as_deref().and_then(|s| serde_json::from_str::<Vec<Value>>(s).ok()).unwrap_or_default();
    let entry_snapshot = matches.iter().find(|m| m["instruction_index"].as_u64() == Some(idx as u64)).cloned().unwrap_or(json!({}));
    let proposal: Value = match req.proposal.clone() {
        Some(p) => p,
        None => entry_snapshot["chat"].as_array()
            .and_then(|c| c.iter().rev().find(|m| m["proposal"].is_object()))
            .map(|m| m["proposal"].clone())
            .unwrap_or(json!(null)),
    };
    let ss = proposal["start_sentence"].as_u64();
    let es = proposal["end_sentence"].as_u64();
    let (ss, es) = match (ss, es) {
        (Some(a), Some(b)) if a <= b && b <= max_idx => (a, b),
        _ => return Err((StatusCode::BAD_REQUEST, Json(json!({"error": "No valid proposal to apply — chat with the AI first so it proposes a moment, or pass a proposal with start/end sentences"})))),
    };
    let mut matched_text = proposal["matched_text"].as_str().unwrap_or("").trim().to_string();
    if matched_text.is_empty() {
        matched_text = sentences.iter()
            .filter(|s| { let i = s["index"].as_u64().unwrap_or(0); i >= ss && i <= es })
            .map(|s| s["text"].as_str().unwrap_or(""))
            .collect::<Vec<_>>().join(" ");
    }
    let last_user = entry_snapshot["chat"].as_array()
        .and_then(|c| c.iter().rev().find(|m| m["role"].as_str() == Some("user")))
        .and_then(|m| m["text"].as_str()).unwrap_or("");
    let correction = format!(
        "USER-APPROVED MOMENT from chat (authoritative): use source sentences {}..={} — \"{}\".{}",
        ss, es, matched_text,
        if last_user.is_empty() { String::new() } else { format!(" User's guidance: {}", last_user) }
    );
    let entry = moment_entry_mut(&mut matches, idx);
    let chat_keep = entry["chat"].clone();
    let keep: Vec<(&str, Value)> = [
        ("instruction_index", json!(idx)),
        ("chat", chat_keep),
        ("user_correction", json!(correction)),
    ].to_vec();
    *entry = json!({});
    for (k2, v2) in keep { entry[k2] = v2; }
    // Clearing source_start/start_sentence/etc. makes the planner re-run
    // Call B for THIS bracket only, with the approved span as authoritative
    // correction. Matched brackets keep their checkpoints untouched.
    save_matches(&state, &id, &matches).await?;
    requeue_planning(&state, &id, "Re-planning this moment with the approved proposal…").await?;
    Ok(Json(json!({"ok": true, "instruction_index": idx, "applied": {"start_sentence": ss, "end_sentence": es, "matched_text": matched_text}})))
}


// ---------- Defect chat: explain + resolve blocking defects conversationally ----------

async fn load_defect_chat(state: &AppState, id: &str) -> Result<Value, (StatusCode, Json<Value>)> {
    let raw: Option<String> = sqlx::query_scalar("SELECT defect_chat_json FROM narrate_direct_plans WHERE task_id = ?")
        .bind(id).fetch_optional(&state.db).await
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({"error": e.to_string()}))))?
        .flatten();
    Ok(raw.as_deref().and_then(|t| serde_json::from_str::<Value>(t).ok()).unwrap_or_else(|| json!({"chats": {}, "waived": {}})))
}

async fn save_defect_chat(state: &AppState, id: &str, v: &Value, defects_patch: Option<&Value>) -> Result<(), (StatusCode, Json<Value>)> {
    let chat_s = serde_json::to_string(v).map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({"error": e.to_string()}))))?;
    match defects_patch {
        Some(dv) => {
            let def_s = serde_json::to_string(dv).map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({"error": e.to_string()}))))?;
            sqlx::query("UPDATE narrate_direct_plans SET defect_chat_json=?, defects_json=?, updated_at=datetime('now') WHERE task_id=?")
                .bind(chat_s).bind(def_s).bind(id).execute(&state.db).await
                .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({"error": e.to_string()}))))?;
        }
        None => {
            sqlx::query("UPDATE narrate_direct_plans SET defect_chat_json=?, updated_at=datetime('now') WHERE task_id=?")
                .bind(chat_s).bind(id).execute(&state.db).await
                .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({"error": e.to_string()}))))?;
        }
    }
    Ok(())
}

fn waivable_action(code: &str, action: Option<&str>) -> Option<String> {
    match code {
        "SCRIPT_AUDIO_MARKER_MISMATCH" => Some("waive_script_marker_mismatch".to_string()),
        "UNCLOSED_INTERVAL" => {
            match action {
                Some("close_at_eof") => Some("close_at_eof".to_string()),
                _ => Some("drop_unclosed_tail".to_string()),
            }
        }
        _ => None,
    }
}

#[derive(Deserialize)]
struct DefectChatRequest { code: String, message: String }

async fn defect_chat(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(req): Json<DefectChatRequest>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    let code = req.code.trim().to_string();
    if code.is_empty() || code.len() > 80 {
        return Err((StatusCode::BAD_REQUEST, Json(json!({"error": "defect code is required"}))));
    }
    let message = req.message.trim().to_string();
    if message.is_empty() || message.chars().count() > 2000 {
        return Err((StatusCode::BAD_REQUEST, Json(json!({"error": "Message must be 1-2000 characters"}))));
    }
    let (_st, _sp, _vp, _ss, _sa, _seg, defects_raw, _matches, edl_raw, provider_error_raw, _script, _ver) = load_side(&state, &id).await?;
    let defects = parse_json(&defects_raw);
    let provider_error = parse_json(&provider_error_raw);
    let edl = parse_json(&edl_raw);
    let mut dc = load_defect_chat(&state, &id).await?;
    let history: Vec<Value> = dc["chats"][&code].as_array().cloned().unwrap_or_default().iter().rev().take(12).rev().cloned().collect();
    let history_text: Vec<String> = history.iter().map(|m| format!("{}: {}", m["role"].as_str().unwrap_or("user"), m["text"].as_str().unwrap_or(""))).collect();
    let this_defect = defects.as_array().and_then(|a| a.iter().find(|d| d["code"].as_str() == Some(code.as_str())).cloned()).unwrap_or(json!(null));
    let seg_count = edl["segments"].as_array().map(|a| a.len()).unwrap_or(0);
    let ev_count = edl["segments"].as_array().map(|a| a.iter().filter(|s2| s2["type"].as_str() == Some("evidence")).count()).unwrap_or(0);

    let system = "You help the user resolve ONE blocking defect in a Narrate Direct job (voice narration with 'clip clip clip' instruction markers; everything between marker pairs is an instruction replaced by the exact source moment; everything outside is kept narration). Reply with ONLY JSON: {\"reply\": string, \"proposal\": null | {\"action\": string, \"label\": string}}. Rules: explain in plain English what is wrong, what will be lost/won by each fix, and propose an action ONLY when the user can safely approve it now. Allowed actions by defect: SCRIPT_AUDIO_MARKER_MISMATCH -> waive_script_marker_mismatch (audio markers rule; pasted script marker count mismatch is ignored; script still cleans names/numbers). UNCLOSED_INTERVAL -> drop_unclosed_tail (final unclosed instruction and anything after it is excluded — the current plan already does this) OR close_at_eof (treat end of audio as the closing marker so the last instruction's moment is kept; narration spoken after that instruction is then inside the interval and lost). MARKER_NOT_FOUND and PROVIDER_ERROR -> proposal must be null: guide re-record / retry / config steps, never invent a fix. Never claim you can edit or recover audio. Keep reply short and concrete.";
    let user = format!(
        "DEFECT CODE: {}\nTHIS DEFECT: {}\nALL DEFECTS (current): {}\nPROVIDER ERROR (if any): {}\nPLAN SUMMARY: {} segments total, {} evidence moments; estimated duration {}s.\nALREADY WAIVED: {}\nCHAT SO FAR:\n{}\nUSER MESSAGE:\n{}",
        code,
        this_defect.to_string(),
        defects.to_string(),
        if provider_error.is_null() { "none".to_string() } else { provider_error.to_string() },
        seg_count, ev_count, edl["estimated_duration"].as_f64().unwrap_or(0.0),
        dc["waived"].to_string(),
        if history_text.is_empty() { "(none)".to_string() } else { history_text.join("\n") },
        message
    );
    let v = gemini_json_chat(&state, system, user).await?;
    let reply = v["reply"].as_str().unwrap_or("").trim().to_string();
    let reply = if reply.is_empty() { "(no reply)".to_string() } else { reply };
    // Validate proposed action for this defect code.
    let mut proposal: Value = json!(null);
    if let Some(p) = v["proposal"].as_object() {
        let act = p["action"].as_str().unwrap_or("");
        if let Some(valid) = waivable_action(&code, Some(act)) {
            if valid == act {
                proposal = json!({
                    "action": valid,
                    "label": p["label"].as_str().unwrap_or(""),
                });
            }
        }
    }
    let now = chrono::Utc::now().to_rfc3339();
    if dc["chats"].as_object().is_none() { dc["chats"] = json!({}); }
    if dc["chats"][&code].as_array().is_none() { dc["chats"][&code] = json!([]); }
    if let Some(arr) = dc["chats"][&code].as_array_mut() {
        arr.push(json!({"role": "user", "text": message.clone(), "ts": now}));
        arr.push(json!({"role": "assistant", "text": reply.clone(), "proposal": proposal.clone(), "ts": now}));
    }
    let chat_out = dc["chats"][&code].clone();
    save_defect_chat(&state, &id, &dc, None).await?;
    Ok(Json(json!({"chat": chat_out, "proposal": proposal, "reply": reply, "code": code, "defect_chat": dc})))
}

#[derive(Deserialize)]
struct ApplyResolutionRequest { code: String, action: Option<String> }

async fn apply_defect_resolution(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(req): Json<ApplyResolutionRequest>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    let code = req.code.trim().to_string();
    let action = waivable_action(&code, req.action.as_deref())
        .ok_or_else(|| (StatusCode::BAD_REQUEST, Json(json!({"error": format!("Defect {} cannot be waived/resolved from chat — there is no safe automatic fix", code)}))))?;
    let mode = if code == "SCRIPT_AUDIO_MARKER_MISMATCH" { "waive".to_string() } else { action.clone() };
    let (_st, _sp, _vp, _ss, _sa, _seg, defects_raw, _m, _edl, _pe, _script, _ver) = load_side(&state, &id).await?;
    let mut dc = load_defect_chat(&state, &id).await?;
    if dc["waived"].as_object().is_none() { dc["waived"] = json!({}); }
    dc["waived"][&code] = json!(mode);
    // Demote immediately in stored defects so render unblocks; worker keeps
    // the waiver on re-plan (close_at_eof needs the rebuild to add the interval).
    let mut defects = parse_json(&defects_raw);
    if let Some(arr) = defects.as_array_mut() {
        for d in arr.iter_mut() {
            if d["code"].as_str() == Some(code.as_str()) {
                d["blocking"] = json!(false);
                d["waived"] = json!(true);
            }
        }
    }
    save_defect_chat(&state, &id, &dc, Some(&defects)).await?;
    requeue_planning(&state, &id, "Re-planning with the approved defect resolution…").await?;
    Ok(Json(json!({"ok": true, "code": code, "action": action, "mode": mode, "defect_chat": dc})))
}

/// One JPEG frame from the retained SOURCE video at fraction t through an
/// evidence segment — for the Custom drag-crop UI (never from a cut clip).
async fn evidence_frame(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Query(params): Query<std::collections::HashMap<String, String>>,
) -> Result<impl axum::response::IntoResponse, (StatusCode, Json<Value>)> {
    let (status, source_path, _vo, _ss, _sa, _seg, _def, _m, edl_raw, _pe, _script, _ver) = load_side(&state, &id).await?;
    let _ = status;
    let source = source_path.ok_or_else(|| (StatusCode::NOT_FOUND, Json(json!({"error": "Source video no longer available on server (deleted or expired) — Custom placement unavailable; L/C/R still work."}))))?;
    let source_pb = std::path::PathBuf::from(&source);
    if !source_pb.exists() {
        return Err((StatusCode::NOT_FOUND, Json(json!({"error": "Source video no longer available on server (deleted or expired) — Custom placement unavailable; L/C/R still work."}))));
    }
    let seg_idx: usize = params.get("seg").and_then(|v| v.parse().ok()).ok_or_else(|| (StatusCode::BAD_REQUEST, Json(json!({"error": "seg query param required"}))))?;
    let t: f64 = params.get("t").and_then(|v| v.parse::<f64>().ok()).unwrap_or(0.5).clamp(0.0, 1.0);
    let edl: Value = edl_raw.as_deref().and_then(|s| serde_json::from_str(s).ok()).unwrap_or(Value::Null);
    let seg = edl["segments"].as_array().and_then(|segs| segs.iter().find(|s| s["type"] == "evidence" && s["instruction_index"].as_u64() == Some(seg_idx as u64)))
        .ok_or_else(|| (StatusCode::NOT_FOUND, Json(json!({"error": "Evidence segment not found in plan"}))))?
        .clone();
    let ss = seg["source_start"].as_f64().unwrap_or(0.0);
    let en = seg["source_end"].as_f64().unwrap_or(ss);
    let at = ss + t * (en - ss).max(0.0);
    let pct = (t * 100.0).round() as i32;
    let cache_dir = std::env::temp_dir().join("novaclip-frames");
    let cache = cache_dir.join(format!("{}-seg{}-{}.jpg", &id[..8.min(id.len())], seg_idx, pct));
    if !cache.exists() {
        novaclip_worker::pipeline::edit::grab_source_frame(&source_pb, at, &cache).await
            .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({"error": format!("Failed to grab source frame: {}", e)}))))?;
    }
    let bytes = tokio::fs::read(&cache).await
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({"error": e.to_string()}))))?;
    Ok(([(
        axum::http::header::CONTENT_TYPE,
        axum::http::HeaderValue::from_static("image/jpeg"),
    )], bytes))
}

/// P10: Colab bundle for one evidence segment (raw segment + manifest + commands).
async fn segment_bundle(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Query(params): Query<std::collections::HashMap<String, String>>,
) -> Result<impl axum::response::IntoResponse, (StatusCode, Json<Value>)> {
    use axum::http::HeaderValue;
    let seg_idx: usize = params.get("seg").and_then(|v| v.parse().ok()).unwrap_or(0);
    let (_status, source_path_opt, _vo, _ss, _sa, _sp, _def, _m, edl_json, _pe, _script, _ver) = load_side(&state, &id).await?;
    let source_path = source_path_opt
        .ok_or_else(|| (StatusCode::NOT_FOUND, Json(json!({"error": "Source video no longer available on server"}))))?;
    let edl: Value = serde_json::from_str(edl_json.as_deref().unwrap_or("{}")).unwrap_or(json!({}));
    let seg = edl["segments"].as_array().and_then(|arr| {
        arr.iter().find(|s| s["type"] == "evidence" && s["instruction_index"].as_u64() == Some(seg_idx as u64))
    }).ok_or_else(|| (StatusCode::NOT_FOUND, Json(json!({"error": "Evidence segment not found"}))))?.clone();
    let ss = seg["source_start"].as_f64().unwrap_or(0.0);
    let se = seg["source_end"].as_f64().unwrap_or(ss);
    let dur = (se - ss).max(0.1);

    let temp_dir = std::path::PathBuf::from(std::env::var("TEMP_DIR").unwrap_or_else(|_| "temp".into()));
    let cache = temp_dir.join(format!("colab-direct-{}-seg{}.mp4", &id[..8.min(id.len())], seg_idx));
    if !cache.exists() {
        let status = tokio::process::Command::new("ffmpeg")
            .args(["-y", "-ss", &format!("{:.3}", ss), "-i", &source_path,
                   "-t", &format!("{:.3}", dur), "-vf", "scale=-2:720:flags=lanczos", "-c:v", "libx264", "-preset", "fast", "-crf", "18",
                   "-c:a", "aac", "-b:a", "128k", cache.to_str().unwrap_or_default()])
            .status().await
            .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({"error": format!("Segment extract failed: {}", e)}))))?;
        if !status.success() {
            return Err((StatusCode::INTERNAL_SERVER_ERROR, Json(json!({"error": "Segment extract failed"}))));
        }
    }
    let segment = tokio::fs::read(&cache).await
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({"error": e.to_string()}))))?;
    let (src_w, src_h) = novaclip_worker::pipeline::edit::probe_size(&source_path).await.unwrap_or((0, 0));
    let (preset, layout, skip, aspect): (String, String, i32, String) = sqlx::query_as(
        "SELECT reframe_preset, reframe_layout, reframe_frame_skip, aspect_ratio FROM tasks WHERE id = ?",
    )
    .bind(&id)
    .fetch_one(&state.db)
    .await
    .unwrap_or_else(|_| ("talking_head".into(), "single".into(), 1, "9:16".into()));
    let preset = if preset.trim().is_empty() { "talking_head".to_string() } else { preset };
    let layout = if layout.trim().is_empty() { "single".to_string() } else { layout };
    let label = format!("direct-moment-{}", seg_idx + 1);
    let manifest = json!({
        "kind": "novaclip_colab_bundle",
        "version": 1,
        "task_id": id,
        "instruction_index": seg_idx,
        "label": label,
        "start_sec": ss,
        "end_sec": se,
        "duration_sec": dur,
        "width": if src_h > 0 { ((src_w as f64 * 720.0 / src_h as f64 / 2.0).round() * 2.0) as u32 } else { src_w },
        "height": if src_h > 0 { 720 } else { src_h },
        "aspect_ratio": aspect,
        "preset": preset,
        "layout": layout,
        "speaker_aware": false,
        "frame_skip": skip.max(1),
    });
    let commands = crate::routes::clips::colab_commands_text(&preset, &layout, skip.max(1), false);
    let bytes = crate::routes::clips::build_colab_bundle(&segment, &manifest, &commands, None)?;
    let disp = HeaderValue::try_from(format!("attachment; filename=\"{}-colab-bundle.zip\"", label))
        .unwrap_or_else(|_| HeaderValue::from_static("attachment; filename=\"colab-bundle.zip\""));
    Ok(([(axum::http::header::CONTENT_TYPE, HeaderValue::from_static("application/zip")), (axum::http::header::CONTENT_DISPOSITION, disp)], axum::body::Body::from(bytes)))
}

/// P12: whole-job Colab bundle — every evidence span + every composed
/// narration visual in one zip; the notebook loops all files and returns
/// one multi-tracking JSON to import in the review.
async fn build_job_bundle_zip(state: &AppState, id: &str) -> Result<Vec<u8>, (StatusCode, Json<Value>)> {
    use std::io::Write as _;
    let (_status, source_path_opt, _vo, _ss, _sa, _sp, _def, _m, edl_json, _pe, _script, _ver) = load_side(state, id).await?;
    let source_path = source_path_opt
        .ok_or_else(|| (StatusCode::NOT_FOUND, Json(json!({"error": "Source video no longer available on server"}))))?;
    let edl: Value = serde_json::from_str(edl_json.as_deref().unwrap_or("{}")).unwrap_or(json!({}));
    let segments = edl["segments"].as_array().cloned().unwrap_or_default();
    let temp_dir = std::path::PathBuf::from(std::env::var("TEMP_DIR").unwrap_or_else(|_| "temp".into()));
    let short = &id[..8.min(id.len())];
    let (src_w, src_h) = novaclip_worker::pipeline::edit::probe_size(&source_path).await.unwrap_or((0, 0));
    let (preset, layout, skip, aspect): (String, String, i32, String) = sqlx::query_as(
        "SELECT reframe_preset, reframe_layout, reframe_frame_skip, aspect_ratio FROM tasks WHERE id = ?",
    )
    .bind(&id)
    .fetch_one(&state.db)
    .await
    .unwrap_or_else(|_| ("talking_head".into(), "single".into(), 1, "9:16".into()));
    let preset = if preset.trim().is_empty() { "talking_head".to_string() } else { preset };
    let layout = if layout.trim().is_empty() { "single".to_string() } else { layout };

    let extract = |cache: &std::path::Path, ss: f64, se: f64| {
        let source_path = source_path.clone();
        let cache = cache.to_path_buf();
        async move {
            if cache.exists() { return Ok::<(), (StatusCode, Json<Value>)>(()); }
            let dur = (se - ss).max(0.1);
            let status = tokio::process::Command::new("ffmpeg")
                .args(["-y", "-ss", &format!("{:.3}", ss), "-i", &source_path,
                       "-t", &format!("{:.3}", dur), "-vf", "scale=-2:720:flags=lanczos", "-c:v", "libx264", "-preset", "fast", "-crf", "18",
                       "-c:a", "aac", "-b:a", "128k", cache.to_str().unwrap_or_default()])
                .status().await
                .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({"error": format!("Segment extract failed: {}", e)}))))?;
            if !status.success() {
                return Err((StatusCode::INTERNAL_SERVER_ERROR, Json(json!({"error": "Segment extract failed"}))));
            }
            Ok(())
        }
    };

    let mut manifest_segments: Vec<Value> = Vec::new();
    let mut files: Vec<(String, Vec<u8>)> = Vec::new();
    let mut narr_ord = 0usize;
    for seg in &segments {
        match seg["type"].as_str().unwrap_or("") {
            "evidence" => {
                let ii = seg["instruction_index"].as_u64().unwrap_or(0) as usize;
                let ss = seg["source_start"].as_f64().unwrap_or(0.0);
                let se = seg["source_end"].as_f64().unwrap_or(ss);
                let cache = temp_dir.join(format!("colab-direct-{}-ev{}.mp4", short, ii));
                extract(&cache, ss, se).await?;
                let bytes = tokio::fs::read(&cache).await
                    .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({"error": e.to_string()}))))?;
                let fname = format!("segments/evidence-{:02}.mp4", ii + 1);
                manifest_segments.push(json!({
                    "id": format!("evidence-{}", ii + 1),
                    "kind": "evidence",
                    "instruction_index": ii,
                    "label": format!("direct-moment-{}", ii + 1),
                    "file": fname,
                    "start_sec": ss, "end_sec": se, "duration_sec": (se - ss).max(0.1),
                    "width": if src_h > 0 { ((src_w as f64 * 720.0 / src_h as f64 / 2.0).round() * 2.0) as u32 } else { src_w },
                    "height": if src_h > 0 { 720 } else { src_h },
                }));
                files.push((manifest_segments.last().unwrap()["file"].as_str().unwrap().to_string(), bytes));
            }
            "narration" => {
                narr_ord += 1;
                let slices = seg["slices"].as_array().cloned().unwrap_or_default();
                let cache = temp_dir.join(format!("colab-direct-{}-narr{}.mp4", short, narr_ord));
                if !cache.exists() {
                    if slices.len() <= 1 {
                        let ss = slices.first().map(|s| s["source_start"].as_f64().unwrap_or(0.0)).unwrap_or(0.0);
                        let se = slices.first().map(|s| s["source_end"].as_f64().unwrap_or(ss)).unwrap_or(ss);
                        extract(&cache, ss, se).await?;
                    } else {
                        // Compose the narration visual exactly as render does
                        // (slices in order), uncropped + silent — but sequentially:
                        // extract each slice to a part (720p: this copy is only
                        // Colab's tracking input; rects are normalized), then
                        // concat-copy. A multi-input filter graph would run
                        // several 4K AV1 decoders at once and OOM this VPS.
                        let mut part_paths: Vec<std::path::PathBuf> = Vec::new();
                        let mut compose_ok = true;
                        for (j, sl) in slices.iter().enumerate() {
                            let ss = sl["source_start"].as_f64().unwrap_or(0.0);
                            let se = sl["source_end"].as_f64().unwrap_or(ss);
                            let part = temp_dir.join(format!("colab-direct-{}-narr{}-part{}.mp4", short, narr_ord, j));
                            let status = tokio::process::Command::new("ffmpeg")
                                .args(["-y", "-ss", &format!("{:.3}", ss), "-t", &format!("{:.3}", (se - ss).max(0.1)), "-i", &source_path,
                                       "-vf", "scale=-2:720:flags=lanczos", "-an",
                                       "-c:v", "libx264", "-preset", "fast", "-crf", "18", "-pix_fmt", "yuv420p",
                                       part.to_str().unwrap_or_default()])
                                .status().await;
                            match status {
                                Ok(s) if s.success() => part_paths.push(part),
                                _ => { compose_ok = false; break; }
                            }
                        }
                        if compose_ok {
                            let list_path = temp_dir.join(format!("colab-direct-{}-narr{}-list.txt", short, narr_ord));
                            let mut list = String::new();
                            for p in &part_paths {
                                list.push_str(&format!("file '{}'\n", p.to_str().unwrap_or_default().replace('\'', "'\\''")));
                            }
                            tokio::fs::write(&list_path, &list).await.ok();
                            let tmp_out = temp_dir.join(format!("colab-direct-{}-narr{}.tmp.mp4", short, narr_ord));
                            let status = tokio::process::Command::new("ffmpeg")
                                .args(["-y", "-f", "concat", "-safe", "0", "-i", list_path.to_str().unwrap_or_default(),
                                       "-c", "copy", tmp_out.to_str().unwrap_or_default()])
                                .status().await;
                            for p in &part_paths { tokio::fs::remove_file(p).await.ok(); }
                            tokio::fs::remove_file(&list_path).await.ok();
                            match status {
                                Ok(s) if s.success() => { tokio::fs::rename(&tmp_out, &cache).await.ok(); }
                                _ => { tokio::fs::remove_file(&tmp_out).await.ok(); compose_ok = false; }
                            }
                        }
                        if !compose_ok {
                            return Err((StatusCode::INTERNAL_SERVER_ERROR, Json(json!({"error": "Narration visual compose failed"}))));
                        }
                    }
                }
                let bytes = tokio::fs::read(&cache).await
                    .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({"error": e.to_string()}))))?;
                let total_dur: f64 = slices.iter().map(|s| (s["source_end"].as_f64().unwrap_or(0.0) - s["source_start"].as_f64().unwrap_or(0.0)).max(0.0)).sum();
                let fname = format!("segments/narration-{:02}.mp4", narr_ord);
                manifest_segments.push(json!({
                    "id": format!("narration-{}", narr_ord),
                    "kind": "narration",
                    "narration_index": narr_ord - 1,
                    "label": format!("direct-narration-{}", narr_ord),
                    "file": fname,
                    "duration_sec": total_dur,
                    // Composed bundle copies are scaled to 720p (see compose above);
                    // tracked rects are normalized so only the notebook needs this.
                    "width": if src_h > 0 { ((src_w as f64 * 720.0 / src_h as f64 / 2.0).round() * 2.0) as u32 } else { src_w },
                    "height": if src_h > 0 { 720 } else { src_h },
                    "slices": slices,
                }));
                files.push((manifest_segments.last().unwrap()["file"].as_str().unwrap().to_string(), bytes));
            }
            _ => {}
        }
    }

    let manifest = json!({
        "kind": "novaclip_colab_job_bundle",
        "version": 1,
        "task_id": id,
        "width": src_w, "height": src_h,
        "aspect_ratio": aspect,
        "preset": preset,
        "layout": layout,
        "speaker_aware": false,
        "frame_skip": skip.max(1),
        "segments": manifest_segments,
    });
    let commands = format!(
        "# NovaClip job bundle — run these in Colab after unzipping the bundle to /content/bundle\n\
         !pip install -q ultralytics opencv-python-headless scenedetect mediapipe\n\
         !mkdir -p /content/novaclip_reframe && curl -sL -o /content/novaclip_reframe/auto_reframe.py https://raw.githubusercontent.com/Yusufdydx/novaclip/diet/backend/novaclip_reframe/novaclip_reframe/auto_reframe.py && curl -sL -o /content/novaclip_reframe/yolo11n-seg.pt https://raw.githubusercontent.com/Yusufdydx/novaclip/diet/backend/novaclip_reframe/yolo11n-seg.pt\n\
         !cd /content/novaclip_reframe && for f in /content/bundle/segments/*.mp4; do n=$(basename \"$f\" .mp4); python auto_reframe.py \"$f\" /content/tracked_unused.mp4 --seg-model yolo11n-seg.pt --preset {preset} --layout {layout} --video-encoder libx264 --tracking-only --tracks-out \"/content/tracks/$n.json\"; done\n\
         # Easiest: use tools/colab_reframe.ipynb — it reads manifest.json, loops all segments,\n\
         # and downloads one tracking_multi.json to import back here.\n"
    );
    let mut buf = std::io::Cursor::new(Vec::new());
    {
        let opts = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
        let mut zw = zip::ZipWriter::new(&mut buf);
        let add = |zw: &mut zip::ZipWriter<&mut std::io::Cursor<Vec<u8>>>, name: &str, bytes: &[u8]| -> Result<(), (StatusCode, Json<Value>)> {
            zw.start_file(name, opts).map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({"error": e.to_string()}))))?;
            zw.write_all(bytes).map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({"error": e.to_string()}))))?;
            Ok(())
        };
        add(&mut zw, "manifest.json", manifest.to_string().as_bytes())?;
        add(&mut zw, "commands.txt", commands.as_bytes())?;
        for (name, bytes) in &files {
            add(&mut zw, name, bytes)?;
        }
        zw.finish().map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({"error": e.to_string()}))))?;
    }
    Ok(buf.into_inner())
}

async fn job_bundle(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<impl axum::response::IntoResponse, (StatusCode, Json<Value>)> {
    use axum::http::HeaderValue;
    let bytes = build_job_bundle_zip(&state, &id).await?;
    let short = &id[..8.min(id.len())];
    let disp = HeaderValue::try_from(format!("attachment; filename=\"{}-job-colab-bundle.zip\"", short))
        .unwrap_or_else(|_| HeaderValue::from_static("attachment; filename=\"job-colab-bundle.zip\""));
    Ok(([(axum::http::header::CONTENT_TYPE, HeaderValue::from_static("application/zip")), (axum::http::header::CONTENT_DISPOSITION, disp)], axum::body::Body::from(bytes)))
}

async fn retry_plan(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    let _ = load_side(&state, &id).await?;
    sqlx::query(
        "UPDATE narrate_direct_plans SET status='planning', provider_error_json=NULL, updated_at=datetime('now') WHERE task_id=?",
    )
    .bind(&id)
    .execute(&state.db)
    .await
    .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({"error": e.to_string()}))))?;
    sqlx::query(
        "UPDATE tasks SET status='queued', progress=0, progress_message='Re-planning…', cancel_requested=0, error_message=NULL, completed_at=NULL, updated_at=datetime('now') WHERE id=?",
    )
    .bind(&id)
    .execute(&state.db)
    .await
    .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({"error": e.to_string()}))))?;
    let uid: Uuid = id.parse().map_err(|_| (StatusCode::BAD_REQUEST, Json(json!({"error": "invalid task id"}))))?;
    state.job_tx.send(uid).await
        .map_err(|_| (StatusCode::SERVICE_UNAVAILABLE, Json(json!({"error": "Worker not available"}))))?;
    Ok(Json(json!({"task_id": id, "message": "Planning re-queued"})))
}

// ---------------------------------------------------------------------------
// P15: Google Drive export/import (serverless for the user — the VPS uploads
// to NovaClip/exports/<job-id>/ in the owner's Drive; Colab pulls from there
// and writes tracking_multi.json back; import reads it from the same folder).
// ---------------------------------------------------------------------------

#[derive(Clone)]
struct ExportStatus {
    stage: String,
    pct: u64,
    error: Option<String>,
    done: bool,
    link: Option<String>,
    folder: Option<String>,
    cancelled: bool,
}

fn exports_store() -> &'static std::sync::Mutex<std::collections::HashMap<String, std::sync::Arc<std::sync::Mutex<ExportStatus>>>> {
    static STORE: std::sync::OnceLock<std::sync::Mutex<std::collections::HashMap<String, std::sync::Arc<std::sync::Mutex<ExportStatus>>>>> = std::sync::OnceLock::new();
    STORE.get_or_init(|| std::sync::Mutex::new(std::collections::HashMap::new()))
}

fn drive_creds() -> Result<(String, String, String), (StatusCode, Json<Value>)> {
    let g = |k: &str| std::env::var(k).ok().filter(|v| !v.trim().is_empty());
    match (g("GOOGLE_CLIENT_ID"), g("GOOGLE_CLIENT_SECRET"), g("GOOGLE_REFRESH_TOKEN")) {
        (Some(a), Some(b), Some(c)) => Ok((a, b, c)),
        _ => Err((StatusCode::SERVICE_UNAVAILABLE, Json(json!({"error": "Google Drive is not configured on the server (GOOGLE_CLIENT_ID/SECRET/REFRESH_TOKEN missing)"})))),
    }
}

async fn drive_access_token() -> Result<String, String> {
    let (cid, secret, refresh) = drive_creds().map_err(|e| e.1["error"].as_str().unwrap_or("Drive not configured").to_string())?;
    let resp = reqwest::Client::new().post("https://oauth2.googleapis.com/token")
        .form(&[("grant_type", "refresh_token"), ("refresh_token", &refresh), ("client_id", &cid), ("client_secret", &secret)])
        .send().await.map_err(|e| e.to_string())?;
    let v: Value = resp.json().await.map_err(|e| e.to_string())?;
    v["access_token"].as_str().map(|s| s.to_string())
        .ok_or_else(|| format!("Drive token refresh failed: {}", v))
}

async fn drive_find_or_create_folder(client: &reqwest::Client, token: &str, name: &str, parent: Option<&str>) -> Result<String, String> {
    let mut q = format!("name='{}' and mimeType='application/vnd.google-apps.folder' and trashed=false", name.replace('\'', "\\'"));
    if let Some(p) = parent { q.push_str(&format!(" and '{}' in parents", p)); }
    let resp = client.get("https://www.googleapis.com/drive/v3/files")
        .bearer_auth(token)
        .query(&[("q", &q), ("fields", &"files(id,name)".to_string()), ("pageSize", &"5".to_string())])
        .send().await.map_err(|e| e.to_string())?;
    let v: Value = resp.json().await.map_err(|e| e.to_string())?;
    if let Some(id) = v["files"].as_array().and_then(|a| a.first()).and_then(|f| f["id"].as_str()) {
        return Ok(id.to_string());
    }
    let mut body = json!({"name": name, "mimeType": "application/vnd.google-apps.folder"});
    if let Some(p) = parent { body["parents"] = json!([p]); }
    let resp = client.post("https://www.googleapis.com/drive/v3/files")
        .bearer_auth(token).json(&body).send().await.map_err(|e| e.to_string())?;
    let v: Value = resp.json().await.map_err(|e| e.to_string())?;
    v["id"].as_str().map(|s| s.to_string())
        .ok_or_else(|| format!("Drive folder create failed: {}", v))
}

async fn drive_job_folder(client: &reqwest::Client, token: &str, job_id: &str) -> Result<String, String> {
    let root = drive_find_or_create_folder(client, token, "NovaClip", None).await?;
    let exports = drive_find_or_create_folder(client, token, "exports", Some(&root)).await?;
    drive_find_or_create_folder(client, token, job_id, Some(&exports)).await
}

fn set_export(id: &str, f: impl FnOnce(&mut ExportStatus)) {
    let map = exports_store().lock().unwrap();
    if let Some(slot) = map.get(id) { f(&mut slot.lock().unwrap()); }
}

async fn export_drive_start(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    drive_creds()?;
    load_side(&state, &id).await?;
    let export_id = Uuid::new_v4().to_string();
    let slot = std::sync::Arc::new(std::sync::Mutex::new(ExportStatus {
        stage: "generating".into(), pct: 2, error: None, done: false, link: None, folder: None, cancelled: false,
    }));
    exports_store().lock().unwrap().insert(export_id.clone(), slot.clone());
    let cancel_map_id = export_id.clone();
    let job_id = id.clone();
    tokio::spawn(async move {
        let res: Result<String, String> = async {
            // Stage 1: build bundle zip (reuses cached segments when present).
            set_export(&cancel_map_id, |s| { s.stage = "generating".into(); s.pct = 10; });
            let bytes = build_job_bundle_zip(&state, &job_id).await
                .map_err(|e| e.1["error"].as_str().unwrap_or("bundle build failed").to_string())?;
            set_export(&cancel_map_id, |s| { s.stage = "uploading".into(); s.pct = 40; });
            let token = drive_access_token().await?;
            let client = reqwest::Client::new();
            let folder = drive_job_folder(&client, &token, &job_id).await?;
            set_export(&cancel_map_id, |s| s.folder = Some(folder.clone()));
            // De-dupe: re-exporting creates "bundle (1).zip" in Drive UI — remove prior copies first.
            {
                let q = format!("'{}' in parents and trashed=false", folder);
                let resp = client.get("https://www.googleapis.com/drive/v3/files")
                    .bearer_auth(&token)
                    .query(&[("q", &q), ("fields", &"files(id,name)".to_string()), ("pageSize", &"100".to_string())])
                    .send().await.map_err(|e| e.to_string())?;
                let v: Value = resp.json().await.map_err(|e| e.to_string())?;
                if let Some(arr) = v["files"].as_array() {
                    for f in arr {
                        let n = f["name"].as_str().unwrap_or("");
                        if n == "bundle.zip" || n == "manifest-drive.json" {
                            if let Some(fid) = f["id"].as_str() {
                                let _ = client.delete(format!("https://www.googleapis.com/drive/v3/files/{}", fid))
                                    .bearer_auth(&token).send().await;
                            }
                        }
                    }
                }
            }
            // Stage 2: resumable chunked upload of bundle.zip.
            let total = bytes.len() as u64;
            let init = client.post("https://www.googleapis.com/upload/drive/v3/files?uploadType=resumable")
                .bearer_auth(&token)
                .header("X-Upload-Content-Type", "application/zip")
                .header("X-Upload-Content-Length", total.to_string())
                .json(&json!({"name": "bundle.zip", "parents": [folder]}))
                .send().await.map_err(|e| e.to_string())?;
            let session = init.headers().get("Location")
                .ok_or_else(|| "Drive resumable session missing Location".to_string())?
                .to_str().map_err(|e| e.to_string())?.to_string();
            let chunk: u64 = 8 * 1024 * 1024;
            let mut sent: u64 = 0;
            while sent < total {
                let end = (sent + chunk).min(total);
                let part = bytes[sent as usize..end as usize].to_vec();
                let resp = client.put(&session)
                    .header("Content-Range", format!("bytes {}-{}/{}", sent, end - 1, total))
                    .body(part)
                    .send().await.map_err(|e| e.to_string())?;
                let st = resp.status().as_u16();
                if st != 200 && st != 201 && st != 308 {
                    return Err(format!("Drive upload chunk failed: HTTP {}", st));
                }
                sent = end;
                let pct = 40 + (55 * sent / total.max(1));
                set_export(&cancel_map_id, |s| s.pct = pct);
                if slot.lock().unwrap().cancelled { return Err("cancelled".into()); }
                if st == 200 || st == 201 { break; }
            }
            // Small sidecar manifest for the Colab snippet / humans.
            let sidecar = json!({"task_id": job_id, "bundle": "bundle.zip", "result_expected": "tracking_multi.json",
                                  "exported_at": chrono::Utc::now().to_rfc3339()});
            let meta = json!({"name": "manifest-drive.json", "parents": [folder]}).to_string();
            let boundary = "novaclip_drive_boundary";
            let mp = format!("--{b}\r\nContent-Type: application/json; charset=UTF-8\r\n\r\n{m}\r\n--{b}\r\nContent-Type: application/json\r\n\r\n{s}\r\n--{b}--\r\n", b = boundary, m = meta, s = sidecar.to_string());
            let _ = client.post("https://www.googleapis.com/upload/drive/v3/files?uploadType=multipart")
                .bearer_auth(&token)
                .header("Content-Type", format!("multipart/related; boundary={}", boundary))
                .body(mp)
                .send().await;
            Ok(folder)
        }.await;
        let mut s = slot.lock().unwrap();
        match res {
            Ok(folder) => {
                s.stage = "done".into(); s.pct = 100; s.done = true;
                s.link = Some(format!("https://drive.google.com/drive/folders/{}", folder));
            }
            Err(e) => {
                s.stage = if e == "cancelled" { "cancelled".into() } else { "error".into() };
                s.done = true; s.error = Some(e);
            }
        }
    });
    Ok(Json(json!({"export_id": export_id, "job_id": id})))
}

async fn export_drive_status(
    Path((_id, export_id)): Path<(String, String)>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    let map = exports_store().lock().unwrap();
    let slot = map.get(&export_id)
        .ok_or_else(|| (StatusCode::NOT_FOUND, Json(json!({"error": "Export not found (server restarted? start a new export)"}))))?;
    let s = slot.lock().unwrap();
    Ok(Json(json!({
        "stage": s.stage, "pct": s.pct, "error": s.error, "done": s.done,
        "link": s.link, "folder_id": s.folder,
    })))
}

async fn export_drive_cancel(
    Path((_id, export_id)): Path<(String, String)>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    let map = exports_store().lock().unwrap();
    if let Some(slot) = map.get(&export_id) { slot.lock().unwrap().cancelled = true; }
    Ok(Json(json!({"cancelled": true})))
}

async fn import_drive_tracking(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    load_side(&state, &id).await?;
    let token = drive_access_token().await.map_err(|e| (StatusCode::BAD_GATEWAY, Json(json!({"error": e}))))?;
    let client = reqwest::Client::new();
    let folder = drive_job_folder(&client, &token, &id).await
        .map_err(|e| (StatusCode::BAD_GATEWAY, Json(json!({"error": e}))))?;
    let q = format!("'{}' in parents and trashed=false", folder);
    let resp = client.get("https://www.googleapis.com/drive/v3/files")
        .bearer_auth(&token)
        .query(&[("q", &q), ("fields", &"files(id,name)".to_string()), ("pageSize", &"50".to_string())])
        .send().await.map_err(|e| (StatusCode::BAD_GATEWAY, Json(json!({"error": e.to_string()}))))?;
    let v: Value = resp.json().await.map_err(|e| (StatusCode::BAD_GATEWAY, Json(json!({"error": e.to_string()}))))?;
    let files = v["files"].as_array().cloned().unwrap_or_default();
    let pick = files.iter().find(|f| {
        let n = f["name"].as_str().unwrap_or("");
        n == "tracking_multi.json" || n == "tracking_result.json" || n == "tracking.json"
    });
    let (fid, fname) = match pick {
        Some(f) => (f["id"].as_str().unwrap_or("").to_string(), f["name"].as_str().unwrap_or("").to_string()),
        None => return Err((StatusCode::NOT_FOUND, Json(json!({"error": "No tracking_multi.json in the job's Drive folder yet — run the Colab snippet first (it saves the result back to the same folder)"})))),
    };
    let resp = client.get(format!("https://www.googleapis.com/drive/v3/files/{}", fid))
        .bearer_auth(&token)
        .query(&[("alt", "media".to_string())])
        .send().await.map_err(|e| (StatusCode::BAD_GATEWAY, Json(json!({"error": e.to_string()}))))?;
    let text = resp.text().await.map_err(|e| (StatusCode::BAD_GATEWAY, Json(json!({"error": e.to_string()}))))?;
    let parsed: Value = serde_json::from_str(&text)
        .map_err(|e| (StatusCode::BAD_GATEWAY, Json(json!({"error": format!("Drive tracking file is not valid JSON: {}", e)}))))?;
    if parsed.get("segments").is_none() && parsed.get("frames").is_none() {
        return Err((StatusCode::BAD_GATEWAY, Json(json!({"error": "Drive tracking file has no segments/frames"}))));
    }
    Ok(Json(json!({"tracking": parsed, "file_name": fname})))
}

// ---------- Kaggle face tracking (signed bundle links, kernel dispatch) ----------

/// New Kaggle API tokens (KGAT_…) authenticate as Bearer; classic
/// kaggle.json username+key pairs use HTTP Basic. Both hit www.kaggle.com/api/v1.
fn kaggle_auth(rb: reqwest::RequestBuilder, creds: &crate::routes::kaggle_settings::KaggleCreds) -> reqwest::RequestBuilder {
    if creds.key.starts_with("KGAT_") {
        rb.bearer_auth(&creds.key)
    } else {
        rb.basic_auth(&creds.username, Some(&creds.key))
    }
}

fn kaggle_plain_error(raw: &str) -> String {
    let low = raw.to_lowercase();
    if low.contains("quota") || low.contains("limit") || low.contains("429") {
        format!("Kaggle says this key has hit its usage limit for now ({}). Swap in another key under Settings → Kaggle, then tap Run again.", raw)
    } else if low.contains("401") || low.contains("unauthorized") || low.contains("invalid") && low.contains("key") {
        format!("Kaggle rejected the saved key ({}). Re-paste the kaggle.json key in Settings → Kaggle and save, then run again.", raw)
    } else if low.contains("403") || low.contains("permission") {
        format!("Kaggle refused this key for kernel work ({}). Make sure the account is phone-verified, then try again.", raw)
    } else {
        format!("Kaggle tracking hit a problem: {}. Nothing was changed on this job — you can run it again, or use the Colab bundle instead.", raw)
    }
}

fn kaggle_base_url(headers: &axum::http::HeaderMap) -> String {
    if let Ok(u) = std::env::var("PUBLIC_BASE_URL") {
        let u = u.trim().trim_end_matches('/');
        if !u.is_empty() { return u.to_string(); }
    }
    let host = headers.get("host").and_then(|v| v.to_str().ok()).unwrap_or("456.licofy.com");
    let proto = headers.get("x-forwarded-proto").and_then(|v| v.to_str().ok()).unwrap_or("https");
    format!("{}://{}", proto, host)
}

#[derive(Deserialize)]
struct KaggleTrackRequest {
    layout: Option<String>,
}

async fn kaggle_track_start(
    State(state): State<AppState>,
    Path(id): Path<String>,
    headers: axum::http::HeaderMap,
    Json(req): Json<KaggleTrackRequest>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    load_side(&state, &id).await?;
    let creds = crate::routes::kaggle_settings::load_kaggle_creds(&state).await
        .ok_or_else(|| (StatusCode::BAD_REQUEST, Json(json!({
            "error": "No Kaggle key saved yet — add one in Settings → Kaggle (username + key from kaggle.json), then run again."
        }))))?;
    // Ensure the bundle can be built before spending a kernel run.
    build_job_bundle_zip(&state, &id).await?;
    let token = Uuid::new_v4().simple().to_string();
    let short: String = id.chars().take(8).collect();
    // Kaggle derives the kernel slug from the TITLE (lowercased, spaces→-),
    // ignoring a mismatched slug — the title below must slugify to this.
    let slug = format!("novaclip-tracking-{}-{}", short, &token[..8]);
    sqlx::query("INSERT INTO kaggle_runs (token, task_id, kernel_slug, status, layout) VALUES (?, ?, ?, 'created', ?)")
        .bind(&token).bind(&id).bind(&slug).bind(req.layout.as_deref())
        .execute(&state.db).await
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({"error": e.to_string()}))))?;
    let base = kaggle_base_url(&headers);
    let bundle_url = format!("{}/api/narrate-direct/kaggle-bundle/{}", base, token);
    let script_src = include_str!("../../../../novaclip_reframe/kaggle_kernel.py")
        .replace("__BUNDLE_URL__", &bundle_url);
    let layout = req.layout.clone().filter(|l| !l.trim().is_empty());
    let _ = layout; // layout lives in the bundle manifest (tasks.reframe_layout)
    // Kaggle kernels/push is a JSON API: {slug, newTitle, text, language,
    // kernelType, ...}. Verified live 2027-01-02 with a KGAT_ Bearer token.
    let payload = json!({
        "slug": format!("{}/{}", creds.username, slug),
        "newTitle": format!("NovaClip tracking {} {}", short, &token[..8]),
        "text": script_src,
        "language": "python",
        "kernelType": "script",
        "isPrivate": true,
        "enableGpu": true,
        "enableInternet": true,
        "datasetDataSources": [],
        "competitionDataSources": [],
        "kernelDataSources": [],
        "dockerImagePinningType": "latest"
    });
    let client = reqwest::Client::new();
    let resp = kaggle_auth(client.post("https://www.kaggle.com/api/v1/kernels/push"), &creds)
        .json(&payload)
        .timeout(std::time::Duration::from_secs(120))
        .send().await;
    let (ok, body) = match resp {
        Ok(r) => {
            let ok = r.status().is_success();
            (ok, r.text().await.unwrap_or_default())
        }
        Err(e) => (false, e.to_string()),
    };
    if !ok {
        let plain = kaggle_plain_error(&body);
        sqlx::query("UPDATE kaggle_runs SET status='error', error=?, updated_at=datetime('now') WHERE token=?")
            .bind(&plain).bind(&token).execute(&state.db).await.ok();
        return Err((StatusCode::BAD_GATEWAY, Json(json!({"error": plain}))));
    }
    sqlx::query("UPDATE kaggle_runs SET status='queued', updated_at=datetime('now') WHERE token=?")
        .bind(&token).execute(&state.db).await.ok();
    Ok(Json(json!({
        "slug": slug,
        "token": token,
        "message": "Kaggle kernel started — face tracking is running on Kaggle's GPU. I'll tell you plainly when it's done or if anything goes wrong."
    })))
}

async fn kaggle_bundle_download(
    State(state): State<AppState>,
    Path(token): Path<String>,
) -> Result<impl axum::response::IntoResponse, (StatusCode, Json<Value>)> {
    let row: Option<(String, String)> = sqlx::query_as(
        "SELECT task_id, created_at FROM kaggle_runs WHERE token = ?",
    ).bind(&token).fetch_optional(&state.db).await.ok().flatten();
    let (task_id, created_at) = row
        .ok_or_else(|| (StatusCode::NOT_FOUND, Json(json!({"error": "Unknown or expired Kaggle bundle link"}))))?;
    // 24h validity window (created_at is UTC 'YYYY-MM-DD HH:MM:SS').
    let created_unix: i64 = sqlx::query_scalar(
        "SELECT CAST(strftime('%s', ?) AS INTEGER)",
    ).bind(&created_at).fetch_optional(&state.db).await.ok().flatten().unwrap_or(0);
    let now_unix: i64 = sqlx::query_scalar("SELECT CAST(strftime('%s','now') AS INTEGER)")
        .fetch_optional(&state.db).await.ok().flatten().unwrap_or(0);
    if created_unix > 0 && now_unix - created_unix > 24 * 3600 {
        return Err((StatusCode::GONE, Json(json!({"error": "This Kaggle bundle link has expired (24h) — start a new Kaggle run from NovaClip"}))));
    }
    let bytes = build_job_bundle_zip(&state, &task_id).await?;
    Ok(([(axum::http::header::CONTENT_TYPE, axum::http::HeaderValue::from_static("application/zip"))], axum::body::Body::from(bytes)))
}

async fn kaggle_track_status(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    load_side(&state, &id).await?;
    let row: Option<(String, Option<String>, String, Option<String>)> = sqlx::query_as(
        "SELECT token, kernel_slug, status, error FROM kaggle_runs WHERE task_id = ? ORDER BY created_at DESC LIMIT 1",
    ).bind(&id).fetch_optional(&state.db).await.ok().flatten();
    let (token, slug, status, error) = match row {
        Some(r) => r,
        None => return Ok(Json(json!({"state": "none", "message": "No Kaggle run yet for this job — tap “Run face tracking on Kaggle” to start one."}))),
    };
    if status == "complete" || status == "error" {
        return Ok(Json(json!({"state": status, "message": error.unwrap_or_default()})));
    }
    let creds = match crate::routes::kaggle_settings::load_kaggle_creds(&state).await {
        Some(c) => c,
        None => return Ok(Json(json!({"state": "error", "message": "The Kaggle key was removed from Settings, so I can't check on the run. Add the key again to continue."}))),
    };
    let slug = slug.unwrap_or_default();
    let client = reqwest::Client::new();
    let url = format!("https://www.kaggle.com/api/v1/kernels/status?userName={}&kernelSlug={}", creds.username, slug);
    let resp = kaggle_auth(client.get(&url), &creds)
        .timeout(std::time::Duration::from_secs(60)).send().await;
    let body_text = match resp {
        Ok(r) => r.text().await.unwrap_or_default(),
        Err(e) => return Ok(Json(json!({"state": "queued", "message": format!("Waiting on Kaggle… (couldn't reach Kaggle just now: {})", e)}))),
    };
    let v: Value = serde_json::from_str(&body_text).unwrap_or(json!({}));
    let kstatus = v["status"].as_str().unwrap_or("").to_uppercase();
    let fail_msg = v["failureMessage"].as_str().unwrap_or("").to_string();
    match kstatus.as_str() {
        "COMPLETE" => {
            // Download kernel output zip and pull tracking_multi.json out of it.
            let out_url = format!("https://www.kaggle.com/api/v1/kernels/output?userName={}&kernelSlug={}", creds.username, slug);
            let bytes = kaggle_auth(client.get(&out_url), &creds)
                .timeout(std::time::Duration::from_secs(180)).send().await
                .map_err(|e| (StatusCode::BAD_GATEWAY, Json(json!({"error": format!("Kaggle output download failed: {}", e)}))))?
                .bytes().await
                .map_err(|e| (StatusCode::BAD_GATEWAY, Json(json!({"error": format!("Kaggle output read failed: {}", e)}))))?;
            let tracking = extract_tracking_from_zip(&bytes)
                .ok_or_else(|| (StatusCode::BAD_GATEWAY, Json(json!({"error": "Kaggle finished but its output had no tracking_multi.json — run again, or use the Colab bundle."}))))?;
            sqlx::query("UPDATE kaggle_runs SET status='complete', updated_at=datetime('now') WHERE token=?")
                .bind(&token).execute(&state.db).await.ok();
            Ok(Json(json!({
                "state": "complete",
                "message": "Kaggle finished the face tracking. Tap “Apply tracking & save” and I'll attach it to this job's moments.",
                "tracking": tracking,
            })))
        }
        "ERROR" | "CANCELLED" | "FAILED" => {
            let plain = kaggle_plain_error(if fail_msg.is_empty() { &body_text } else { &fail_msg });
            sqlx::query("UPDATE kaggle_runs SET status='error', error=?, updated_at=datetime('now') WHERE token=?")
                .bind(&plain).bind(&token).execute(&state.db).await.ok();
            Ok(Json(json!({"state": "error", "message": plain})))
        }
        _ => Ok(Json(json!({"state": "running", "message": "Face tracking is running on Kaggle's GPU — this usually takes a few minutes. I'll keep checking."}))),
    }
}

fn extract_tracking_from_zip(bytes: &[u8]) -> Option<Value> {
    use std::io::Read as _;
    let mut archive = zip::ZipArchive::new(std::io::Cursor::new(bytes)).ok()?;
    for name in ["tracking_multi.json", "tracking_result.json", "tracking.json"] {
        if let Ok(mut f) = archive.by_name(name) {
            let mut text = String::new();
            if f.read_to_string(&mut text).is_ok() {
                if let Ok(v) = serde_json::from_str::<Value>(&text) {
                    if v.get("segments").is_some() || v.get("frames").is_some() {
                        return Some(v);
                    }
                }
            }
        }
    }
    None
}

// ---------- Agent: plain-language explanation of EVERY error on a job ----------

#[derive(Deserialize)]
struct AgentExplainRequest {
    question: Option<String>,
}

async fn agent_explain(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(req): Json<AgentExplainRequest>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    let side = load_side(&state, &id).await?;
    let task: Option<(String, i32, Option<String>, Option<String>)> = sqlx::query_as(
        "SELECT status, progress, progress_message, error_message FROM tasks WHERE id = ?",
    ).bind(&id).fetch_optional(&state.db).await.ok().flatten();
    let kaggle_last: Option<(Option<String>, String, Option<String>)> = sqlx::query_as(
        "SELECT kernel_slug, status, error FROM kaggle_runs WHERE task_id = ? ORDER BY created_at DESC LIMIT 1",
    ).bind(&id).fetch_optional(&state.db).await.ok().flatten();
    let mut low_conf: Vec<Value> = Vec::new();
    if let Some(m) = parse_json(&side.7).as_array() {
        for (i, x) in m.iter().enumerate() {
            let conf = x["confidence"].as_f64().unwrap_or(1.0);
            let flags = x["flags"].as_array().cloned().unwrap_or_default();
            if conf < 0.65 || !flags.is_empty() || x["found"].as_bool() == Some(false) {
                low_conf.push(json!({
                    "moment": i + 1, "confidence": conf, "flags": flags,
                    "instruction": x["instruction_text"].as_str().unwrap_or("").chars().take(160).collect::<String>(),
                    "matched": x["matched_text"].as_str().unwrap_or("").chars().take(200).collect::<String>(),
                }));
            }
        }
    }
    let context = json!({
        "job_id": id,
        "plan_status": side.0,
        "task": task,
        "defects": parse_json(&side.6),
        "provider_error": parse_json(&side.9),
        "flagged_moments": low_conf,
        "kaggle_last_run": kaggle_last,
        "question": req.question,
    });
    let system = "You are the NovaClip Narrate AI assistant. The user is \
non-technical. Explain EVERYTHING wrong with this video narration job in plain, everyday language: \
what happened, why, and what the user can do next. Use the smallest words that stay accurate. \
Never invent causes not in the data; if something is a guess, say so. \
Reply ONLY with JSON: {\"explanation\": string, \"fixes\": [{\"title\": short button label, \"detail\": one plain sentence, \"kind\": one of retry_plan|kaggle_track|render|manual, \"instruction_index\": number or null}]}. \
Fix kinds: retry_plan = re-run the AI analysis; kaggle_track = run Kaggle face tracking; render = render the video; manual = user action described in detail (re-record, tick reviewed, fix sentence numbers). \
Order fixes by how much they unblock the user.";
    let user = format!("Here is the full error/state context for this job (JSON):\n{}", context.to_string());
    let v = gemini_json_chat(&state, system, user).await?;
    let mut fixes = v["fixes"].as_array().cloned().unwrap_or_default();
    fixes.retain(|f| matches!(f["kind"].as_str().unwrap_or(""), "retry_plan" | "kaggle_track" | "render" | "manual"));
    Ok(Json(json!({
        "explanation": v["explanation"].as_str().unwrap_or("I couldn't explain this one — try the Retry analysis button."),
        "fixes": fixes,
    })))
}
