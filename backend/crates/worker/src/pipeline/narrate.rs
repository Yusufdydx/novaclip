use anyhow::{bail, Context, Result};
use serde::Deserialize;
use std::path::{Path, PathBuf};
use tracing::{info, warn};
use uuid::Uuid;

use novaclip_db::DbPool;
use crate::{check_cancelled, emit_progress};
use crate::pipeline::caption::{burn_captions, get_caption_style};
use crate::pipeline::clip::{build_crop_filter, resolve_crop_position, slugify_title};
use crate::pipeline::crop::output_dimensions;
use crate::pipeline::download::{get_video_duration, resolve_upload_path};
use crate::pipeline::transcribe::transcribe_audio;
use crate::pipeline::tts::TtsEngine;
use crate::PipelineConfig;

#[derive(Debug, Deserialize, Clone)]
pub struct NarrateEntry {
    #[serde(rename = "type")]
    pub entry_type: String,
    #[serde(default)]
    pub slot: Option<String>,
    #[serde(default)]
    pub text: Option<String>,
    #[serde(default)]
    pub voice_mode: Option<String>,
    #[serde(default)]
    pub voice: Option<String>,
    #[serde(default)]
    pub audio_ref: Option<String>,
    #[serde(default)]
    pub clip_id: Option<String>,
}

#[derive(Debug, Deserialize, Clone, Default)]
pub struct NarrateBranding {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default)]
    pub channel_name: Option<String>,
    #[serde(default)]
    pub channel_link: Option<String>,
    #[serde(default)]
    pub website: Option<String>,
    #[serde(default)]
    pub cta_text: Option<String>,
}

#[derive(Debug, Deserialize, Clone, Default)]
pub struct NarrateWatermark {
    #[serde(default)]
    pub upload_ref: Option<String>,
    #[serde(default)]
    pub position: Option<String>,
    #[serde(default)]
    pub opacity: Option<f64>,
}

#[derive(Debug, Deserialize, Clone)]
pub struct NarratePayload {
    pub entries: Vec<NarrateEntry>,
    #[serde(default)]
    pub branding: NarrateBranding,
    #[serde(default)]
    pub watermark: NarrateWatermark,
}

async fn run_ffmpeg(args: &[String]) -> Result<()> {
    let status = tokio::process::Command::new("ffmpeg")
        .args(args)
        .status()
        .await?;
    if !status.success() {
        bail!("ffmpeg failed");
    }
    Ok(())
}

struct ClipRef {
    clip_id: String,
    file_path: PathBuf,
    /// Caption-free copy when available — used for narration visuals to avoid double captions.
    visual_path: PathBuf,
    duration: f64,
    transcript: String,
}

async fn resolve_clip(db: &DbPool, clip_id: &str) -> Result<ClipRef> {
    let row: Option<(String, Option<String>, f64, Option<String>)> = sqlx::query_as(
        "SELECT file_path, transcript_text, duration, clean_path FROM generated_clips WHERE id = ?",
    )
    .bind(clip_id)
    .fetch_optional(db)
    .await?;
    let (file_path, transcript, duration, clean_path) = row.context("Selected clip not found")?;
    let visual_path = clean_path
        .filter(|cp| Path::new(cp).exists())
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(&file_path));
    Ok(ClipRef {
        clip_id: clip_id.to_string(),
        file_path: PathBuf::from(file_path),
        visual_path,
        duration,
        transcript: transcript.unwrap_or_default(),
    })
}

fn fmt_ts(secs: f64) -> String {
    let s = secs.max(0.0) as u64;
    format!("{:02}:{:02}", s / 60, s % 60)
}

/// Build a moving (muted) visual track for a narration segment from a source clip:
/// play the clip footage, cutting to a new offset every 3.5s, looping as needed.
async fn build_narration_visual(
    source_clip: &Path,
    source_dur: f64,
    narration_dur: f64,
    out_path: &Path,
    aspect: &str,
    crop_position: &str,
) -> Result<()> {
    let crop_filter = build_crop_filter(aspect, crop_position);
    let vf = if crop_filter.is_empty() {
        "scale=1080:1920:force_original_aspect_ratio=increase,crop=1080:1920,setsar=1,fps=30".to_string()
    } else {
        format!("{},fps=30", crop_filter)
    };
    let mut segments: Vec<PathBuf> = Vec::new();
    let mut remaining = narration_dur.max(0.5);
    let mut offset = 0.0f64;
    let parent = out_path.parent().unwrap_or(Path::new("."));
    let stem = out_path.file_stem().unwrap_or_default().to_string_lossy().to_string();
    let mut idx = 0;
    while remaining > 0.05 {
        if source_dur <= 0.5 {
            bail!("Source clip too short for narration visual");
        }
        if offset >= source_dur - 0.2 {
            offset = 0.0;
        }
        let seg_dur = remaining.min(3.5).min(source_dur - offset).max(0.2);
        let seg_path = parent.join(format!("{}_seg{:02}.mp4", stem, idx));
        run_ffmpeg(&[
            "-y".into(),
            "-ss".into(), offset.to_string(),
            "-i".into(), source_clip.to_str().context("bad path")?.to_string(),
            "-t".into(), seg_dur.to_string(),
            "-vf".into(), vf.clone(),
            "-an".into(),
            "-c:v".into(), "libx264".into(),
            "-preset".into(), "fast".into(),
            "-crf".into(), "18".into(),
            "-pix_fmt".into(), "yuv420p".into(),
            seg_path.to_str().context("bad path")?.to_string(),
        ])
        .await?;
        remaining -= seg_dur;
        offset += seg_dur;
        idx += 1;
        segments.push(seg_path);
        if idx > 400 {
            bail!("Narration visual segment overflow");
        }
    }
    if segments.len() == 1 {
        tokio::fs::copy(&segments[0], out_path).await?;
        let _ = tokio::fs::remove_file(&segments[0]).await;
        return Ok(());
    }
    let list_path = parent.join(format!("{}_seglist.txt", stem));
    let mut list = String::new();
    for s in &segments {
        list.push_str(&format!("file '{}'\n", s.to_str().unwrap_or_default().replace('\'', "'\\''")));
    }
    tokio::fs::write(&list_path, list).await?;
    run_ffmpeg(&[
        "-y".into(),
        "-f".into(), "concat".into(),
        "-safe".into(), "0".into(),
        "-i".into(), list_path.to_str().context("bad path")?.to_string(),
        "-c:v".into(), "libx264".into(),
        "-preset".into(), "fast".into(),
        "-crf".into(), "18".into(),
        "-pix_fmt".into(), "yuv420p".into(),
        out_path.to_str().context("bad path")?.to_string(),
    ])
    .await?;
    for s in &segments {
        let _ = tokio::fs::remove_file(s).await;
    }
    let _ = tokio::fs::remove_file(&list_path).await;
    Ok(())
}

fn drawtext_escape(s: &str) -> String {
    s.replace('\\', "\\\\").replace(':', "\\:").replace('\'', "\\'")
}

/// CTA card visual: frozen frame from source clip + branding text lines, slow zoom.
async fn build_cta_card(
    source_clip: &Path,
    branding: &NarrateBranding,
    duration: f64,
    out_path: &Path,
    aspect: &str,
    crop_position: &str,
) -> Result<()> {
    let (w, h) = output_dimensions(aspect);
    let parent = out_path.parent().unwrap_or(Path::new("."));
    let stem = out_path.file_stem().unwrap_or_default().to_string_lossy().to_string();
    let frame_path = parent.join(format!("{}_frame.png", stem));
    let crop_filter = build_crop_filter(aspect, crop_position);
    let vf = if crop_filter.is_empty() {
        format!("scale={}:{}:force_original_aspect_ratio=increase,crop={}:{}", w, h, w, h)
    } else {
        crop_filter
    };
    run_ffmpeg(&[
        "-y".into(), "-ss".into(), "1".into(),
        "-i".into(), source_clip.to_str().context("bad path")?.to_string(),
        "-vf".into(), vf,
        "-frames:v".into(), "1".into(),
        frame_path.to_str().context("bad path")?.to_string(),
    ])
    .await?;

    let font = "/usr/share/fonts/truetype/dejavu/DejaVuSans-Bold.ttf";
    let mut lines: Vec<String> = Vec::new();
    if let Some(cta) = &branding.cta_text {
        if !cta.trim().is_empty() { lines.push(cta.trim().to_string()); }
    }
    if let Some(n) = &branding.channel_name {
        if !n.trim().is_empty() { lines.push(n.trim().to_string()); }
    }
    if let Some(l) = &branding.channel_link {
        if !l.trim().is_empty() { lines.push(l.trim().to_string()); }
    }
    if let Some(ws) = &branding.website {
        if !ws.trim().is_empty() { lines.push(ws.trim().to_string()); }
    }
    let fs = ((w as f64) / 16.0) as u32;
    let start_y = (h as f64 * 0.38) as u32;
    let line_h = (h as f64 * 0.09) as u32;
    let mut filters: Vec<String> = vec![
        format!("zoompan=z='min(zoom+0.0015,1.15)':d={}:s={}x{}:fps=30", (duration * 30.0).max(30.0) as u32, w, h),
        "format=yuv420p".to_string(),
    ];
    for (i, line) in lines.iter().enumerate() {
        filters.push(format!(
            "drawtext=fontfile={}:text='{}':fontsize={}:fontcolor=white:borderw=3:bordercolor=black:x=(w-text_w)/2:y={}",
            font,
            drawtext_escape(line),
            fs,
            start_y + line_h * i as u32
        ));
    }
    run_ffmpeg(&[
        "-y".into(), "-loop".into(), "1".into(),
        "-i".into(), frame_path.to_str().context("bad path")?.to_string(),
        "-f".into(), "lavfi".into(),
        "-i".into(), "anullsrc=channel_layout=stereo:sample_rate=44100".into(),
        "-vf".into(), filters.join(","),
        "-t".into(), duration.to_string(),
        "-c:v".into(), "libx264".into(),
        "-preset".into(), "fast".into(),
        "-crf".into(), "18".into(),
        "-pix_fmt".into(), "yuv420p".into(),
        "-c:a".into(), "aac".into(),
        "-shortest".into(),
        out_path.to_str().context("bad path")?.to_string(),
    ])
    .await?;
    let _ = tokio::fs::remove_file(&frame_path).await;
    Ok(())
}

pub async fn process_narrate_task(db: &DbPool, cfg: &PipelineConfig, output_dir: &Path, task_id_str: &str) -> Result<()> {
    let payload_raw = cfg.novaedit_payload.clone().context("Missing narrate payload")?;
    let payload: NarratePayload =
        serde_json::from_value(payload_raw).context("Invalid narrate payload")?;
    if payload.entries.is_empty() {
        bail!("Narrate compilation has no entries");
    }
    tokio::fs::create_dir_all(output_dir).await?;
    let (out_w, out_h) = output_dimensions(&cfg.aspect_ratio);
    let temp_dir = PathBuf::from(&cfg.temp_dir);
    let slug = slugify_title(if cfg.source_title.trim().is_empty() { "narrated-compilation" } else { &cfg.source_title });

    let mut style = get_caption_style(&cfg.caption_template, &cfg.font_family, cfg.font_size, &cfg.font_color);
    {
        let h = cfg.highlight_color.trim_start_matches('#');
        if h.len() == 6 {
            style.highlight_color = format!("&H00{}{}{}&", &h[4..6], &h[0..2], &h[2..4]);
        }
    }
    style.word_pop = cfg.caption_animation == "word_pop";
    if cfg.caption_pos_y >= 0.0 {
        style.position_y_frac = cfg.caption_pos_y;
    }
    style.position_x_frac = cfg.caption_pos_x.clamp(0.05, 0.95);

    let elevenlabs_key = std::env::var("ELEVENLABS_API_KEY").unwrap_or_default();
    let tts = TtsEngine::new(temp_dir.clone(), elevenlabs_key, cfg.deepgram_api_key.clone());

    // First resolved clip entry (for intro visuals) and last clip entry (for outro).
    let clip_entry_ids: Vec<String> = payload
        .entries
        .iter()
        .filter(|e| e.entry_type == "clip")
        .filter_map(|e| e.clip_id.clone())
        .collect();

    let mut segment_files: Vec<PathBuf> = Vec::new();
    let mut transcript_parts: Vec<String> = Vec::new();
    let mut total_duration = 0.0f64;

    for (idx, entry) in payload.entries.iter().enumerate() {
        if check_cancelled(db, task_id_str).await {
            return Ok(());
        }
        let pct = 5 + ((idx * 80) / payload.entries.len().max(1)) as i32;
        emit_progress(db, task_id_str, pct, &format!("Assembling segment {} of {}…", idx + 1, payload.entries.len()), "processing").await;

        if entry.entry_type == "clip" {
            let clip_id = entry.clip_id.clone().context("Clip entry missing clip_id")?;
            let clip = resolve_clip(db, &clip_id).await?;
            if !clip.file_path.exists() {
                bail!("Selected clip file missing on server: {}", clip.file_path.display());
            }
            if !clip.transcript.is_empty() {
                transcript_parts.push(clip.transcript.clone());
            }
            total_duration += clip.duration;
            segment_files.push(clip.file_path.clone());
            continue;
        }

        if entry.entry_type != "narration" {
            warn!("Skipping unknown narrate entry type: {}", entry.entry_type);
            continue;
        }

        // Resolve narration audio (TTS or uploaded recording). No length limit.
        let audio_path: PathBuf = if entry.voice_mode.as_deref() == Some("upload") {
            let r = entry.audio_ref.clone().context("Narration upload missing audio_ref")?;
            let p = resolve_upload_path(&r, &cfg.temp_dir);
            if !p.exists() {
                bail!("Uploaded narration audio not found: {}", p.display());
            }
            p
        } else {
            let text = entry.text.clone().unwrap_or_default();
            if text.trim().is_empty() {
                bail!("Narration entry {} has no text for TTS", idx + 1);
            }
            let voice = entry.voice.clone().filter(|v| !v.trim().is_empty())
                .unwrap_or_else(|| "aura-2-orion-en".to_string());
            tts.synthesize(&text, idx, "deepgram-aura", &voice).await?
        };
        let audio_dur = get_video_duration(&audio_path).await.unwrap_or(0.0);
        if audio_dur <= 0.0 {
            bail!("Could not measure narration audio duration (entry {})", idx + 1);
        }
        transcript_parts.push(entry.text.clone().unwrap_or_default());

        // Visual source clip: bridge → its clip_id; intro → first clip; outro → last clip.
        let visual_clip_id = if entry.slot.as_deref() == Some("bridge") {
            entry.clip_id.clone().or_else(|| clip_entry_ids.last().cloned())
        } else if entry.slot.as_deref() == Some("outro") {
            clip_entry_ids.last().cloned()
        } else {
            clip_entry_ids.first().cloned()
        };
        let visual_clip_id = visual_clip_id.context("Narration entry has no source clip for its visual")?;
        let vclip = resolve_clip(db, &visual_clip_id).await?;
        let vclip_dur = if vclip.duration > 0.5 { vclip.duration } else { get_video_duration(&vclip.visual_path).await.unwrap_or(10.0) };

        let seg_crop = resolve_crop_position(&cfg.crop_position, idx);
        let seg_stem = format!("{}-seg{:02}", slug, idx + 1);
        let visual_path = output_dir.join(format!("{}_visual.mp4", seg_stem));
        let is_outro_card = entry.slot.as_deref() == Some("outro") && payload.branding.enabled;
        if is_outro_card {
            build_cta_card(&vclip.visual_path, &payload.branding, audio_dur, &visual_path, &cfg.aspect_ratio, &seg_crop).await?;
        } else {
            build_narration_visual(&vclip.visual_path, vclip_dur, audio_dur, &visual_path, &cfg.aspect_ratio, &seg_crop).await?;
        }

        // Mux narration audio onto the (silent) visual.
        let muxed_path = output_dir.join(format!("{}_muxed.mp4", seg_stem));
        if is_outro_card {
            // Card visual already has a silent audio track; replace with narration.
            // Reset timestamps + pad/trim audio to the segment duration so it
            // can never end (or be faded out) early relative to the video.
            run_ffmpeg(&[
                "-y".into(),
                "-i".into(), visual_path.to_str().context("bad path")?.to_string(),
                "-i".into(), audio_path.to_str().context("bad path")?.to_string(),
                "-map".into(), "0:v".into(),
                "-map".into(), "1:a".into(),
                "-af".into(), format!("asetpts=PTS-STARTPTS,apad,atrim=end={audio_dur:.3}"),
                "-c:v".into(), "copy".into(),
                "-c:a".into(), "aac".into(),
                "-t".into(), format!("{audio_dur:.3}"),
                muxed_path.to_str().context("bad path")?.to_string(),
            ])
            .await?;
            let _ = tokio::fs::remove_file(&visual_path).await;
        } else {
            run_ffmpeg(&[
                "-y".into(),
                "-i".into(), visual_path.to_str().context("bad path")?.to_string(),
                "-i".into(), audio_path.to_str().context("bad path")?.to_string(),
                "-map".into(), "0:v".into(),
                "-map".into(), "1:a".into(),
                "-af".into(), format!("asetpts=PTS-STARTPTS,apad,atrim=end={audio_dur:.3}"),
                "-c:v".into(), "libx264".into(),
                "-preset".into(), "fast".into(),
                "-crf".into(), "18".into(),
                "-pix_fmt".into(), "yuv420p".into(),
                "-c:a".into(), "aac".into(),
                "-t".into(), format!("{audio_dur:.3}"),
                muxed_path.to_str().context("bad path")?.to_string(),
            ])
            .await?;
            let _ = tokio::fs::remove_file(&visual_path).await;
        }

        // Burn captions from the narration audio itself (works for TTS and uploads).
        let mut seg_final = muxed_path.clone();
        if cfg.add_subtitles {
            match transcribe_audio(&audio_path, "deepgram", &cfg.deepgram_api_key, Path::new(&cfg.vosk_model_path), Path::new(&cfg.whisper_model_path), Path::new(&cfg.pyannote_segmentation_model_path), Path::new(&cfg.pyannote_embedding_model_path)).await {
                Ok(tr) => {
                    let refs: Vec<&crate::pipeline::transcribe::DeepgramWord> = tr.words.iter().collect();
                    if !refs.is_empty() {
                        let stem = muxed_path.file_stem().unwrap_or_default().to_string_lossy().to_string();
                        match burn_captions(&muxed_path, output_dir, &refs, 0.0, &style, None, audio_dur, out_w, out_h, &stem).await {
                            Ok(p) => {
                                let _ = tokio::fs::remove_file(&muxed_path).await;
                                seg_final = p;
                            }
                            Err(e) => warn!("Narration caption burn failed: {}", e),
                        }
                    }
                }
                Err(e) => warn!("Narration caption transcription failed: {}", e),
            }
        }
        total_duration += audio_dur;
        segment_files.push(seg_final);
    }

    if segment_files.is_empty() {
        bail!("Narration compilation produced no segments");
    }

    // Outro branding card (silent) when enabled and no outro narration row already rendered it.
    let has_outro = payload.entries.iter().any(|e| e.slot.as_deref() == Some("outro"));
    if payload.branding.enabled && !has_outro {
        if let Some(last_clip_id) = clip_entry_ids.last() {
            if let Ok(last_clip) = resolve_clip(db, last_clip_id).await {
                let card_path = output_dir.join(format!("{}-outro-card.mp4", slug));
                let card_crop = resolve_crop_position(&cfg.crop_position, payload.entries.len());
                build_cta_card(&last_clip.visual_path, &payload.branding, 4.0, &output_dir.join(format!("{}-outro-card_src.mp4", slug)), &cfg.aspect_ratio, &card_crop).await.ok();
                let src_card = output_dir.join(format!("{}-outro-card_src.mp4", slug));
                if src_card.exists() {
                    tokio::fs::rename(&src_card, &card_path).await.ok();
                    total_duration += 4.0;
                    segment_files.push(card_path);
                }
            }
        }
    }

    // Final assembly: normalize every segment to output size/fps, concat, optional watermark.
    emit_progress(db, task_id_str, 90, "Assembling final compilation…", "processing").await;
    let final_path = output_dir.join(format!("{}-narrated.mp4", slug));
    let mut args: Vec<String> = vec!["-y".into()];
    for s in &segment_files {
        args.push("-i".into());
        args.push(s.to_str().context("bad path")?.to_string());
    }
    let wm_path: Option<PathBuf> = payload.watermark.upload_ref.as_ref().map(|r| resolve_upload_path(r, &cfg.temp_dir)).filter(|p| p.exists());
    if let Some(wm) = &wm_path {
        args.extend(["-loop".into(), "1".into(), "-i".into(), wm.to_str().context("bad path")?.to_string()]);
    }
    let n = segment_files.len();
    let mut filter = String::new();
    let mut pads = String::new();
    for i in 0..n {
        filter.push_str(&format!(
            "[{i}:v]scale={out_w}:{out_h}:force_original_aspect_ratio=decrease,pad={out_w}:{out_h}:(ow-iw)/2:(oh-ih)/2,setsar=1,fps=30[v{i}];[{i}:a]aresample=44100[a{i}];"
        ));
        pads.push_str(&format!("[v{i}][a{i}]"));
    }
    filter.push_str(&format!("{pads}concat=n={}:v=1:a=1[vcat][a]", n));
    if wm_path.is_some() {
        let pos = match payload.watermark.position.as_deref().unwrap_or("top_right") {
            "top_left" => "(30,30)",
            "bottom_left" => "(30,H-h-30)",
            "bottom_right" => "(W-w-30,H-h-30)",
            _ => "(W-w-30,30)",
        };
        let alpha = payload.watermark.opacity.unwrap_or(0.8).clamp(0.05, 1.0);
        let wm_w = ((out_w as f64) * 0.18) as u32;
        filter.push_str(&format!(
            ";[{n}:v]scale={wm_w}:-1,format=rgba,colorchannelmixer=aa={alpha:.2}[wm];[vcat][wm]overlay={pos}[vout]"
        ));
        args.extend(["-filter_complex".into(), filter, "-map".into(), "[vout]".into(), "-map".into(), "[a]".into()]);
    } else {
        args.extend(["-filter_complex".into(), filter, "-map".into(), "[vcat]".into(), "-map".into(), "[a]".into()]);
    }
    args.extend([
        "-c:v".into(), "libx264".into(),
        "-preset".into(), "fast".into(),
        "-crf".into(), "18".into(),
        "-pix_fmt".into(), "yuv420p".into(),
        "-c:a".into(), "aac".into(),
        "-movflags".into(), "+faststart".into(),
        final_path.to_str().context("bad path")?.to_string(),
    ]);
    run_ffmpeg(&args).await?;

    let filename = final_path.file_name().unwrap_or_default().to_string_lossy().to_string();
    let transcript_text = transcript_parts.join(" ");
    sqlx::query(
        "INSERT INTO generated_clips (id, task_id, clip_order, filename, file_path, start_time, end_time, duration, transcript_text, relevance_score, virality_score, hook_score, engagement_score, value_score, shareability_score, hook_type, hook_title, reasoning) VALUES (?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?)",
    )
    .bind(Uuid::new_v4().to_string())
    .bind(task_id_str)
    .bind(0)
    .bind(&filename)
    .bind(final_path.to_str().unwrap_or_default())
    .bind("00:00")
    .bind(fmt_ts(total_duration))
    .bind(total_duration)
    .bind(&transcript_text)
    .bind(0.0)
    .bind(0)
    .bind(0)
    .bind(0)
    .bind(0)
    .bind(0)
    .bind("compilation")
    .bind("Narrated compilation")
    .bind("Assembled by Narrate workspace")
    .execute(db)
    .await?;

    sqlx::query(
        "UPDATE tasks SET status = 'completed', progress = 100, progress_message = 'Narrated compilation ready!', completed_at = datetime('now'), updated_at = datetime('now') WHERE id = ? AND cancel_requested = 0",
    )
    .bind(task_id_str)
    .execute(db)
    .await?;
    info!("Narrate task {} completed: {} -> {}", task_id_str, total_duration, final_path.display());
    Ok(())
}
