use axum::{extract::State, routing::post, Router, Json};
use axum::http::StatusCode;
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::path::Path;
use crate::state::AppState;

pub fn source_check_router() -> Router<AppState> {
    Router::new()
        .route("/source/check", post(check))
}

#[derive(Deserialize)]
struct CheckRequest {
    url: String,
}

fn cookies_file() -> Option<String> {
    std::env::var("YOUTUBE_COOKIES_PATH")
        .ok()
        .filter(|p| !p.trim().is_empty() && Path::new(p.trim()).exists())
        .or_else(|| {
            ["/app/data/cookies.txt", "data/cookies.txt"]
                .iter()
                .find(|p| Path::new(p).exists())
                .map(|p| p.to_string())
        })
}

async fn disk_free_bytes(temp_dir: &str) -> Option<u64> {
    let output = tokio::process::Command::new("df")
        .args(["-B1", temp_dir])
        .output()
        .await
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&output.stdout);
    let last = text.lines().filter(|l| !l.trim().is_empty()).last()?;
    last.split_whitespace().nth(3)?.parse::<u64>().ok()
}

fn fmt_size(f: &Value) -> Option<i64> {
    f.get("filesize").and_then(|v| v.as_i64())
        .or_else(|| f.get("filesize_approx").and_then(|v| v.as_i64()))
}

async fn check(
    State(state): State<AppState>,
    Json(req): Json<CheckRequest>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    let url = req.url.trim().to_string();
    let is_web_url = url.starts_with("http://") || url.starts_with("https://");
    if !is_web_url {
        return Err((StatusCode::BAD_REQUEST, Json(json!({"error": "url must be http(s)"}))));
    }

    let mut cmd = tokio::process::Command::new("yt-dlp");
    cmd.args(["--dump-single-json", "--no-playlist", "--no-warnings"]);
    if let Some(cf) = cookies_file() {
        cmd.args(["--cookies", &cf]);
    }
    cmd.arg("--").arg(&url);
    let fut = cmd.output();
    let output = match tokio::time::timeout(std::time::Duration::from_secs(120), fut).await {
        Ok(Ok(o)) if o.status.success() => o,
        Ok(Ok(o)) => {
            let stderr = String::from_utf8_lossy(&o.stderr);
            let tail: Vec<&str> = stderr.lines().filter(|l| !l.trim().is_empty()).rev().take(5).collect();
            let mut tail: Vec<&str> = tail;
            tail.reverse();
            let msg = tail.join("\n");
            let msg: String = msg.chars().rev().take(2000).collect::<String>().chars().rev().collect();
            return Err((StatusCode::BAD_GATEWAY, Json(json!({"error": msg}))));
        }
        Ok(Err(e)) => {
            return Err((StatusCode::BAD_GATEWAY, Json(json!({"error": format!("Failed to spawn yt-dlp: {}", e)}))));
        }
        Err(_) => {
            return Err((StatusCode::BAD_GATEWAY, Json(json!({"error": "yt-dlp timed out after 120s"}))));
        }
    };

    let parsed: Value = serde_json::from_str(&String::from_utf8_lossy(&output.stdout))
        .map_err(|e| (StatusCode::BAD_GATEWAY, Json(json!({"error": format!("Invalid yt-dlp JSON: {}", e)}))))?;

    let formats = parsed.get("formats").and_then(|v| v.as_array()).cloned().unwrap_or_default();

    // Best (largest) audio-only format size, for combined estimates.
    let mut audio_filesize: Option<i64> = None;
    for f in &formats {
        let vcodec = f.get("vcodec").and_then(|v| v.as_str()).unwrap_or("");
        let acodec = f.get("acodec").and_then(|v| v.as_str()).unwrap_or("");
        if vcodec == "none" && !acodec.is_empty() && acodec != "none" {
            if let Some(sz) = fmt_size(f) {
                if audio_filesize.map_or(true, |b| sz > b) {
                    audio_filesize = Some(sz);
                }
            }
        }
    }

    // Group video formats by height, keeping the largest known size.
    // (height, size, width, fps, vcodec, ext, format_id, has_audio, is_estimate)
    type RowData = (i64, i64, i64, f64, String, String, String, bool, bool);
    let mut by_height: BTreeMap<i64, RowData> = BTreeMap::new();
    for f in &formats {
        let vcodec = f.get("vcodec").and_then(|v| v.as_str()).unwrap_or("");
        if vcodec.is_empty() || vcodec == "none" {
            continue;
        }
        let Some(height) = f.get("height").and_then(|v| v.as_i64()) else { continue };
        let direct = f.get("filesize").and_then(|v| v.as_i64());
        let size = fmt_size(f).unwrap_or(0);
        let acodec = f.get("acodec").and_then(|v| v.as_str()).unwrap_or("");
        let has_audio = !acodec.is_empty() && acodec != "none";
        let is_estimate = direct.is_none();
        let replace = match by_height.get(&height) {
            Some(cur) => size > cur.1,
            None => true,
        };
        if replace {
            by_height.insert(height, (
                height,
                size,
                f.get("width").and_then(|v| v.as_i64()).unwrap_or(0),
                f.get("fps").and_then(|v| v.as_f64()).unwrap_or(0.0),
                vcodec.to_string(),
                f.get("ext").and_then(|v| v.as_str()).unwrap_or("").to_string(),
                f.get("format_id").and_then(|v| v.as_str()).unwrap_or("").to_string(),
                has_audio,
                is_estimate,
            ));
        }
    }

    let mut rows: Vec<Value> = Vec::new();
    for (_height, (height, size, width, fps, vcodec, ext, format_id, has_audio, is_estimate)) in by_height {
        let mut filesize = size;
        let mut est = is_estimate;
        if is_estimate && !has_audio {
            if let Some(audio) = audio_filesize {
                filesize += audio;
                est = true;
            }
        }
        rows.push(json!({
            "height": height,
            "width": width,
            "fps": fps,
            "vcodec": vcodec,
            "ext": ext,
            "format_id": format_id,
            "filesize": filesize,
            "approx_size": filesize,
            "is_estimate": est,
        }));
    }

    let disk_free = disk_free_bytes(&state.config.temp_dir).await;
    Ok(Json(json!({
        "title": parsed.get("title").and_then(|v| v.as_str()).unwrap_or(""),
        "duration": parsed.get("duration").and_then(|v| v.as_f64()).unwrap_or(0.0),
        "webpage_url": parsed.get("webpage_url").and_then(|v| v.as_str()).unwrap_or(&url),
        "rows": rows,
        "audio_filesize": audio_filesize,
        "disk_free_bytes": disk_free,
    })))
}
