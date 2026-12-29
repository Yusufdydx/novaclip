//! Clip editing shared by the REST routes, NovaEdit chat and the MCP tools.

use std::path::{Path, PathBuf};

use anyhow::{bail, Context, Result};
use novaclip_db::{DbPool, GeneratedClip, Task};
use tokio::process::Command;
use uuid::Uuid;

use crate::pipeline::caption::{burn_captions, get_caption_style};
use crate::pipeline::clip::{extract_clip, parse_track_entries, render_keyframed_video, render_tracked_video};
use crate::pipeline::dedup::timestamp_to_seconds;
use crate::pipeline::crop::output_dimensions;
use crate::pipeline::download::{extract_video_id, resolve_upload_path};
use crate::pipeline::originality::apply_originality_boost;
use crate::pipeline::reframe::{apply_vertical_reframe, ReframeOptions};
use crate::pipeline::transcribe::DeepgramWord;
use crate::pipeline::translate::translate_words;

/// Caption overrides; anything left as `None` comes from the task's settings.
#[derive(Default)]
pub struct CaptionOptions {
    pub template: Option<String>,
    pub font_family: Option<String>,
    pub font_size: Option<i32>,
    pub font_color: Option<String>,
    pub highlight_color: Option<String>,
    /// Vertical position as a fraction of the frame height.
    pub position_y_frac: Option<f64>,
    pub position_x_frac: Option<f64>,
    pub uppercase: Option<bool>,
    pub word_pop: Option<bool>,
    /// Replacement caption text, spread evenly over the clip.
    pub text: Option<String>,
    pub translate: Option<Translation>,
}

pub struct Translation {
    pub language: String,
    pub model: String,
    pub api_key: String,
}

pub async fn get_task(db: &DbPool, task_id: &str) -> Result<Task> {
    sqlx::query_as::<_, Task>("SELECT * FROM tasks WHERE id = ?")
        .bind(task_id)
        .fetch_optional(db)
        .await?
        .context("Task not found")
}

pub async fn list_clips(db: &DbPool, task_id: &str) -> Result<Vec<GeneratedClip>> {
    Ok(sqlx::query_as::<_, GeneratedClip>(
        "SELECT * FROM generated_clips WHERE task_id = ? ORDER BY clip_order ASC",
    )
    .bind(task_id)
    .fetch_all(db)
    .await?)
}

/// One user-placed Custom-crop keyframe (t = seconds from segment start).
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct CropKeyframe {
    pub t: f64,
    pub x_frac: f64,
}

/// Retained-source resolution shared by recrop and source-frame grabs.
pub fn locate_source(task: &Task, temp_dir: &str) -> Result<PathBuf> {
    if task.source_type == "upload" || task.source_url.starts_with("upload://") {
        Ok(resolve_upload_path(&task.source_url, temp_dir))
    } else if let Some(vid) = extract_video_id(&task.source_url) {
        let direct = PathBuf::from(temp_dir).join(format!("{}.mp4", vid));
        if direct.exists() {
            Ok(direct)
        } else {
            let mut found = direct.clone();
            if let Ok(rd) = std::fs::read_dir(temp_dir) {
                for entry in rd.flatten() {
                    let p = entry.path();
                    if p.file_stem().map(|s| s == vid.as_str()).unwrap_or(false) {
                        found = p;
                        break;
                    }
                }
            }
            Ok(found)
        }
    } else {
        bail!("Cannot locate source file for this task")
    }
}

/// Grab one JPEG frame from `source` at `at_secs` (UI preview only).
pub async fn grab_source_frame(source: &Path, at_secs: f64, out: &Path) -> Result<()> {
    if let Some(parent) = out.parent() { tokio::fs::create_dir_all(parent).await?; }
    let status = Command::new("ffmpeg")
        .args(["-y", "-ss", &format!("{:.3}", at_secs.max(0.0)), "-i", source.to_str().context("bad source path")?,
               "-frames:v", "1", "-vf", "scale='min(960,iw)':-1", "-q:v", "3", out.to_str().context("bad frame path")?])
        .status().await?;
    if !status.success() { bail!("Failed to grab source frame"); }
    Ok(())
}

pub async fn get_clip(db: &DbPool, task_id: &str, clip_id: &str) -> Result<GeneratedClip> {
    sqlx::query_as::<_, GeneratedClip>("SELECT * FROM generated_clips WHERE id = ? AND task_id = ?")
        .bind(clip_id)
        .bind(task_id)
        .fetch_optional(db)
        .await?
        .context("Clip not found")
}

fn sibling(path: &str, prefix: &str) -> PathBuf {
    let parent = Path::new(path).parent().unwrap_or(Path::new("."));
    let stem = Path::new(path)
        .file_stem()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| prefix.to_string());
    // "<slug>-clip01" + "trim" -> "<slug>-clip01-trim.mp4"; "merged" drops the clip suffix.
    let base = if prefix == "merged" {
        match stem.rsplit_once("-clip") {
            Some((head, tail)) if tail.chars().all(|c| c.is_ascii_digit()) && !head.is_empty() => head.to_string(),
            _ => stem.clone(),
        }
    } else {
        stem
    };
    parent.join(format!("{}-{}.mp4", base, prefix))
}

fn utf8(path: &Path) -> Result<&str> {
    path.to_str().context("Path is not valid UTF-8")
}

fn file_name(path: &Path) -> String {
    path.file_name().unwrap_or_default().to_string_lossy().to_string()
}

async fn run_ffmpeg(args: &[&str]) -> Result<()> {
    let status = Command::new("ffmpeg").args(args).status().await.context("Failed to run ffmpeg")?;
    if !status.success() {
        bail!("ffmpeg failed");
    }
    Ok(())
}

pub async fn probe_size(path: &str) -> Result<(u32, u32)> {
    let out = Command::new("ffprobe")
        .args([
            "-v", "error", "-select_streams", "v:0",
            "-show_entries", "stream=width,height", "-of", "csv=p=0:s=x", path,
        ])
        .output()
        .await
        .context("Failed to run ffprobe")?;
    let text = String::from_utf8_lossy(&out.stdout).trim().to_string();
    let (w, h) = text.split_once('x').context("Could not read the video size")?;
    Ok((w.trim().parse()?, h.trim().parse()?))
}

/// Give every word of `text` an equal share of the clip.
fn spread_words(text: &str, duration: f64) -> Vec<DeepgramWord> {
    let words: Vec<&str> = text.split_whitespace().collect();
    let step = duration / words.len().max(1) as f64;
    words
        .iter()
        .enumerate()
        .map(|(i, w)| DeepgramWord {
            word: w.to_string(),
            start: i as f64 * step,
            end: (i + 1) as f64 * step,
            confidence: 1.0,
            punctuated_word: Some(w.to_string()),
            speaker: None,
        })
        .collect()
}

/// Word timings relative to the start of the clip.
fn clip_words(clip: &GeneratedClip) -> Vec<DeepgramWord> {
    clip.words_json
        .as_deref()
        .and_then(|s| serde_json::from_str::<Vec<DeepgramWord>>(s).ok())
        .filter(|w| !w.is_empty())
        .unwrap_or_else(|| spread_words(clip.transcript_text.as_deref().unwrap_or(""), clip.duration))
}

/// The caption-free video that new captions can safely be burned onto.
fn clean_source(task: &Task, clip: &GeneratedClip) -> Result<String> {
    if let Some(path) = clip.clean_path.as_deref().filter(|p| Path::new(p).exists()) {
        return Ok(path.to_string());
    }
    if !task.add_subtitles && Path::new(&clip.file_path).exists() {
        return Ok(clip.file_path.clone());
    }
    bail!("This clip has captions burned in and no caption-free copy. Run the task again to restyle it.")
}

async fn save_video(db: &DbPool, clip_id: &str, file: &Path, clean: Option<&str>) -> Result<()> {
    sqlx::query(
        "UPDATE generated_clips SET file_path = ?, filename = ?, clean_path = ?, updated_at = datetime('now') WHERE id = ?",
    )
    .bind(utf8(file)?)
    .bind(file_name(file))
    .bind(clean)
    .bind(clip_id)
    .execute(db)
    .await?;
    Ok(())
}

/// Re-render a clip from the retained source with a new crop position (left/center/right).
/// Replaces the clip's files atomically-ish: extracts fresh raw, re-burns captions if the
/// task had them, updates the DB row, then deletes superseded files.
pub async fn recrop(db: &DbPool, task_id: &str, clip: &GeneratedClip, position: &str, keyframes: Option<&[CropKeyframe]>) -> Result<String> {
    let is_custom = position == "custom";
    if !is_custom && !matches!(position, "left" | "center" | "right") {
        bail!("position must be left, center, right, or custom");
    }
    if is_custom && keyframes.map(|k| k.is_empty()).unwrap_or(true) {
        bail!("custom crop requires at least one keyframe");
    }
    let task = get_task(db, task_id).await?;
    let temp_dir = std::env::var("TEMP_DIR").unwrap_or_else(|_| "temp".into());
    let source = locate_source(&task, &temp_dir)?;
    if !source.exists() {
        bail!("Source video no longer available on server (deleted or expired)");
    }

    let output_dir = Path::new(&clip.file_path)
        .parent()
        .unwrap_or(Path::new("."))
        .to_path_buf();
    let stem = clip.filename.trim_end_matches(".mp4");
    let stem = stem.strip_suffix("-captioned").unwrap_or(stem);
    let slug = match stem.rsplit_once("-clip") {
        Some((head, tail)) if tail.chars().all(|c| c.is_ascii_digit()) && !head.is_empty() => head.to_string(),
        _ => "clip".to_string(),
    };

    let raw = if is_custom {
        let kfs: Vec<(f64, f64)> = keyframes.unwrap_or_default().iter()
            .map(|k| (k.t.max(0.0), k.x_frac.clamp(0.0, 1.0))).collect();
        let start_secs = timestamp_to_seconds(&clip.start_time);
        let end_secs = timestamp_to_seconds(&clip.end_time);
        let prefix = format!("{}-clip{:02}", slug, clip.clip_order + 1);
        let joined = render_keyframed_video(&source, &output_dir, &prefix, start_secs, end_secs, &task.aspect_ratio, &kfs).await?;
        let out_name = output_dir.join(format!("{}.mp4", prefix));
        let dur = (end_secs - start_secs).max(0.1);
        let status = Command::new("ffmpeg")
            .args(["-y", "-i", joined.to_str().context("bad joined path")?,
                   "-ss", &format!("{:.3}", start_secs), "-i", source.to_str().context("bad source path")?,
                   "-t", &format!("{:.3}", dur), "-map", "0:v", "-map", "1:a",
                   "-c:v", "copy", "-c:a", "aac", "-b:a", "192k", "-shortest",
                   out_name.to_str().context("bad out path")?])
            .status().await?;
        let _ = tokio::fs::remove_file(&joined).await;
        if !status.success() { bail!("Custom crop audio mux failed"); }
        out_name
    } else {
        extract_clip(
            &source, &output_dir, clip.clip_order, &clip.start_time, &clip.end_time,
            &task.aspect_ratio, task_id, false, &slug, position,
        )
        .await?
    };

    let mut final_path = raw.clone();
    let mut new_clean: Option<PathBuf> = None;
    if task.add_subtitles {
        let mut style = get_caption_style(&task.caption_template, &task.font_family, task.font_size, &task.font_color);
        let h = task.highlight_color.trim_start_matches('#');
        if h.len() == 6 {
            style.highlight_color = format!("&H00{}{}{}&", &h[4..6], &h[0..2], &h[2..4]);
        }
        style.word_pop = task.caption_animation == "word_pop";
        if task.caption_pos_y >= 0.0 { style.position_y_frac = task.caption_pos_y; }
        style.position_x_frac = task.caption_pos_x.clamp(0.05, 0.95);
        let words: Vec<DeepgramWord> = clip
            .words_json
            .as_deref()
            .and_then(|j| serde_json::from_str(j).ok())
            .unwrap_or_default();
        if !words.is_empty() {
            let refs: Vec<&DeepgramWord> = words.iter().collect();
            let (w, ht) = output_dimensions(&task.aspect_ratio);
            let raw_stem = raw.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
            match burn_captions(&raw, &output_dir, &refs, 0.0, &style, clip.hook_title.as_deref(), clip.duration, w, ht, &raw_stem).await {
                Ok(p) => {
                    new_clean = Some(raw.clone());
                    final_path = p;
                }
                Err(e) => {
                    tracing::warn!("Recrop caption burn failed, keeping raw clip: {}", e);
                }
            }
        }
    }

    let old_paths: Vec<String> = std::iter::once(clip.file_path.clone())
        .chain(clip.clean_path.clone().into_iter())
        .collect();
    let clean_str = new_clean.as_ref().map(|p| p.to_str().unwrap_or_default().to_string());
    save_video(db, &clip.id, &final_path, clean_str.as_deref()).await?;
    let kf_json: Option<String> = if is_custom {
        Some(serde_json::to_string(keyframes.unwrap_or_default())?)
    } else { None };
    let _ = sqlx::query("UPDATE generated_clips SET crop_keyframes_json = ?, updated_at = datetime('now') WHERE id = ?")
        .bind(&kf_json).bind(&clip.id).execute(db).await;
    for old in old_paths {
        let keep = old == utf8(&final_path).unwrap_or_default()
            || clean_str.as_deref() == Some(old.as_str());
        if !keep && !old.trim().is_empty() {
            tokio::fs::remove_file(&old).await.ok();
        }
    }
    Ok(final_path.to_str().unwrap_or_default().to_string())
}

/// P10: import a Colab tracking JSON (dense per-frame rects) for one clip:
/// render tracked from the retained source, re-burn captions, persist the
/// JSON. When every clip of a Colab-mode task has tracking, the task is
/// marked completed.
pub async fn import_tracking(
    db: &DbPool,
    task_id: &str,
    clip: &GeneratedClip,
    tracking: &serde_json::Value,
) -> Result<String> {
    // Parse + validate entries (single and split/split_tb layouts, P11).
    let frames = tracking
        .get("frames")
        .and_then(|f| f.as_array())
        .context("tracking JSON missing frames array")?;
    let mut rects = parse_track_entries(frames);
    if rects.len() < 2 {
        bail!("tracking JSON has too few frames");
    }
    rects.sort_by(|a, b| a.t.partial_cmp(&b.t).unwrap_or(std::cmp::Ordering::Equal));
    let last_t = rects.last().map(|r| r.t).unwrap_or(0.0);
    if last_t < clip.duration - 2.0 {
        bail!("tracking ends at {:.1}s but clip is {:.1}s — wrong segment or truncated run", last_t, clip.duration);
    }

    let task = get_task(db, task_id).await?;
    let temp_dir = std::env::var("TEMP_DIR").unwrap_or_else(|_| "temp".into());
    let source = locate_source(&task, &temp_dir)?;
    if !source.exists() {
        bail!("Source video no longer available on server (deleted or expired)");
    }
    let (src_w, src_h) = probe_size(source.to_str().context("bad source path")?).await?;
    if let (Some(tw), Some(th)) = (tracking["width"].as_u64(), tracking["height"].as_u64()) {
        if (tw as i64 - src_w as i64).abs() > 4 || (th as i64 - src_h as i64).abs() > 4 {
            bail!("tracking frame {}x{} does not match clip source {}x{} — wrong segment", tw, th, src_w, src_h);
        }
    }

    // P12b: essentially no subject seen — tracking rects are noise; fall back
    // to a static centered base crop instead of importing jitter.
    let mut rects = rects;
    if let Some(fws) = tracking["frames_with_subject"].as_u64() {
        let total = tracking["frames"].as_array().map(|a| a.len() as u64).unwrap_or(0);
        if total > 0 && (fws as f64 / total as f64) < 0.2 {
            let cw = crate::pipeline::ai_crop::crop_width_frac(&task.aspect_ratio, src_w, src_h);
            let centered = (0.5 - cw / 2.0).max(0.0);
            rects = vec![
                crate::pipeline::clip::TrackEntry { t: 0.0, rects: vec![(centered, 0.0, cw, 1.0)], stacked: false },
                crate::pipeline::clip::TrackEntry { t: clip.duration, rects: vec![(centered, 0.0, cw, 1.0)], stacked: false },
            ];
            tracing::warn!("import_tracking: subject in only {} of {} frames — static centered fallback", fws, total);
        }
    }

    let output_dir = Path::new(&clip.file_path)
        .parent()
        .unwrap_or(Path::new("."))
        .to_path_buf();
    let stem = clip.filename.trim_end_matches(".mp4");
    let stem = stem.strip_suffix("-captioned").unwrap_or(stem);
    let slug = match stem.rsplit_once("-clip") {
        Some((head, tail)) if tail.chars().all(|c| c.is_ascii_digit()) && !head.is_empty() => head.to_string(),
        Some((head, _)) => head.to_string(),
        None => "clip".to_string(),
    };
    let start_secs = timestamp_to_seconds(&clip.start_time);
    let end_secs = timestamp_to_seconds(&clip.end_time);
    let prefix = format!("{}-clip{:02}", slug, clip.clip_order + 1);
    let joined = render_tracked_video(
        &source, &output_dir, &format!("{}-tk", prefix), start_secs, end_secs,
        &task.aspect_ratio, &rects, src_w, src_h,
    ).await?;
    let out_name = output_dir.join(format!("{}.mp4", prefix));
    let dur = (end_secs - start_secs).max(0.1);
    let status = Command::new("ffmpeg")
        .args(["-y", "-i", joined.to_str().context("bad joined path")?,
               "-ss", &format!("{:.3}", start_secs), "-i", source.to_str().context("bad source path")?,
               "-t", &format!("{:.3}", dur), "-map", "0:v", "-map", "1:a",
               "-c:v", "copy", "-c:a", "aac", "-b:a", "192k", "-shortest",
               out_name.to_str().context("bad out path")?])
        .status().await?;
    let _ = tokio::fs::remove_file(&joined).await;
    if !status.success() { bail!("Tracked render audio mux failed"); }

    // Re-burn captions from the clip's stored words (same as recrop).
    let mut final_path = out_name.clone();
    let mut new_clean: Option<PathBuf> = None;
    if task.add_subtitles {
        let mut style = get_caption_style(&task.caption_template, &task.font_family, task.font_size, &task.font_color);
        let h = task.highlight_color.trim_start_matches('#');
        if h.len() == 6 {
            style.highlight_color = format!("&H00{}{}{}&", &h[4..6], &h[0..2], &h[2..4]);
        }
        style.word_pop = task.caption_animation == "word_pop";
        if task.caption_pos_y >= 0.0 { style.position_y_frac = task.caption_pos_y; }
        style.position_x_frac = task.caption_pos_x.clamp(0.05, 0.95);
        let words: Vec<DeepgramWord> = clip
            .words_json
            .as_deref()
            .and_then(|j| serde_json::from_str(j).ok())
            .unwrap_or_default();
        if !words.is_empty() {
            let refs: Vec<&DeepgramWord> = words.iter().collect();
            let (w, ht) = output_dimensions(&task.aspect_ratio);
            let raw_stem = out_name.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
            match burn_captions(&out_name, &output_dir, &refs, 0.0, &style, clip.hook_title.as_deref(), clip.duration, w, ht, &raw_stem).await {
                Ok(p) => {
                    new_clean = Some(out_name.clone());
                    final_path = p;
                }
                Err(e) => {
                    tracing::warn!("Tracked import caption burn failed, keeping raw clip: {}", e);
                }
            }
        }
    }

    let old_paths: Vec<String> = std::iter::once(clip.file_path.clone())
        .chain(clip.clean_path.clone().into_iter())
        .collect();
    let clean_str = new_clean.as_ref().map(|p| p.to_str().unwrap_or_default().to_string());
    save_video(db, &clip.id, &final_path, clean_str.as_deref()).await?;
    let tracking_str = serde_json::to_string(tracking)?;
    let _ = sqlx::query("UPDATE generated_clips SET tracking_json = ?, crop_keyframes_json = NULL, updated_at = datetime('now') WHERE id = ?")
        .bind(&tracking_str).bind(&clip.id).execute(db).await;
    for old in old_paths {
        let keep = old == utf8(&final_path).unwrap_or_default()
            || clean_str.as_deref() == Some(old.as_str());
        if !keep && !old.trim().is_empty() {
            tokio::fs::remove_file(&old).await.ok();
        }
    }
    // Complete the task when every clip has tracking (Colab pause flow).
    if task.crop_position == "colab" {
        let (total, done): (i64, i64) = sqlx::query_as(
            "SELECT COUNT(*), COALESCE(SUM(tracking_json IS NOT NULL), 0) FROM generated_clips WHERE task_id = ?",
        )
        .bind(task_id)
        .fetch_one(db)
        .await
        .unwrap_or((0, 0));
        if total > 0 && done >= total {
            let _ = sqlx::query("UPDATE tasks SET status = 'completed', progress = 100, progress_message = 'All clips ready!', completed_at = datetime('now'), updated_at = datetime('now') WHERE id = ? AND cancel_requested = 0")
                .bind(task_id)
                .execute(db)
                .await;
        }
    }
    Ok(utf8(&final_path)?.to_string())
}

/// Burn captions onto the clean copy of a clip and make that the clip's video.
pub async fn recaption(
    db: &DbPool,
    task: &Task,
    clip: &GeneratedClip,
    opts: CaptionOptions,
) -> Result<PathBuf> {
    let base = clean_source(task, clip)?;

    let mut words = match opts.text.as_deref() {
        Some(text) => spread_words(text, clip.duration),
        None => clip_words(clip),
    };
    if words.is_empty() {
        bail!("Clip has no transcript, so there is nothing to caption");
    }
    if let Some(t) = &opts.translate {
        let translated = {
            let refs: Vec<&DeepgramWord> = words.iter().collect();
            translate_words(&refs, &t.language, &t.model, &t.api_key).await?
        };
        words = translated;
    }

    let template_changed = opts.template.is_some();
    let mut style = get_caption_style(
        opts.template.as_deref().unwrap_or(&task.caption_template),
        opts.font_family.as_deref().unwrap_or(&task.font_family),
        opts.font_size.unwrap_or(task.font_size),
        opts.font_color.as_deref().unwrap_or(&task.font_color),
    );
    let highlight = match (&opts.highlight_color, template_changed) {
        (Some(c), _) => Some(c.as_str()),
        (None, false) => Some(task.highlight_color.as_str()),
        (None, true) => None,
    };
    if let Some(h) = highlight.map(|c| c.trim_start_matches('#')) {
        if h.len() == 6 && h.chars().all(|c| c.is_ascii_hexdigit()) {
            style.highlight_color = format!("&H00{}{}{}&", &h[4..6], &h[2..4], &h[0..2]);
        }
    }
    style.word_pop = opts.word_pop.unwrap_or(task.caption_animation == "word_pop");
    if let Some(y) = opts.position_y_frac {
        style.position_y_frac = y;
    }
    if let Some(x) = opts.position_x_frac {
        style.position_x_frac = x.clamp(0.05, 0.95);
    }
    if let Some(u) = opts.uppercase {
        style.uppercase = u;
    }

    let (width, height) = probe_size(&base).await?;
    let output_dir = Path::new(&base).parent().unwrap_or(Path::new("."));
    let refs: Vec<&DeepgramWord> = words.iter().collect();
    let base_stem = Path::new(&base)
        .file_stem()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_default();
    let mut output = burn_captions(
        Path::new(&base), output_dir, &refs, 0.0, &style, None, clip.duration, width, height, &base_stem,
    )
    .await?;

    if task.originality_boost != "none" {
        let boosted = sibling(&base, "boost");
        apply_originality_boost(&output, &boosted, &task.originality_boost).await?;
        if boosted.exists() {
            tokio::fs::remove_file(&output).await.ok();
            output = boosted;
        }
    }

    save_video(db, &clip.id, &output, Some(&base)).await?;
    Ok(output)
}

async fn cut(input: &str, start: f64, duration: f64) -> Result<PathBuf> {
    let output = sibling(input, "trim");
    run_ffmpeg(&[
        "-y", "-ss", &start.to_string(), "-i", input, "-t", &duration.to_string(),
        "-c:v", "libx264", "-crf", "18", "-preset", "fast", "-c:a", "aac",
        utf8(&output)?,
    ])
    .await?;
    Ok(output)
}

/// Remove `start_offset` and `end_offset` seconds. Returns the new duration and path.
pub async fn trim(
    db: &DbPool,
    clip: &GeneratedClip,
    start_offset: f64,
    end_offset: f64,
) -> Result<(f64, PathBuf)> {
    let start = start_offset.max(0.0);
    let duration = clip.duration - start - end_offset.max(0.0);
    if duration <= 0.0 {
        bail!("Trim would produce an empty clip");
    }
    let output = cut(&clip.file_path, start, duration).await?;
    let clean = match clip.clean_path.as_deref().filter(|p| Path::new(p).exists()) {
        Some(p) => Some(cut(p, start, duration).await?),
        None => None,
    };
    let words: Vec<DeepgramWord> = clip_words(clip)
        .into_iter()
        .filter(|w| w.end > start && w.start < start + duration)
        .map(|mut w| {
            w.start = (w.start - start).max(0.0);
            w.end = (w.end - start).min(duration);
            w
        })
        .collect();
    let transcript = words.iter().map(|w| w.word.as_str()).collect::<Vec<_>>().join(" ");

    sqlx::query(
        "UPDATE generated_clips SET file_path = ?, filename = ?, duration = ?, clean_path = ?, words_json = ?, transcript_text = ?, updated_at = datetime('now') WHERE id = ?",
    )
    .bind(utf8(&output)?)
    .bind(file_name(&output))
    .bind(duration)
    .bind(clean.as_ref().and_then(|p| p.to_str()))
    .bind(serde_json::to_string(&words)?)
    .bind(transcript)
    .bind(&clip.id)
    .execute(db)
    .await?;
    Ok((duration, output))
}

/// Split one clip into two at `at` seconds. Returns the id of the new first half.
pub async fn split(db: &DbPool, clip: &GeneratedClip, at: f64) -> Result<String> {
    if !(at > 0.0 && at < clip.duration) {
        bail!("Split time must fall inside the clip");
    }
    let new_id = Uuid::new_v4().to_string();
    sqlx::query(
        "INSERT INTO generated_clips (id, task_id, clip_order, filename, file_path, start_time, end_time, duration, \
         transcript_text, relevance_score, virality_score, hook_score, engagement_score, value_score, \
         shareability_score, hook_type, hook_title, reasoning, clean_path, words_json) \
         SELECT ?, task_id, clip_order, filename, file_path, start_time, end_time, duration, \
         transcript_text, relevance_score, virality_score, hook_score, engagement_score, value_score, \
         shareability_score, hook_type, hook_title, reasoning, clean_path, words_json \
         FROM generated_clips WHERE id = ?",
    )
    .bind(&new_id)
    .bind(&clip.id)
    .execute(db)
    .await?;
    let first = get_clip(db, &clip.task_id, &new_id).await?;
    trim(db, &first, 0.0, clip.duration - at).await?;
    trim(db, clip, at, 0.0).await?;
    Ok(new_id)
}

/// Join clips into a new clip; the originals are kept. Returns the new clip id.
pub async fn merge(db: &DbPool, task_id: &str, clip_ids: &[String]) -> Result<String> {
    if clip_ids.len() < 2 {
        bail!("Merging needs at least two clips");
    }
    let mut clips = Vec::new();
    for id in clip_ids {
        clips.push(get_clip(db, task_id, id).await?);
    }
    let (width, height) = probe_size(&clips[0].file_path).await?;

    let mut args: Vec<String> = vec!["-y".into()];
    let mut filter = String::new();
    let mut pads = String::new();
    for (i, c) in clips.iter().enumerate() {
        args.push("-i".into());
        args.push(c.file_path.clone());
        filter.push_str(&format!(
            "[{i}:v]scale={width}:{height}:force_original_aspect_ratio=decrease,pad={width}:{height}:(ow-iw)/2:(oh-ih)/2,setsar=1,fps=30[v{i}];[{i}:a]aresample=44100[a{i}];"
        ));
        pads.push_str(&format!("[v{i}][a{i}]"));
    }
    filter.push_str(&format!("{pads}concat=n={}:v=1:a=1[v][a]", clips.len()));
    let output = sibling(&clips[0].file_path, "merged");
    args.extend(
        ["-filter_complex", &filter, "-map", "[v]", "-map", "[a]", "-c:v", "libx264",
         "-preset", "fast", "-crf", "18", "-pix_fmt", "yuv420p", "-c:a", "aac", utf8(&output)?]
            .iter()
            .map(|s| s.to_string()),
    );
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    run_ffmpeg(&args).await?;

    let new_id = Uuid::new_v4().to_string();
    let duration: f64 = clips.iter().map(|c| c.duration).sum();
    let transcript = clips
        .iter()
        .filter_map(|c| c.transcript_text.as_deref())
        .collect::<Vec<_>>()
        .join(" ");
    let next_order: i32 = list_clips(db, task_id).await?.iter().map(|c| c.clip_order).max().unwrap_or(0) + 1;
    let first = &clips[0];
    sqlx::query(
        "INSERT INTO generated_clips (id, task_id, clip_order, filename, file_path, start_time, end_time, duration, \
         transcript_text, relevance_score, virality_score, hook_score, engagement_score, value_score, \
         shareability_score, hook_type, hook_title, reasoning) VALUES (?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?)",
    )
    .bind(&new_id)
    .bind(task_id)
    .bind(next_order)
    .bind(file_name(&output))
    .bind(utf8(&output)?)
    .bind(&first.start_time)
    .bind(&clips[clips.len() - 1].end_time)
    .bind(duration)
    .bind(transcript)
    .bind(first.relevance_score)
    .bind(first.virality_score)
    .bind(first.hook_score)
    .bind(first.engagement_score)
    .bind(first.value_score)
    .bind(first.shareability_score)
    .bind(first.hook_type.as_deref())
    .bind(first.hook_title.as_deref())
    .bind("Merged clip")
    .execute(db)
    .await?;
    Ok(new_id)
}

/// Apply the originality filters to the clip and its clean copy.
pub async fn boost(db: &DbPool, clip: &GeneratedClip, intensity: &str) -> Result<()> {
    if !matches!(intensity, "light" | "balanced" | "strong") {
        bail!("Intensity must be light, balanced or strong");
    }
    let output = sibling(&clip.file_path, "boost");
    apply_originality_boost(Path::new(&clip.file_path), &output, intensity).await?;
    let clean = match clip.clean_path.as_deref().filter(|p| Path::new(p).exists()) {
        Some(p) => {
            let boosted = sibling(p, "boost");
            apply_originality_boost(Path::new(p), &boosted, intensity).await?;
            Some(utf8(&boosted)?.to_string())
        }
        None => None,
    };
    save_video(db, &clip.id, &output, clean.as_deref()).await
}

/// Track the subject into a 9:16 frame, keeping captions on top.
pub async fn reframe(db: &DbPool, task: &Task, clip: &GeneratedClip, preset: &str) -> Result<()> {
    let base = clean_source(task, clip)?;
    let (width, height) = probe_size(&base).await?;
    if height > width {
        bail!("This clip is already vertical");
    }
    let preset = match preset {
        "sports" | "pets" | "cars" => preset,
        _ => "talking_head",
    };
    let output = sibling(&base, "reframe");
    apply_vertical_reframe(Path::new(&base), &output, preset, 1, &ReframeOptions::default()).await?;

    if clip.clean_path.is_some() {
        let mut reframed = clip.clone();
        reframed.clean_path = Some(utf8(&output)?.to_string());
        recaption(db, task, &reframed, CaptionOptions::default()).await?;
        Ok(())
    } else {
        save_video(db, &clip.id, &output, None).await
    }
}
