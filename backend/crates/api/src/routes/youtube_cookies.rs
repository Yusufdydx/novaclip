use axum::{extract::State, routing::{get, post}, Router, Json};
use axum::http::StatusCode;
use serde::Deserialize;
use serde_json::{json, Value};
use std::path::PathBuf;
use crate::state::AppState;

pub fn youtube_cookies_router() -> Router<AppState> {
    Router::new()
        .route("/youtube/cookies", get(get_status).post(save_cookies))
        .route("/youtube/cookies/test", post(test_cookies))
}

/// Where the cookies file lives: $YOUTUBE_COOKIES_PATH, else next to the
/// SQLite DB (in Docker: /app/data/cookies.txt, on the persistent volume).
pub fn cookies_path(state: &AppState) -> PathBuf {
    if let Ok(p) = std::env::var("YOUTUBE_COOKIES_PATH") {
        if !p.trim().is_empty() {
            return PathBuf::from(p);
        }
    }
    let url = &state.config.database_url;
    // Strip only "sqlite://" so sqlite:///abs/path stays absolute (/abs/path)
    // and sqlite://relative/path stays relative.
    if let Some(rest) = url.strip_prefix("sqlite://") {
        let db_path = PathBuf::from(rest);
        if let Some(dir) = db_path.parent() {
            if !dir.as_os_str().is_empty() {
                return dir.join("cookies.txt");
            }
        }
    }
    PathBuf::from("data/cookies.txt")
}

fn count_cookies(content: &str) -> usize {
    content
        .lines()
        .filter(|l| {
            let l = l.trim();
            !l.is_empty() && !l.starts_with('#') && l.split('\t').count() >= 7
        })
        .count()
}

async fn get_status(State(state): State<AppState>) -> Json<Value> {
    let path = cookies_path(&state);
    match tokio::fs::read_to_string(&path).await {
        Ok(content) => Json(json!({
            "exists": true,
            "cookies": count_cookies(&content),
            "bytes": content.len(),
        })),
        Err(_) => Json(json!({"exists": false, "cookies": 0})),
    }
}

#[derive(Deserialize)]
struct SaveRequest {
    content: String,
}

async fn save_cookies(
    State(state): State<AppState>,
    Json(req): Json<SaveRequest>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    let content = req.content.trim().to_string();
    if content.len() < 50 || content.len() > 200_000 {
        return Err((StatusCode::BAD_REQUEST, Json(json!({
            "error": "Cookie content must be 50-200000 characters of Netscape cookies.txt format"
        }))));
    }
    if !content.contains("youtube.com") && !content.contains("google.com") {
        return Err((StatusCode::BAD_REQUEST, Json(json!({
            "error": "No youtube.com/google.com cookies found in the pasted text"
        }))));
    }
    let n = count_cookies(&content);
    if n == 0 {
        return Err((StatusCode::BAD_REQUEST, Json(json!({
            "error": "No valid cookie lines found (expected tab-separated Netscape format)"
        }))));
    }
    let path = cookies_path(&state);
    if let Some(parent) = path.parent() {
        tokio::fs::create_dir_all(parent).await.ok();
    }
    tokio::fs::write(&path, &content)
        .await
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({"error": e.to_string()}))))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = tokio::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).await;
    }
    Ok(Json(json!({"saved": true, "cookies": n, "bytes": content.len()})))
}

#[derive(Deserialize)]
struct TestRequest {
    url: Option<String>,
}

/// Metadata-only check: yt-dlp --dump-json with the saved cookies.
/// Downloads NO video. Returns title/id/duration on success.
async fn test_cookies(
    State(state): State<AppState>,
    Json(req): Json<TestRequest>,
) -> Json<Value> {
    let path = cookies_path(&state);
    if !path.exists() {
        return Json(json!({"ok": false, "error": "No cookies saved yet — paste and save cookies first"}));
    }
    let url = req
        .url
        .filter(|u| u.contains("youtube.com") || u.contains("youtu.be"))
        .unwrap_or_else(|| "https://www.youtube.com/watch?v=jNQXAC9IVRw".to_string());

    let fut = tokio::process::Command::new("yt-dlp")
        .args([
            "--dump-json",
            "--no-playlist",
            "--no-warnings",
            "--cookies",
        ])
        .arg(&path)
        .arg(&url)
        .output();
    let output = match tokio::time::timeout(std::time::Duration::from_secs(60), fut).await {
        Ok(Ok(o)) => o,
        Ok(Err(e)) => return Json(json!({"ok": false, "error": format!("Failed to run yt-dlp: {}", e)})),
        Err(_) => return Json(json!({"ok": false, "error": "yt-dlp timed out after 60s"})),
    };

    if output.status.success() {
        let parsed: Value = serde_json::from_slice(&output.stdout).unwrap_or(serde_json::json!({}));
        Json(json!({
            "ok": true,
            "title": parsed.get("title"),
            "id": parsed.get("id"),
            "duration": parsed.get("duration"),
            "uploader": parsed.get("uploader"),
        }))
    } else {
        let stderr = String::from_utf8_lossy(&output.stderr).to_string();
        let tail: Vec<&str> = stderr.lines().filter(|l| !l.trim().is_empty()).rev().take(4).collect();
        let mut lines = tail;
        lines.reverse();
        Json(json!({"ok": false, "error": lines.join(" | ")}))
    }
}
