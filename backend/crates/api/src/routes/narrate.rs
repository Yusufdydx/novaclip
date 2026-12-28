use axum::{extract::State, routing::post, Router, Json};
use axum::http::StatusCode;
use serde::Deserialize;
use serde_json::{json, Value};
use crate::state::AppState;

pub fn narrate_router() -> Router<AppState> {
    Router::new()
        .route("/narrate/draft", post(draft))
        .route("/narrate/shorten", post(shorten))
}

async fn gemini_json(
    state: &AppState,
    api_key: Option<String>,
    system: &str,
    user: String,
) -> Result<Value, (StatusCode, Json<Value>)> {
    let key = api_key
        .filter(|k| !k.trim().is_empty())
        .or_else(|| std::env::var("GEMINI_API_KEY").ok().filter(|k| !k.trim().is_empty()))
        .or_else(|| if state.config.gemini_api_key.trim().is_empty() { None } else { Some(state.config.gemini_api_key.clone()) })
        .ok_or_else(|| (StatusCode::BAD_REQUEST, Json(json!({"error": "Gemini API key required"}))))?;
    let model = std::env::var("GEMINI_MODEL").unwrap_or_else(|_| "gemini-3.1-flash-lite".into());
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
        .map_err(|e| (StatusCode::BAD_GATEWAY, Json(json!({"error": format!("Gemini error: {}", e)}))))?;
    let text = resp
        .text()
        .await
        .map_err(|e| (StatusCode::BAD_GATEWAY, Json(json!({"error": format!("Gemini read error: {}", e)}))))?;
    let parsed: Value = serde_json::from_str(&text).unwrap_or(serde_json::json!({}));
    if let Some(err) = parsed.get("error") {
        return Err((StatusCode::BAD_GATEWAY, Json(json!({"error": format!("Gemini error: {}", err)}))));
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
        .map_err(|e| (StatusCode::BAD_GATEWAY, Json(json!({"error": format!("Parse error: {} — raw: {}", e, content.chars().take(300).collect::<String>())}))))
}

#[derive(Deserialize)]
struct DraftClip {
    clip_id: String,
}

#[derive(Deserialize)]
struct DraftRequest {
    brief: Option<String>,
    clips: Vec<DraftClip>,
    gemini_key: Option<String>,
}

async fn draft(
    State(state): State<AppState>,
    Json(req): Json<DraftRequest>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    let mut context = String::new();
    for (i, c) in req.clips.iter().enumerate() {
        let row: Option<(Option<String>, Option<String>, f64)> = sqlx::query_as(
            "SELECT hook_title, transcript_text, duration FROM generated_clips WHERE id = ?",
        )
        .bind(&c.clip_id)
        .fetch_optional(&state.db)
        .await
        .ok()
        .flatten();
        let (hook, transcript, duration) = row.unwrap_or((None, None, 0.0));
        context.push_str(&format!(
            "\nCLIP {} (id={}, hook={}, {:.0}s):\n{}\n",
            i + 1,
            c.clip_id,
            hook.as_deref().unwrap_or(""),
            duration,
            transcript.unwrap_or_default()
        ));
    }
    let system = "You are a narration scriptwriter for short vertical compilation videos. Write ONLY JSON: {\"intro\": string, \"bridges\": {\"<clip_id>\": string}, \"outro\": string}. \
    Rules: intro = 1-2 punchy sentences hooking the compilation (facts only from the brief/transcripts, never invent names/amounts). \
    bridges: one entry per clip_id, 1-2 sentences introducing what happens in that clip, grounded in its transcript. \
    outro = 1-2 sentences thanking viewers and pointing to the channel/website mentioned in the brief. \
    Keep each line under 40 words. Plain spoken English, no markdown.";
    let user = format!(
        "BRIEF (user facts, use verbatim where relevant):\n{}\n\nCLIPS:\n{}",
        req.brief.clone().unwrap_or_default(),
        context
    );
    let v = gemini_json(&state, req.gemini_key, system, user).await?;
    Ok(Json(v))
}

#[derive(Deserialize)]
struct ShortenRow {
    text: String,
}

#[derive(Deserialize)]
struct ShortenRequest {
    rows: Vec<ShortenRow>,
    max_seconds: Option<f64>,
    gemini_key: Option<String>,
}

async fn shorten(
    State(state): State<AppState>,
    Json(req): Json<ShortenRequest>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    let max_seconds = req.max_seconds.unwrap_or(12.0).clamp(4.0, 60.0);
    let max_words = ((max_seconds * 2.5) as usize).max(6);
    let joined: Vec<String> = req.rows.iter().map(|r| r.text.clone()).collect();
    let system = format!(
        "You SHORTEN narration lines only. Return ONLY JSON: {{\"rows\": [string,...]}} with exactly the same number of items in the same order. \
        Each item must be at most {} words (about {} seconds spoken). \
        Preserve every name, number, amount, link and CTA word verbatim. Never add new facts. You may only delete words, merge sentences, or split one long line into two adjacent items ONLY if the count stays the same — otherwise just shorten. \
        If a line is already short enough, return it unchanged.",
        max_words, max_seconds
    );
    let user = format!("LINES (JSON array):\n{}", serde_json::to_string(&joined).unwrap_or_default());
    let v = gemini_json(&state, req.gemini_key, &system, user).await?;
    Ok(Json(v))
}
