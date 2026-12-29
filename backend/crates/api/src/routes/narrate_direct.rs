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
        .route("/narrate-direct/jobs/{id}/frame", get(evidence_frame))
        .route("/narrate-direct/jobs/{id}/segment-bundle", get(segment_bundle))
        .route("/narrate-direct/jobs/{id}/job-bundle", get(job_bundle))
        .route("/narrate-direct/jobs/{id}/export-drive", post(export_drive_start))
        .route("/narrate-direct/jobs/{id}/export-drive/{export_id}/status", get(export_drive_status))
        .route("/narrate-direct/jobs/{id}/export-drive/{export_id}/cancel", post(export_drive_cancel))
        .route("/narrate-direct/jobs/{id}/import-drive-tracking", post(import_drive_tracking))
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
    // here we only enforce ordering + the 20s cap on stored ranges)
    if let Some(segs) = req.edl["segments"].as_array() {
        for seg in segs {
            if seg["type"] == "evidence" {
                let st = seg["source_start"].as_f64().unwrap_or(0.0);
                let en = seg["source_end"].as_f64().unwrap_or(0.0);
                if en <= st {
                    return Err((StatusCode::BAD_REQUEST, Json(json!({"error": "evidence segment end must be after start"}))));
                }
                if en - st > 20.0 {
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
