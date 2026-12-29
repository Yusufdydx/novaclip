use std::io::Cursor;
use axum::{extract::{DefaultBodyLimit, Path, State}, routing::{get, post}, Router, Json};
use axum::http::{HeaderValue, StatusCode};
use serde_json::{json, Value};
use uuid::Uuid;
use crate::state::AppState;

pub fn clips_router() -> Router<AppState> {
    Router::new()
        .route("/tasks/{id}/clips/{clip_id}/file", get(serve_clip))
        .route("/tasks/{id}/clips/{clip_id}/file/{filename}", get(serve_clip_named))
        .route("/tasks/{id}/clips/{clip_id}/source-frame", get(source_frame))
        .route("/tasks/{id}/clips/{clip_id}/colab-bundle", get(colab_bundle))
        .route("/tasks/{id}/clips/{clip_id}/tracking", post(import_tracking_handler))
        .layer(DefaultBodyLimit::max(16 * 1024 * 1024))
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

/// Ready-to-paste Colab commands for a bundle (P10). Idempotent: safe to run
/// in a fresh runtime or re-run; works on GPU or CPU runtimes.
pub fn colab_commands_text(preset: &str, layout: &str, frame_skip: i32, speaker_aware: bool) -> String {
    let mut decimate = String::new();
    let input = if frame_skip > 1 {
        let fps = 30.0 / frame_skip as f64;
        decimate = format!(
            "!ffmpeg -y -i segment.mp4 -vf fps={:.2} -an segment_decimated.mp4\n",
            fps
        );
        "segment_decimated.mp4"
    } else {
        "segment.mp4"
    };
    let speaker = if speaker_aware {
        " --speaker-aware-mode --speaker-json speaker.json"
    } else {
        ""
    };
    format!(
        "# NovaClip Colab tracking — paste into one Colab cell and run.\n\
         # Works in a fresh runtime every time (GPU recommended, CPU works).\n\
         !pip install -q ultralytics opencv-python-headless scenedetect mediapipe\n\
         !mkdir -p /content/novaclip_reframe && curl -sL -o /content/novaclip_reframe/auto_reframe.py https://raw.githubusercontent.com/Yusufdydx/novaclip/diet/backend/novaclip_reframe/novaclip_reframe/auto_reframe.py && curl -sL -o /content/novaclip_reframe/yolo11n-seg.pt https://raw.githubusercontent.com/Yusufdydx/novaclip/diet/backend/novaclip_reframe/yolo11n-seg.pt\n\
         {decimate}\
         !cd /content/novaclip_reframe && python auto_reframe.py /content/{input} /content/tracked_unused.mp4 --seg-model yolo11n-seg.pt --preset {preset} --layout {layout} --video-encoder libx264 --tracking-only --tracks-out /content/tracking.json{speaker}\n\
         # Then download tracking.json and upload it back into NovaClip (Import tracking).\n"
    )
}

/// Build a bundle zip (segment.mp4 + manifest.json + commands.txt [+ speaker.json]).
pub fn build_colab_bundle(
    segment: &[u8],
    manifest: &Value,
    commands: &str,
    speaker_json: Option<&str>,
) -> Result<Vec<u8>, (StatusCode, Json<Value>)> {
    use std::io::Write as _;
    let mut buf = Cursor::new(Vec::new());
    {
        let opts = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
        let mut zw = zip::ZipWriter::new(&mut buf);
        let add = |zw: &mut zip::ZipWriter<&mut Cursor<Vec<u8>>>, name: &str, bytes: &[u8]| -> Result<(), (StatusCode, Json<Value>)> {
            zw.start_file(name, opts).map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({"error": e.to_string()}))))?;
            zw.write_all(bytes).map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({"error": e.to_string()}))))?;
            Ok(())
        };
        add(&mut zw, "segment.mp4", segment)?;
        add(&mut zw, "manifest.json", manifest.to_string().as_bytes())?;
        add(&mut zw, "commands.txt", commands.as_bytes())?;
        if let Some(spk) = speaker_json {
            add(&mut zw, "speaker.json", spk.as_bytes())?;
        }
        zw.finish().map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({"error": e.to_string()}))))?;
    }
    Ok(buf.into_inner())
}

async fn get_clip_row(
    state: &AppState,
    task_id: &str,
    clip_id: &str,
) -> Result<(novaclip_db::Task, novaclip_db::GeneratedClip), (StatusCode, Json<Value>)> {
    let clip = sqlx::query_as::<_, novaclip_db::GeneratedClip>(
        "SELECT * FROM generated_clips WHERE id = ? AND task_id = ?",
    )
    .bind(clip_id)
    .bind(task_id)
    .fetch_optional(&state.db)
    .await
    .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({"error": e.to_string()}))))?
    .ok_or_else(|| (StatusCode::NOT_FOUND, Json(json!({"error": "Clip not found"}))))?;
    let task = sqlx::query_as::<_, novaclip_db::Task>("SELECT * FROM tasks WHERE id = ?")
        .bind(task_id)
        .fetch_optional(&state.db)
        .await
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({"error": e.to_string()}))))?
        .ok_or_else(|| (StatusCode::NOT_FOUND, Json(json!({"error": "Task not found"}))))?;
    Ok((task, clip))
}

/// GET the Colab bundle for one clip: uncropped segment + manifest + commands.
async fn colab_bundle(
    State(state): State<AppState>,
    Path((task_id, clip_id)): Path<(Uuid, Uuid)>,
) -> Result<impl axum::response::IntoResponse, (StatusCode, Json<Value>)> {
    let (task, clip) = get_clip_row(&state, &task_id.to_string(), &clip_id.to_string()).await?;
    let temp_dir = std::env::var("TEMP_DIR").unwrap_or_else(|_| "temp".into());
    let source = novaclip_worker::pipeline::edit::locate_source(&task, &temp_dir)
        .map_err(|e| (StatusCode::NOT_FOUND, Json(json!({"error": format!("Source video no longer available on server. ({})", e)}))))?;
    let start = parse_ts(&clip.start_time);
    let end = parse_ts(&clip.end_time);
    let dur = (end - start).max(0.1);

    // Segment: the pending raw file when Colab-paused, else extract/cache on demand.
    let out_dir = std::path::Path::new(&clip.file_path).parent().map(|p| p.to_path_buf()).unwrap_or_else(|| std::path::PathBuf::from("."));
    let pending_raw = task.crop_position == "colab" && clip.tracking_json.is_none()
        && std::path::Path::new(&clip.file_path).exists();
    let segment_path = if pending_raw {
        std::path::PathBuf::from(&clip.file_path)
    } else {
        let cache = out_dir.join(format!("colab-seg{:02}.mp4", clip.clip_order + 1));
        if !cache.exists() {
            let status = tokio::process::Command::new("ffmpeg")
                .args(["-y", "-ss", &format!("{:.3}", start), "-i", source.to_str().unwrap_or_default(),
                       "-t", &format!("{:.3}", dur), "-c:v", "libx264", "-preset", "fast", "-crf", "18",
                       "-c:a", "aac", "-b:a", "128k", cache.to_str().unwrap_or_default()])
                .status().await
                .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({"error": format!("Segment extract failed: {}", e)}))))?;
            if !status.success() {
                return Err((StatusCode::INTERNAL_SERVER_ERROR, Json(json!({"error": "Segment extract failed"}))));
            }
        }
        cache
    };
    let segment = tokio::fs::read(&segment_path).await
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({"error": e.to_string()}))))?;
    let (src_w, src_h) = novaclip_worker::pipeline::edit::probe_size(source.to_str().unwrap_or_default()).await
        .unwrap_or((0, 0));
    let (preset, layout, skip, speaker_aware): (String, String, i32, bool) = sqlx::query_as(
        "SELECT reframe_preset, reframe_layout, reframe_frame_skip, speaker_active_switch FROM tasks WHERE id = ?",
    )
    .bind(task_id.to_string())
    .fetch_one(&state.db)
    .await
    .unwrap_or_else(|_| ("talking_head".into(), "single".into(), 1, false));

    // Speaker segments (relative to segment start) when speaker-aware is on.
    let mut speaker_json: Option<String> = None;
    if speaker_aware {
        if let Some(words_json) = &clip.words_json {
            if let Ok(mut words) = serde_json::from_str::<Vec<novaclip_worker::pipeline::transcribe::DeepgramWord>>(words_json) {
                for w in words.iter_mut() {
                    w.start += start;
                    w.end += start;
                }
                let segs = novaclip_worker::pipeline::transcribe::speaker_segments_for_window(&words, start, end);
                let rel: Vec<Value> = segs.iter().map(|s| json!({
                    "start": (s.start - start).max(0.0),
                    "end": (s.end - start).max(0.0),
                    "speaker": s.speaker,
                })).collect();
                speaker_json = Some(serde_json::to_string(&rel).unwrap_or_default());
            }
        }
    }

    let stem = clip.filename.trim_end_matches(".mp4").to_string();
    let manifest = json!({
        "kind": "novaclip_colab_bundle",
        "version": 1,
        "task_id": task_id.to_string(),
        "clip_id": clip_id.to_string(),
        "label": stem,
        "start_sec": start,
        "end_sec": end,
        "duration_sec": dur,
        "width": src_w,
        "height": src_h,
        "aspect_ratio": task.aspect_ratio,
        "preset": preset,
        "layout": layout,
        "speaker_aware": speaker_aware && speaker_json.is_some(),
        "frame_skip": skip.max(1),
    });
    let commands = colab_commands_text(&preset, &layout, skip.max(1), speaker_aware && speaker_json.is_some());
    let bytes = build_colab_bundle(&segment, &manifest, &commands, speaker_json.as_deref())?;
    let disp = HeaderValue::try_from(format!("attachment; filename=\"{}-colab-bundle.zip\"", stem))
        .unwrap_or_else(|_| HeaderValue::from_static("attachment; filename=\"colab-bundle.zip\""));
    Ok(([(axum::http::header::CONTENT_TYPE, HeaderValue::from_static("application/zip")), (axum::http::header::CONTENT_DISPOSITION, disp)], axum::body::Body::from(bytes)))
}

/// POST a Colab tracking JSON for one clip: renders tracked + re-burns captions.
async fn import_tracking_handler(
    State(state): State<AppState>,
    Path((task_id, clip_id)): Path<(Uuid, Uuid)>,
    Json(tracking): Json<Value>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    let (_task, clip) = get_clip_row(&state, &task_id.to_string(), &clip_id.to_string()).await?;
    let path = novaclip_worker::pipeline::edit::import_tracking(&state.db, &task_id.to_string(), &clip, &tracking)
        .await
        .map_err(|e| (StatusCode::BAD_REQUEST, Json(json!({"error": format!("{:#}", e)}))))?;
    Ok(Json(json!({"message": "Tracking imported — clip re-rendered", "file_path": path})))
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
