//! AI crop placement (P8): send 3 source screenshots (start/mid/end) of one
//! clip/evidence segment to Gemini vision, get back the subject's horizontal
//! center per frame as JSON, and convert it to crop keyframes
//! ((t_secs_from_start, x_frac 0..1)) consumed by render_keyframed_video.
//!
//! Failure policy (locked with user): retry the SAME segment up to
//! MAX_ATTEMPTS with backoff; if it still fails, return Err so the caller
//! pauses/halts the task. Callers checkpoint successful segments before/after
//! this call, so a resume re-sends only the failed segment's 3 screenshots —
//! completed segments are never re-billed.

use anyhow::{bail, Context, Result};
use base64::Engine;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use tracing::warn;

use crate::pipeline::edit::{grab_source_frame, probe_size};
use crate::PipelineConfig;

pub const MAX_ATTEMPTS: usize = 3;
/// Frame moments through the segment — same fractions the manual drag UI uses.
pub const FRAME_FRACS: [f64; 3] = [0.02, 0.5, 0.98];

const SYSTEM: &str = "You place a vertical (9:16-style) crop window over a video for short-form export. You are shown 3 screenshots from the same continuous segment: frame 1 = start, frame 2 = middle, frame 3 = end. For EACH frame, locate the main subject the crop should follow (the person speaking / primarily on screen; if several people, the most prominent one). Return ONLY JSON: {\"frames\":[{\"present\":bool,\"subject_center\":number},{\"present\":bool,\"subject_center\":number},{\"present\":bool,\"subject_center\":number}],\"confidence\":number}. subject_center is the horizontal center of the main subject's head/body as a fraction of the image width (0.0 = left edge, 1.0 = right edge). present=false (and subject_center=null) only when no person/subject is visible in that frame. Keep centers consistent across frames when the subject does not move.";

/// True when AI placement applies: user picked "ai" and the aspect actually
/// crops horizontally (16:9/original are pad/no-op — nothing to place).
pub fn ai_crop_applicable(cfg: &PipelineConfig) -> bool {
    cfg.crop_position == "ai" && !matches!(cfg.aspect_ratio.as_str(), "16:9" | "original")
}

/// Fraction of the (scaled) source width occupied by the crop window, for the
/// same scale-then-crop geometry as build_crop_filter / build_crop_filter_frac.
pub fn crop_width_frac(aspect_ratio: &str, src_w: u32, src_h: u32) -> f64 {
    if src_w == 0 || src_h == 0 {
        return 1.0;
    }
    let ratio = match aspect_ratio {
        "9:16" => 9.0 / 16.0,
        "1:1" => 1.0,
        "4:3" => 4.0 / 3.0,
        _ => return 1.0,
    };
    (ratio * src_h as f64 / src_w as f64).min(1.0)
}

/// Convert a subject-center fraction (0..1 of frame width) to crop x_frac
/// (0..1 of travel). Clamped so the window never leaves the frame.
pub fn center_to_x_frac(center: f64, crop_frac: f64) -> f64 {
    if crop_frac >= 0.999 {
        return 0.5;
    }
    ((center - crop_frac / 2.0) / (1.0 - crop_frac)).clamp(0.0, 1.0)
}

/// Parse the Gemini reply into keyframes. Frames with present=false inherit
/// the previous frame's center (or 0.5 before any valid frame).
pub fn parse_ai_frames(v: &Value, dur: f64, crop_frac: f64) -> Result<Vec<(f64, f64)>> {
    let frames = v
        .get("frames")
        .and_then(|f| f.as_array())
        .context("AI crop reply missing frames array")?;
    if frames.is_empty() {
        bail!("AI crop reply has no frames");
    }
    let mut last_center: Option<f64> = None;
    let mut out: Vec<(f64, f64)> = Vec::new();
    for (i, frac) in FRAME_FRACS.iter().enumerate() {
        let center = frames
            .get(i)
            .filter(|f| f.get("present").and_then(|p| p.as_bool()) != Some(false))
            .and_then(|f| {
                f.get("subject_center")
                    .or_else(|| f.get("center_x"))
                    .and_then(|c| c.as_f64())
            })
            .map(|c| c.clamp(0.0, 1.0));
        if let Some(c) = center {
            last_center = Some(c);
        }
        let c = last_center.unwrap_or(0.5);
        out.push((frac * dur, center_to_x_frac(c, crop_frac)));
    }
    Ok(out)
}

fn gemini_key(cfg: &PipelineConfig) -> String {
    if !cfg.gemini_api_key.trim().is_empty() {
        cfg.gemini_api_key.clone()
    } else {
        std::env::var("GEMINI_API_KEY").unwrap_or_default()
    }
}

async fn ai_crop_once(
    cfg: &PipelineConfig,
    source: &Path,
    start_secs: f64,
    end_secs: f64,
    work_dir: &Path,
    tag: &str,
) -> Result<Vec<(f64, f64)>> {
    let key = gemini_key(cfg);
    if key.trim().is_empty() {
        bail!("Gemini API key required for AI crop");
    }
    let dur = (end_secs - start_secs).max(0.1);
    let (src_w, src_h) = probe_size(source.to_str().context("bad source path")?).await?;
    let crop_frac = crop_width_frac(&cfg.aspect_ratio, src_w, src_h);
    if crop_frac >= 0.999 {
        // Source is already as narrow as the crop: nothing to travel.
        return Ok(vec![(0.0, 0.5), (dur, 0.5)]);
    }

    let mut parts: Vec<Value> = vec![json!({"text": SYSTEM})];
    let mut frame_paths: Vec<PathBuf> = Vec::new();
    for (i, frac) in FRAME_FRACS.iter().enumerate() {
        let at = start_secs + frac * dur;
        let p = work_dir.join(format!("ai-crop-{}-f{}.jpg", tag, i));
        grab_source_frame(source, at, &p).await?;
        frame_paths.push(p);
    }
    for p in &frame_paths {
        let bytes = tokio::fs::read(p).await?;
        let encoded = base64::engine::general_purpose::STANDARD.encode(bytes);
        parts.push(json!({"inlineData": {"mimeType": "image/jpeg", "data": encoded}}));
    }
    for p in &frame_paths {
        let _ = tokio::fs::remove_file(p).await;
    }

    let model = if cfg.gemini_model.trim().is_empty() {
        "gemini-3.1-flash-lite".to_string()
    } else {
        cfg.gemini_model.clone()
    };
    let body = json!({
        "systemInstruction": {"parts": [{"text": SYSTEM}]},
        "contents": [{"role": "user", "parts": parts}],
        "generationConfig": {"temperature": 0.2, "maxOutputTokens": 512, "responseMimeType": "application/json"}
    });
    let url = format!(
        "https://generativelanguage.googleapis.com/v1beta/models/{}:generateContent",
        model
    );
    let resp = reqwest::Client::new()
        .post(&url)
        .header("x-goog-api-key", &key)
        .json(&body)
        .timeout(std::time::Duration::from_secs(120))
        .send()
        .await
        .context("Gemini vision request failed")?;
    let status = resp.status();
    let text = resp.text().await.context("Gemini vision read error")?;
    if !status.is_success() {
        bail!("Gemini vision HTTP {}: {}", status, text.chars().take(300).collect::<String>());
    }
    let parsed: Value = serde_json::from_str(&text).context("Gemini vision parse error")?;
    if let Some(err) = parsed.get("error") {
        bail!("Gemini vision error: {}", err);
    }
    let content = parsed
        .pointer("/candidates/0/content/parts/0/text")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim()
        .trim_start_matches("```json")
        .trim_start_matches("```")
        .trim()
        .trim_end_matches("```")
        .trim()
        .to_string();
    let v: Value = serde_json::from_str(&content)
        .with_context(|| format!("AI crop JSON parse error: {}", content.chars().take(300).collect::<String>()))?;
    parse_ai_frames(&v, dur, crop_frac)
}

/// AI-place one segment [start_secs, end_secs] of `source`.
/// Retries the whole segment (all 3 screenshots together) up to MAX_ATTEMPTS,
/// then returns Err — caller pauses the task; already-saved segments stay saved.
pub async fn ai_crop_keyframes(
    cfg: &PipelineConfig,
    source: &Path,
    start_secs: f64,
    end_secs: f64,
    work_dir: &Path,
) -> Result<Vec<(f64, f64)>> {
    tokio::fs::create_dir_all(work_dir).await.ok();
    let tag = format!(
        "{}-{}-{}",
        &cfg.task_id.to_string()[..8.min(cfg.task_id.to_string().len())],
        (start_secs * 1000.0) as i64,
        (end_secs * 1000.0) as i64
    );
    let mut last_err: Option<anyhow::Error> = None;
    for attempt in 1..=MAX_ATTEMPTS {
        match ai_crop_once(cfg, source, start_secs, end_secs, work_dir, &tag).await {
            Ok(kfs) => return Ok(kfs),
            Err(e) => {
                warn!("AI crop attempt {}/{} failed for segment {:.1}-{:.1}s: {}", attempt, MAX_ATTEMPTS, start_secs, end_secs, e);
                last_err = Some(e);
                if attempt < MAX_ATTEMPTS {
                    let backoff = std::time::Duration::from_secs(if attempt == 1 { 3 } else { 10 });
                    tokio::time::sleep(backoff).await;
                }
            }
        }
    }
    Err(last_err.unwrap_or_else(|| anyhow::anyhow!("AI crop failed")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn center_to_x_frac_clamps_and_centers() {
        // 9:16 crop from 16:9 source: crop_frac = 0.5625 * (9/16) = 0.3164
        let f = crop_width_frac("9:16", 1920, 1080);
        assert!((f - 0.31640625).abs() < 1e-9);
        assert!((center_to_x_frac(0.5, f) - 0.5).abs() < 1e-9);
        assert_eq!(center_to_x_frac(0.0, f), 0.0);
        assert_eq!(center_to_x_frac(1.0, f), 1.0);
        // subject near left edge but inside crop reach -> small x
        let x = center_to_x_frac(0.25, f);
        assert!(x > 0.0 && x < 0.3, "x={}", x);
        // already-vertical source: no travel
        assert_eq!(crop_width_frac("9:16", 1080, 1920), 1.0);
        assert_eq!(center_to_x_frac(0.2, 1.0), 0.5);
    }

    #[test]
    fn parse_ai_frames_interpolates_missing() {
        let v = json!({"frames":[
            {"present":true,"subject_center":0.25},
            {"present":false,"subject_center":null},
            {"present":true,"subject_center":0.75}
        ],"confidence":0.9});
        let kfs = parse_ai_frames(&v, 10.0, 0.31640625).unwrap();
        assert_eq!(kfs.len(), 3);
        assert!((kfs[0].0 - 0.2).abs() < 1e-9 && (kfs[1].0 - 5.0).abs() < 1e-9 && (kfs[2].0 - 9.8).abs() < 1e-9);
        // middle inherits start center
        assert_eq!(kfs[0].1, kfs[1].1);
        assert!(kfs[2].1 > kfs[0].1);
        assert!(parse_ai_frames(&json!({"frames":[]}), 10.0, 0.3).is_err());
    }
}
