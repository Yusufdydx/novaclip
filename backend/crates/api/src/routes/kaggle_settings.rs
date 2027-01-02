use axum::{extract::State, routing::{delete, get, post}, Router, Json};
use axum::http::StatusCode;
use serde::Deserialize;
use serde_json::{json, Value};
use std::path::PathBuf;
use crate::state::AppState;

pub fn kaggle_settings_router() -> Router<AppState> {
    Router::new()
        .route("/kaggle/credentials", get(get_status).post(save_credentials).delete(remove_credentials))
}

/// Kaggle credentials file: $KAGGLE_CREDENTIALS_PATH, else next to the SQLite
/// DB (in Docker: /app/data/kaggle.json on the persistent volume, same place
/// as cookies.txt). One active key only (manual rotation in Settings).
pub fn kaggle_credentials_path(state: &AppState) -> PathBuf {
    if let Ok(p) = std::env::var("KAGGLE_CREDENTIALS_PATH") {
        if !p.trim().is_empty() {
            return PathBuf::from(p);
        }
    }
    let url = &state.config.database_url;
    if let Some(rest) = url.strip_prefix("sqlite://") {
        let db_path = PathBuf::from(rest);
        if let Some(dir) = db_path.parent() {
            if !dir.as_os_str().is_empty() {
                return dir.join("kaggle.json");
            }
        }
    }
    PathBuf::from("data/kaggle.json")
}

pub struct KaggleCreds {
    pub username: String,
    pub key: String,
}

pub async fn load_kaggle_creds(state: &AppState) -> Option<KaggleCreds> {
    let path = kaggle_credentials_path(state);
    let text = tokio::fs::read_to_string(&path).await.ok()?;
    let v: Value = serde_json::from_str(&text).ok()?;
    let username = v["username"].as_str()?.trim().to_string();
    let key = v["key"].as_str()?.trim().to_string();
    if username.is_empty() || key.is_empty() {
        return None;
    }
    Some(KaggleCreds { username, key })
}

async fn get_status(State(state): State<AppState>) -> Json<Value> {
    match load_kaggle_creds(&state).await {
        Some(c) => {
            let tail: String = c.key.chars().rev().take(4).collect::<String>().chars().rev().collect();
            Json(json!({
                "exists": true,
                "username": c.username,
                "key_masked": format!("••••••••{}", tail),
            }))
        }
        None => Json(json!({"exists": false, "username": "", "key_masked": ""})),
    }
}

#[derive(Deserialize)]
struct SaveRequest {
    username: String,
    key: String,
}

async fn save_credentials(
    State(state): State<AppState>,
    Json(req): Json<SaveRequest>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    let username = req.username.trim().to_string();
    let key = req.key.trim().to_string();
    let bad_user = username.is_empty()
        || username.len() > 64
        || !username.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.'));
    if bad_user {
        return Err((StatusCode::BAD_REQUEST, Json(json!({
            "error": "Kaggle username looks invalid (letters, numbers, _ - . only)"
        }))));
    }
    if key.len() < 8 || key.contains(char::is_whitespace) {
        return Err((StatusCode::BAD_REQUEST, Json(json!({
            "error": "Kaggle API key looks invalid (paste the key from kaggle.json — no spaces)"
        }))));
    }
    let path = kaggle_credentials_path(&state);
    if let Some(parent) = path.parent() {
        tokio::fs::create_dir_all(parent).await.ok();
    }
    let body = json!({"username": username, "key": key}).to_string();
    tokio::fs::write(&path, &body)
        .await
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({"error": e.to_string()}))))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = tokio::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).await;
    }
    Ok(Json(json!({"saved": true, "username": username})))
}

async fn remove_credentials(
    State(state): State<AppState>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    let path = kaggle_credentials_path(&state);
    match tokio::fs::remove_file(&path).await {
        Ok(()) => Ok(Json(json!({"removed": true}))),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Json(json!({"removed": true}))),
        Err(e) => Err((StatusCode::INTERNAL_SERVER_ERROR, Json(json!({"error": e.to_string()})))),
    }
}
