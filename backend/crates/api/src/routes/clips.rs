use axum::{extract::{Path, State}, routing::get, Router, Json};
use axum::http::{HeaderValue, StatusCode};
use serde_json::{json, Value};
use uuid::Uuid;
use crate::state::AppState;

pub fn clips_router() -> Router<AppState> {
    Router::new()
        .route("/tasks/{id}/clips/{clip_id}/file", get(serve_clip))
        .route("/tasks/{id}/clips/{clip_id}/file/{filename}", get(serve_clip_named))
        .route("/tasks/{id}/clips/{clip_id}/source-frame", get(source_frame))
        .route("/tasks/{id}/clips/{clip_id}/export", get(export_clip))
}

async fn serve_clip(
    State(state): State<AppState>,
    Path((task_id, clip_id)): Path<(Uuid, Uuid)>,
) -> Result<impl axum::response::IntoResponse, (StatusCode, Json<Value>)> {
    let clip = sqlx::query_as::<_, novaclip_db::GeneratedClip>(
        "SELECT * FROM generated_clips WHERE id = ? AND task_id = ?"
    )
    .bind(clip_id.to_string())
    .bind(task_id.to_string())
    .fetch_optional(&state.db)
    .await
    .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({"error": e.to_string()}))))?
    .ok_or_else(|| (StatusCode::NOT_FOUND, Json(json!({"error": "Clip not found"}))))?;

    let path = std::path::Path::new(&clip.file_path);
    if !path.exists() {
        return Err((StatusCode::NOT_FOUND, Json(json!({"error": "Clip file not found on disk"}))));
    }

    let file = tokio::fs::File::open(path).await
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({"error": e.to_string()}))))?;
    let stream = tokio_util::io::ReaderStream::new(file);
    let body = axum::body::Body::from_stream(stream);

    // Use owned HeaderValue to avoid returning references to temporaries
    let content_disp = HeaderValue::try_from(
        format!("inline; filename=\"{}\"", clip.filename)
    ).unwrap_or_else(|_| HeaderValue::from_static("inline"));

    Ok((
        [
            (axum::http::header::CONTENT_TYPE, HeaderValue::from_static("video/mp4")),
            (axum::http::header::CONTENT_DISPOSITION, content_disp),
        ],
        body,
    ))
}

/// Same file as /file, but the URL ends in the real .mp4 filename so
/// external tools accept it as a direct media link (P4).
async fn serve_clip_named(
    State(state): State<AppState>,
    Path((task_id, clip_id, filename)): Path<(Uuid, Uuid, String)>,
) -> Result<impl axum::response::IntoResponse, (StatusCode, Json<Value>)> {
    if !filename.to_lowercase().ends_with(".mp4") {
        return Err((StatusCode::NOT_FOUND, Json(json!({"error": "Filename must end in .mp4"}))));
    }
    serve_clip(State(state), Path((task_id, clip_id))).await
}

fn parse_ts(s: &str) -> f64 {
    // "MM:SS.mmm" (also tolerates plain seconds)
    let mut total = 0.0;
    for (i, part) in s.split(':').enumerate() {
        let v: f64 = part.parse().unwrap_or(0.0);
        let units = s.split(':').count() - i;
        total += v * 60f64.powi((units - 1) as i32);
    }
    total
}

/// One JPEG frame from the retained SOURCE video at fraction t (0..1)
/// through the clip — for the Custom drag-crop UI. Never from the cut clip.
async fn source_frame(
    State(state): State<AppState>,
    Path((task_id, clip_id)): Path<(Uuid, Uuid)>,
    axum::extract::Query(params): axum::extract::Query<std::collections::HashMap<String, String>>,
) -> Result<impl axum::response::IntoResponse, (StatusCode, Json<Value>)> {
    let t: f64 = params.get("t").and_then(|v| v.parse::<f64>().ok()).unwrap_or(0.5).clamp(0.0, 1.0);
    let clip = sqlx::query_as::<_, novaclip_db::GeneratedClip>(
        "SELECT * FROM generated_clips WHERE id = ? AND task_id = ?"
    )
    .bind(clip_id.to_string())
    .bind(task_id.to_string())
    .fetch_optional(&state.db)
    .await
    .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({"error": e.to_string()}))))?
    .ok_or_else(|| (StatusCode::NOT_FOUND, Json(json!({"error": "Clip not found"}))))?;
    let task = sqlx::query_as::<_, novaclip_db::Task>("SELECT * FROM tasks WHERE id = ?")
        .bind(task_id.to_string())
        .fetch_optional(&state.db)
        .await
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({"error": e.to_string()}))))?
        .ok_or_else(|| (StatusCode::NOT_FOUND, Json(json!({"error": "Task not found"}))))?;
    let temp_dir = std::env::var("TEMP_DIR").unwrap_or_else(|_| "temp".into());
    let source = novaclip_worker::pipeline::edit::locate_source(&task, &temp_dir)
        .map_err(|e| (StatusCode::NOT_FOUND, Json(json!({"error": format!("Source video no longer available on server (deleted or expired) — Custom placement unavailable; L/C/R still work. ({})", e)}))))?;
    if !source.exists() {
        return Err((StatusCode::NOT_FOUND, Json(json!({"error": "Source video no longer available on server (deleted or expired) — Custom placement unavailable; L/C/R still work."}))));
    }
    let start = parse_ts(&clip.start_time);
    let end = parse_ts(&clip.end_time);
    let at = if end > start { start + t * (end - start) } else { start };
    let out_dir = std::path::Path::new(&clip.file_path).parent().map(|p| p.to_path_buf()).unwrap_or_else(|| std::path::PathBuf::from("."));
    let stem = clip.filename.trim_end_matches(".mp4");
    let pct = (t * 100.0).round() as i32;
    let cache = out_dir.join(format!("{}-sourceframe-{}.jpg", stem, pct));
    if !cache.exists() {
        novaclip_worker::pipeline::edit::grab_source_frame(&source, at, &cache).await
            .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({"error": format!("Failed to grab source frame: {}", e)}))))?;
    }
    let bytes = tokio::fs::read(&cache).await
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({"error": e.to_string()}))))?;
    Ok(([(
        axum::http::header::CONTENT_TYPE,
        HeaderValue::from_static("image/jpeg"),
    )], bytes))
}

async fn export_clip(
    State(state): State<AppState>,
    Path((task_id, clip_id)): Path<(Uuid, Uuid)>,
    axum::extract::Query(params): axum::extract::Query<std::collections::HashMap<String, String>>,
) -> Result<impl axum::response::IntoResponse, (StatusCode, Json<Value>)> {
    let preset = params.get("preset").map(|s| s.as_str()).unwrap_or("tiktok");
    let (width, height, bitrate) = match preset {
        "reels" => (1080, 1920, "12M"),
        "shorts" => (1080, 1920, "10M"),
        _ => (1080, 1920, "10M"),
    };

    let clip = sqlx::query_as::<_, novaclip_db::GeneratedClip>(
        "SELECT * FROM generated_clips WHERE id = ? AND task_id = ?"
    )
    .bind(clip_id.to_string())
    .bind(task_id.to_string())
    .fetch_optional(&state.db)
    .await
    .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({"error": e.to_string()}))))?
    .ok_or_else(|| (StatusCode::NOT_FOUND, Json(json!({"error": "Clip not found"}))))?;

    // Cross-platform temp path (fixes the hardcoded /tmp/ bug)
    let temp_output = std::env::temp_dir()
        .join(format!("novaclip_export_{}.mp4", Uuid::new_v4()));
    let temp_output_str = temp_output.to_str().unwrap().to_string();

    let scale = format!(
        "scale={}:{}:force_original_aspect_ratio=decrease:flags=lanczos,pad={}:{}:(ow-iw)/2:(oh-ih)/2,setsar=1",
        width, height, width, height
    );
    let status = tokio::process::Command::new("ffmpeg")
        .args(["-y", "-i", &clip.file_path, "-vf", &scale,
               "-c:v", "libx264", "-preset", "slow", "-crf", "18",
               "-maxrate", bitrate, "-bufsize", "20M",
               "-pix_fmt", "yuv420p", "-c:a", "aac", "-b:a", "192k",
               "-movflags", "+faststart", &temp_output_str])
        .status().await
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({"error": e.to_string()}))))?;

    if !status.success() {
        return Err((StatusCode::INTERNAL_SERVER_ERROR, Json(json!({"error": "Export failed"}))));
    }

    let file = tokio::fs::File::open(&temp_output).await
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({"error": e.to_string()}))))?;
    // The open handle keeps the data readable until the download finishes.
    tokio::fs::remove_file(&temp_output).await.ok();
    let stream = tokio_util::io::ReaderStream::new(file);
    let body = axum::body::Body::from_stream(stream);

    let dl_name = format!("{}_{}.mp4", clip.filename.replace(".mp4", ""), preset);
    let content_disp = HeaderValue::try_from(
        format!("attachment; filename=\"{}\"", dl_name)
    ).unwrap_or_else(|_| HeaderValue::from_static("attachment"));

    Ok((
        [
            (axum::http::header::CONTENT_TYPE, HeaderValue::from_static("video/mp4")),
            (axum::http::header::CONTENT_DISPOSITION, content_disp),
        ],
        body,
    ))
}
