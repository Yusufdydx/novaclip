use axum::{extract::{Query, State}, routing::get, Router, Json};
use axum::http::StatusCode;
use serde::Deserialize;
use serde_json::{json, Value};
use crate::state::AppState;

pub fn library_router() -> Router<AppState> {
    Router::new().route("/library/clips", get(list_library_clips))
}

#[derive(Deserialize)]
struct LibraryQuery {
    q: Option<String>,
    limit: Option<i64>,
}

/// Flat, searchable list of clips from undeleted tasks (for pickers).
/// Titles come from tasks.source_title (falls back to source_url).
async fn list_library_clips(
    State(state): State<AppState>,
    Query(q): Query<LibraryQuery>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    let limit = q.limit.unwrap_or(200).clamp(1, 500);
    let term = q.q.unwrap_or_default();
    let like = format!("%{}%", term.to_lowercase());

    let rows: Vec<(String, String, String, Option<String>, String, f64, String, String)> = sqlx::query_as(
        "SELECT c.id, c.task_id, t.source_title, c.hook_title, c.file_path, c.duration, t.source_type, t.status
         FROM generated_clips c JOIN tasks t ON t.id = c.task_id
         WHERE t.status != 'error'
           AND (LOWER(COALESCE(t.source_title, '')) LIKE ? OR LOWER(COALESCE(c.hook_title, '')) LIKE ?)
         ORDER BY c.created_at DESC
         LIMIT ?",
    )
    .bind(&like)
    .bind(&like)
    .bind(limit)
    .fetch_all(&state.db)
    .await
    .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({"error": e.to_string()}))))?;

    let clips: Vec<Value> = rows
        .into_iter()
        .map(|(clip_id, task_id, title, hook, file_path, duration, source_type, status)| {
            json!({
                "clip_id": clip_id,
                "task_id": task_id,
                "title": title,
                "hook_title": hook,
                "file_path": file_path,
                "duration": duration,
                "source_type": source_type,
                "status": status,
            })
        })
        .collect();
    Ok(Json(json!({"clips": clips})))
}
