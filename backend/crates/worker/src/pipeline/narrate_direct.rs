//! Narrate Direct ("clip clip clip") — pure planning logic.
//!
//! The plan/validation/slicing math lives here as pure functions over word
//! timestamps so it can be unit-tested without ffmpeg, network, or DB.
//! The async stage flow (download/transcribe/AI/render) is added around
//! these helpers in the same module. See NARRATE_DIRECT_PLAN.md.

use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use tracing::{info, warn};

use novaclip_db::DbPool;

use crate::pipeline::caption::{burn_captions, get_caption_style};
use crate::pipeline::clip::{build_crop_filter, parse_track_entries, render_keyframed_video, render_tracked_video, resolve_crop_position, slugify_title_with_id};
use crate::pipeline::crop::output_dimensions;
use crate::pipeline::download::{
    download_youtube, extract_audio, extract_video_id, fetch_video_title, get_video_duration, resolve_upload_path,
};
use crate::pipeline::transcribe::{transcribe_with_deepgram_ex, DeepgramUtterance, DeepgramWord};
use crate::{check_cancelled, emit_progress, PipelineConfig};

pub const EVIDENCE_CAP_SECS: f64 = 20.0;
pub const SLICE_SECS: f64 = 3.0;
pub const CONFIDENCE_MIN: f64 = 0.65;

// ---------------------------------------------------------------- types

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SourceSentence {
    pub index: usize,
    pub start: f64,
    pub end: f64,
    pub text: String,
    pub word_start_idx: usize,
    pub word_end_idx: usize,
    pub segmentation: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MarkerHit {
    pub word_start_idx: usize,
    pub word_end_idx: usize,
    pub start: f64,
    pub end: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Defect {
    pub code: String,
    pub blocking: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub instruction_index: Option<usize>,
    pub after_word_idx: Option<usize>,
    pub message: String,
    pub say_exactly: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NarrationSlice {
    pub source_start: f64,
    pub source_end: f64,
    pub zone: String,
    pub sweep: u32,
}

// ---------------------------------------------------------------- markers

fn normalize_word(w: &str) -> String {
    w.to_lowercase()
        .chars()
        .filter(|c| c.is_alphanumeric())
        .collect()
}

/// Find every run of exactly three consecutive normalized "clip" words
/// (inter-word gaps < 1.5s). Overlapping runs from 4+ consecutive "clip"s
/// are de-duplicated (first triple wins).
pub fn detect_markers(words: &[DeepgramWord]) -> Vec<MarkerHit> {
    let mut hits = Vec::new();
    if words.len() < 3 {
        return hits;
    }
    let mut i = 0usize;
    while i + 2 < words.len() {
        let is_clip = |j: usize| normalize_word(&words[j].word) == "clip";
        if is_clip(i) && is_clip(i + 1) && is_clip(i + 2)
            && words[i + 1].start - words[i].end < 1.5
            && words[i + 2].start - words[i + 1].end < 1.5
        {
            hits.push(MarkerHit {
                word_start_idx: i,
                word_end_idx: i + 2,
                start: words[i].start,
                end: words[i + 2].end,
            });
            i += 3;
        } else {
            i += 1;
        }
    }
    hits
}

/// Structural marker defects detectable without the AI (pairing only).
/// Semantic defects (empty/nested instructions) are added by the AI-plan
/// validation in the pipeline stage.
pub fn marker_pair_defects(words: &[DeepgramWord], markers: &[MarkerHit]) -> Vec<Defect> {
    let mut defects = Vec::new();
    if markers.is_empty() {
        defects.push(Defect {
            code: "MARKER_NOT_FOUND".to_string(),
            blocking: true,
instruction_index: None,
            after_word_idx: None,
            message: "No 'clip clip clip' marker detected. Re-record saying \"clip… clip… clip…\" (three separated words) where instructions start and end.".to_string(),
            say_exactly: Some("clip clip clip".to_string()),
        });
        let _ = words;
        return defects;
    }
    if markers.len() % 2 == 1 {
        let last = markers.last().unwrap();
        defects.push(Defect {
            code: "UNCLOSED_INTERVAL".to_string(),
            blocking: true,
instruction_index: None,
            after_word_idx: Some(last.word_end_idx),
            message: "An opening 'clip clip clip' has no closing marker. Finish the instruction, then say 'clip clip clip' again and re-upload.".to_string(),
            say_exactly: Some("clip clip clip".to_string()),
        });
    }
    defects
}

// ---------------------------------------------------------------- sentence index

/// Group words into numbered sentences. Deepgram utterances win when
/// present; otherwise punctuation, then silence gaps ≥ 0.8s, with forced
/// breaks on runs > 30s at a ≥ 0.25s gap.
pub fn build_sentence_index(
    words: &[DeepgramWord],
    utterances: &[DeepgramUtterance],
) -> Vec<SourceSentence> {
    let mut out: Vec<SourceSentence> = Vec::new();
    if !utterances.is_empty() && !words.is_empty() {
        for utt in utterances {
            let member: Vec<usize> = words.iter().enumerate()
                .filter(|(_, w)| w.start >= utt.start - 0.05 && w.start < utt.end + 0.05)
                .map(|(i, _)| i)
                .collect();
            if member.is_empty() {
                continue;
            }
            let text = if utt.transcript.trim().is_empty() {
                member.iter().map(|&i| words[i].punctuated_word.as_deref().unwrap_or(&words[i].word)).collect::<Vec<_>>().join(" ")
            } else {
                utt.transcript.clone()
            };
            out.push(SourceSentence {
                index: out.len(),
                start: utt.start,
                end: utt.end,
                text,
                word_start_idx: *member.first().unwrap(),
                word_end_idx: *member.last().unwrap(),
                segmentation: "utterance".to_string(),
            });
        }
        if !out.is_empty() {
            return out;
        }
    }

    if words.is_empty() {
        return out;
    }
    let ends_sentence = |w: &DeepgramWord| {
        let t = w.punctuated_word.as_deref().unwrap_or(&w.word);
        t.ends_with('.') || t.ends_with('?') || t.ends_with('!')
    };
    let mut start_idx = 0usize;
    for i in 0..words.len() {
        let is_last = i + 1 == words.len();
        let gap = if is_last { 0.0 } else { words[i + 1].start - words[i].end };
        let run_dur = words[i].end - words[start_idx].start;
        let brk = is_last
            || ends_sentence(&words[i])
            || gap >= 0.8
            || (run_dur > 30.0 && gap >= 0.25);
        if brk {
            let text = words[start_idx..=i].iter()
                .map(|w| w.punctuated_word.as_deref().unwrap_or(&w.word))
                .collect::<Vec<_>>()
                .join(" ");
            out.push(SourceSentence {
                index: out.len(),
                start: words[start_idx].start,
                end: words[i].end,
                text,
                word_start_idx: start_idx,
                word_end_idx: i,
                segmentation: if is_last || ends_sentence(&words[i]) { "punct" } else if gap >= 0.8 { "gap" } else { "forced" }.to_string(),
            });
            start_idx = i + 1;
        }
    }
    out
}

// ---------------------------------------------------------------- slice planner

fn overlaps(a: (f64, f64), b: (f64, f64)) -> bool {
    a.0 < b.1 - 0.01 && b.0 < a.1 - 0.01
}

/// Deterministic muted-slice planner (plan §9): zones Beg/Mid/End of the
/// usable range (first/last 2:00 excluded; shorter sources shrink the
/// exclusion proportionally), rotation Beg → End → Mid, End pointer walks
/// backwards from the zone end. Slices intersecting evidence ranges or
/// already used in the current sweep are skipped; exhausted zones wrap
/// (sweep + 1) and reuse. Output partitions `narration_dur` exactly.
pub fn plan_narration_slices(
    source_dur: f64,
    narration_dur: f64,
    evidence: &[(f64, f64)],
) -> Vec<NarrationSlice> {
    let mut slices: Vec<NarrationSlice> = Vec::new();
    if source_dur <= 1.0 || narration_dur <= 0.0 {
        return slices;
    }
    let (head, tail) = if source_dur > 480.0 {
        (120.0, 120.0)
    } else {
        (source_dur * 0.1, source_dur * 0.1)
    };
    let usable_start = head.min(source_dur * 0.4);
    let usable_end = (source_dur - tail).max(usable_start + SLICE_SECS);
    let third = (usable_end - usable_start) / 3.0;
    let zones: [(&str, f64, f64); 3] = [
        ("beg", usable_start, usable_start + third),
        ("mid", usable_start + third, usable_start + 2.0 * third),
        ("end", usable_start + 2.0 * third, usable_end),
    ];
    // pointers: beg/mid forward from zone start; end backward from zone end
    let mut ptr: [f64; 3] = [zones[0].1, zones[1].1, zones[2].2];
    let mut sweep: [u32; 3] = [0, 0, 0];
    let rotation = [0usize, 2, 1]; // Beg, End, Mid
    let mut rot = 0usize;
    // (zone_idx, sweep, range) — reuse is allowed only in a later sweep
    let mut used: Vec<(usize, u32, f64, f64)> = Vec::new();
    let mut remaining = narration_dur;
    let mut attempts = 0usize;
    let max_attempts = 20_000 + (narration_dur as usize) * 10;

    while remaining > 0.001 && attempts < max_attempts {
        attempts += 1;
        let zi = rotation[rot % 3];
        rot += 1;
        let (name, z_start, z_end) = zones[zi];
        let (s, e) = if zi == 2 {
            // End zone walks backwards
            if ptr[zi] - SLICE_SECS < z_start {
                ptr[zi] = z_end;
                sweep[zi] += 1;
            }
            let cand = (ptr[zi] - SLICE_SECS, ptr[zi]);
            ptr[zi] -= SLICE_SECS;
            cand
        } else {
            if ptr[zi] + SLICE_SECS > z_end {
                ptr[zi] = z_start;
                sweep[zi] += 1;
            }
            let cand = (ptr[zi], ptr[zi] + SLICE_SECS);
            ptr[zi] += SLICE_SECS;
            cand
        };
        let cand = (s.max(z_start), e.min(z_end));
        if cand.1 - cand.0 < 0.2 {
            continue;
        }
        if evidence.iter().any(|&ev| overlaps(cand, ev))
            || used.iter().any(|&(z, sw, us, ue)| z == zi && sw == sweep[zi] && overlaps(cand, (us, ue)))
        {
            continue;
        }
        let take = remaining.min(cand.1 - cand.0);
        slices.push(NarrationSlice {
            source_start: cand.0,
            source_end: cand.0 + take,
            zone: name.to_string(),
            sweep: sweep[zi],
        });
        used.push((zi, sweep[zi], cand.0, cand.1));
        remaining -= take;
    }
    slices
}

// ---------------------------------------------------------------- boundaries & captions

/// Resolve a sentence range to (start, end, hard_cut) with word-gap
/// snapping (≤0.25s outward, never into neighbouring words) and the
/// 20s hard cap at a word boundary (plan §8, D5).
pub fn resolve_boundaries(
    words: &[DeepgramWord],
    sentences: &[SourceSentence],
    start_sentence: usize,
    end_sentence: usize,
) -> (f64, f64, bool) {
    if sentences.is_empty() || words.is_empty() {
        return (0.0, 0.0, false);
    }
    let si = start_sentence.min(sentences.len() - 1);
    let ei = end_sentence.clamp(si, sentences.len() - 1);
    let sw = sentences[si].word_start_idx.min(words.len() - 1);
    let ew = sentences[ei].word_end_idx.min(words.len() - 1);

    let mut start = words[sw].start;
    if sw > 0 {
        start = (start - 0.25).max(words[sw - 1].end + 0.02);
    }
    let mut end = words[ew].end;
    if ew + 1 < words.len() {
        end = (end + 0.25).min(words[ew + 1].start - 0.02);
    }

    let mut hard_cut = false;
    if end - start > EVIDENCE_CAP_SECS {
        hard_cut = true;
        let limit = start + EVIDENCE_CAP_SECS;
        let mut cut = limit;
        for w in &words[sw..=ew] {
            if w.end <= limit + 1e-9 {
                cut = w.end;
            } else {
                break;
            }
        }
        end = cut;
    }
    (start, end, hard_cut)
}

/// Clone words inside `[range_start, range_end]` shifted onto the final
/// timeline (`final_start` = where the range lands). Used for both VO
/// narration words and source evidence words in the merged caption track.
pub fn shift_words(
    words: &[DeepgramWord],
    range_start: f64,
    range_end: f64,
    final_start: f64,
) -> Vec<DeepgramWord> {
    let shift = final_start - range_start;
    words.iter()
        .filter(|w| w.start >= range_start && w.end <= range_end + 0.5)
        .map(|w| {
            let mut c = w.clone();
            c.start += shift;
            c.end += shift;
            c
        })
        .collect()
}

/// Estimated final duration (D15): kept VO ranges + evidence ranges.
pub fn estimate_duration(kept_vo: &[(f64, f64)], evidence: &[(f64, f64)]) -> f64 {
    let a: f64 = kept_vo.iter().map(|(s, e)| (e - s).max(0.0)).sum();
    let b: f64 = evidence.iter().map(|(s, e)| (e - s).max(0.0)).sum();
    a + b
}

/// Split a continuous slice stream across consecutive narration segments
/// (a slice may be cut across a segment boundary). Each output vec sums
/// exactly to its segment duration (caller guarantees total matches).
pub fn distribute_slices(all: &[NarrationSlice], durations: &[f64]) -> Vec<Vec<NarrationSlice>> {
    let mut out: Vec<Vec<NarrationSlice>> = Vec::new();
    let mut idx = 0usize;
    let mut offset = 0.0f64; // consumed inside all[idx]
    for &dur in durations {
        let mut seg: Vec<NarrationSlice> = Vec::new();
        let mut remaining = dur;
        while remaining > 0.001 {
            let Some(cur) = all.get(idx) else { break };
            let avail = (cur.source_end - cur.source_start) - offset;
            if avail <= 0.001 {
                idx += 1;
                offset = 0.0;
                continue;
            }
            let take = remaining.min(avail);
            seg.push(NarrationSlice {
                source_start: cur.source_start + offset,
                source_end: cur.source_start + offset + take,
                zone: cur.zone.clone(),
                sweep: cur.sweep,
            });
            offset += take;
            remaining -= take;
            if offset >= cur.source_end - cur.source_start - 0.001 {
                idx += 1;
                offset = 0.0;
            }
        }
        out.push(seg);
    }
    out
}

/// One segment of the final timeline, in playback order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TimelineEvent {
    Narration(usize),
    Evidence(usize),
}

/// Order narration ranges and interval evidence the way they occur in the
/// VO recording: the narration range ending at an interval's opening
/// marker plays first, then that interval's evidence; any trailing
/// narration after the last interval plays last. Narration ranges are
/// consumed in recording order, so a recording that OPENS with
/// 'clip clip clip' (no leading narration range) still starts with
/// evidence 0 — index-pairing the two lists would shift every evidence
/// clip one segment late and drop the last one.
pub fn timeline_events(narration_ranges: &[(f64, f64)], interval_open_starts: &[f64]) -> Vec<TimelineEvent> {
    let mut events = Vec::new();
    let mut ni = 0usize;
    for (p, open) in interval_open_starts.iter().enumerate() {
        if ni < narration_ranges.len() && narration_ranges[ni].1 <= *open + 0.06 {
            events.push(TimelineEvent::Narration(ni));
            ni += 1;
        }
        events.push(TimelineEvent::Evidence(p));
    }
    while ni < narration_ranges.len() {
        events.push(TimelineEvent::Narration(ni));
        ni += 1;
    }
    events
}

/// User-approved defect waivers from defect_chat_json: [(code, mode)].
/// Modes: SCRIPT_AUDIO_MARKER_MISMATCH -> "waive"; UNCLOSED_INTERVAL ->
/// "drop_unclosed_tail" | "close_at_eof". Stored by the defect-chat API.
pub fn waived_modes(defect_chat_json: &Option<String>) -> Vec<(String, String)> {
    let v: Value = defect_chat_json.as_deref()
        .and_then(|t| serde_json::from_str(t).ok())
        .unwrap_or(Value::Null);
    let mut out = Vec::new();
    if let Some(obj) = v["waived"].as_object() {
        for (k2, m) in obj {
            if let Some(ms) = m.as_str() {
                if !ms.is_empty() { out.push((k2.clone(), ms.to_string())); }
            }
        }
    }
    out
}

/// Demote waived defects to non-blocking (they stay listed for transparency).
pub fn apply_waivers(defects: &mut Vec<Defect>, waived: &[(String, String)]) {
    if waived.is_empty() { return; }
    for d in defects.iter_mut() {
        if waived.iter().any(|(c, _)| c == &d.code) {
            d.blocking = false;
        }
    }
}

// ------------------------------------------------------------------ async stage flow

async fn run_ffmpeg(args: &[String]) -> Result<()> {
    let status = tokio::process::Command::new("ffmpeg").args(args).status().await?;
    if !status.success() {
        bail!("ffmpeg failed");
    }
    Ok(())
}

/// Audio chain for segment muxes: reset timestamps first (input-seeked
/// audio can carry PTS offsets that make afade evaluate against source
/// coordinates and fade the whole segment to silence), fade in/out, then
/// pad with silence and trim to exactly `dur` so audio never ends early
/// relative to the segment video. Replaces the old `-shortest` behaviour,
/// which cut whichever stream ended first.
fn seg_audio_chain(dur: f64, fade: f64) -> String {
    format!(
        "asetpts=PTS-STARTPTS,afade=t=in:st=0:d={fade},afade=t=out:st={}:d={fade},apad,atrim=end={dur}",
        (dur - fade).max(0.0),
        dur = dur,
        fade = fade,
    )
}

/// Extract an exact audio slice to a WAV (timestamps start at 0). Muxing
/// from WAV avoids second-input `-ss` timestamp inheritance when pairing
/// it with a separately rendered (silent) video segment.
async fn extract_audio_wav(source: &Path, start: f64, dur: f64, out: &Path) -> Result<()> {
    run_ffmpeg(&[
        "-y".into(), "-ss".into(), format!("{start:.3}"), "-i".into(), source.to_str().context("bad path")?.to_string(),
        "-t".into(), format!("{dur:.3}"), "-vn".into(), "-ac".into(), "2".into(), "-ar".into(), "44100".into(),
        "-c:a".into(), "pcm_s16le".into(), out.to_str().context("bad path")?.to_string(),
    ]).await
}

fn free_bytes(dir: &Path) -> u64 {
    let out = std::process::Command::new("df").args(["-P", "-k"]).arg(dir).output();
    let Ok(out) = out else { return 0 };
    let text = String::from_utf8_lossy(&out.stdout);
    for line in text.lines().skip(1) {
        let parts: Vec<&str> = line.split_whitespace().collect();
        if parts.len() >= 4 {
            if let Ok(kb) = parts[3].parse::<u64>() {
                return kb * 1024;
            }
        }
    }
    0
}

/// Dynamic disk gate (D18): refuse only when the estimate exceeds actual
/// free space; absolute floor 1GB protects SQLite from zero-disk writes.
fn check_disk(dir: &Path, needed: u64, what: &str) -> Result<()> {
    let free = free_bytes(dir);
    const FLOOR: u64 = 1_000_000_000;
    if free < FLOOR || needed > free {
        bail!(
            "disk space insufficient for {}: need ~{} MB free (floor {} MB), have {} MB free",
            what,
            needed / 1_000_000,
            FLOOR / 1_000_000,
            free / 1_000_000
        );
    }
    Ok(())
}

fn unix_now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// P8 AI crop for one evidence bracket: 3 screenshots -> Gemini -> keyframes.
/// On failure (after ai_crop's internal retries) stores the provider error and
/// bails — the task pauses; brackets already checkpointed in matches_json
/// (including their AI crops) are reused on resume, never re-billed.
async fn ai_place_evidence(
    db: &DbPool,
    cfg: &PipelineConfig,
    task_id_str: &str,
    source_path: &Path,
    work_dir: &Path,
    st: f64,
    en: f64,
    ii: usize,
    total: usize,
) -> Result<Vec<(f64, f64)>> {
    emit_progress(db, task_id_str, 50 + ((ii * 30 / total.max(1)) as i32), &format!("AI placing crop for moment {} of {}…", ii + 1, total), "processing").await;
    match crate::pipeline::ai_crop::ai_crop_keyframes(cfg, source_path, st, en, work_dir).await {
        Ok(kfs) => Ok(kfs),
        Err(e) => {
            let msg = format!("AI crop failed for moment {}: {} — completed moments are saved; retry to resume", ii + 1, e);
            store_provider_error(db, task_id_str, "ai_crop", &msg).await;
            bail!("{}", msg)
        }
    }
}

fn ai_kfs_to_json(kfs: &[(f64, f64)]) -> Value {
    json!(kfs.iter().map(|(t, x)| json!({"t": t, "x_frac": x})).collect::<Vec<_>>())
}

async fn store_provider_error(db: &DbPool, task_id: &str, stage: &str, error: &str) {
    let payload = json!({"stage": stage, "error": error, "at_unix": unix_now()});
    let _ = sqlx::query(
        "UPDATE narrate_direct_plans SET provider_error_json=?, status='failed', updated_at=datetime('now') WHERE task_id=?",
    )
    .bind(serde_json::to_string(&payload).unwrap_or_default())
    .bind(task_id)
    .execute(db)
    .await;
}

/// Worker-side Gemini JSON call. Errors are returned verbatim (full provider
/// body) so they can be stored/shown untruncated (D17).
/// Salvage a truncated Call-B style JSON reply (output-token cutoff inside
/// a huge verbatim matched_text). Extracts found/start/end/confidence and
/// whatever matched_text prefix survived; the caller re-validates against
/// the source sentences and substitutes verbatim text when fuzzy-only.
fn salvage_truncated_call_b(content: &str) -> Option<Value> {
    fn num_after(content: &str, key: &str) -> Option<f64> {
        let i = content.find(key)? + key.len();
        let rest = content[i..].trim_start().trim_start_matches(':').trim_start();
        let tok: String = rest.chars().take_while(|c| c.is_ascii_digit() || *c == '.' || *c == '-').collect();
        tok.parse::<f64>().ok()
    }
    let ss = num_after(content, "\"start_sentence\"")? as usize;
    let es = num_after(content, "\"end_sentence\"")? as usize;
    let conf = num_after(content, "\"confidence\"").unwrap_or(0.5).clamp(0.0, 1.0);
    let found = content.contains("\"found\": true") || content.contains("\"found\":true");
    let matched = content.find("\"matched_text\"")
        .and_then(|i| content[i..].find('"').map(|q| i + q))
        .map(|q| content[q + 1..].trim_end_matches(|c| c == '"' || c == '}' || c == ',').to_string())
        .unwrap_or_default();
    Some(json!({"found": found, "start_sentence": ss, "end_sentence": es, "confidence": conf, "matched_text": matched, "salvaged_from_truncation": true}))
}

async fn gemini_json_worker(
    cfg: &PipelineConfig,
    system: &str,
    user: String,
    max_tokens: u32,
) -> std::result::Result<Value, String> {
    let key = if !cfg.gemini_api_key.trim().is_empty() {
        cfg.gemini_api_key.clone()
    } else {
        std::env::var("GEMINI_API_KEY").unwrap_or_default()
    };
    if key.trim().is_empty() {
        return Err("Gemini API key required".to_string());
    }
    let model = if cfg.gemini_model.trim().is_empty() {
        "gemini-3.1-flash-lite".to_string()
    } else {
        cfg.gemini_model.clone()
    };
    let body = json!({
        "systemInstruction": {"parts": [{"text": system}]},
        "contents": [{"role": "user", "parts": [{"text": user}]}],
        "generationConfig": {"temperature": 0.2, "maxOutputTokens": max_tokens, "responseMimeType": "application/json"}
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
        .map_err(|e| format!("Gemini transport error: {}", e))?;
    let status = resp.status();
    let text = resp.text().await.map_err(|e| format!("Gemini read error: {}", e))?;
    if !status.is_success() {
        return Err(format!("Gemini HTTP {}: {}", status, text));
    }
    let parsed: Value = serde_json::from_str(&text)
        .map_err(|e| format!("Gemini response parse error: {} — raw: {}", e, text))?;
    if let Some(err) = parsed.get("error") {
        return Err(format!("Gemini error: {}", err));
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
    match serde_json::from_str(&content) {
        Ok(v) => Ok(v),
        Err(e) => match salvage_truncated_call_b(&content) {
            Some(v) => { tracing::warn!("Gemini JSON truncated; salvaged Call-B fields ({} chars)", content.len()); Ok(v) }
            None => Err(format!("Gemini JSON parse error: {} — raw: {}", e, content)),
        },
    }
}

async fn gemini_or_store(
    db: &DbPool,
    task_id: &str,
    cfg: &PipelineConfig,
    stage: &str,
    system: &str,
    user: String,
    max_tokens: u32,
) -> Result<Value> {
    match gemini_json_worker(cfg, system, user, max_tokens).await {
        Ok(v) => Ok(v),
        Err(e) => {
            store_provider_error(db, task_id, stage, &e).await;
            bail!("{}", e)
        }
    }
}

fn normalize_for_match(s: &str) -> String {
    let mut out = String::new();
    let mut last_space = true;
    for c in s.to_lowercase().chars() {
        if c.is_alphanumeric() {
            out.push(c);
            last_space = false;
        } else if !last_space {
            out.push(' ');
            last_space = true;
        }
    }
    out.trim().to_string()
}

fn token_set(s: &str) -> std::collections::HashSet<String> {
    normalize_for_match(s).split_whitespace().map(|w| w.to_string()).collect()
}

fn token_similarity(a: &str, b: &str) -> f64 {
    let sa = token_set(a);
    let sb = token_set(b);
    if sa.is_empty() || sb.is_empty() {
        return 0.0;
    }
    let inter = sa.intersection(&sb).count() as f64;
    let union = sa.union(&sb).count() as f64;
    inter / union
}

fn split_script_sentences(script: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    for ch in script.chars() {
        cur.push(ch);
        if ch == '.' || ch == '?' || ch == '!' || ch == '\n' {
            let t = cur.trim().to_string();
            if !t.is_empty() {
                out.push(t);
            }
            cur.clear();
        }
    }
    let t = cur.trim().to_string();
    if !t.is_empty() {
        out.push(t);
    }
    out
}

/// Monotonic greedy alignment of script sentences onto VO sentences.
/// Returns (aligned_text per VO sentence, notes JSON). Audio timestamps
/// are never touched — alignment only replaces display/match text.
fn align_script(
    vo_sentences: &[SourceSentence],
    script: &str,
) -> (Vec<String>, Value) {
    let script_sents = split_script_sentences(script);
    let mut aligned: Vec<String> = vo_sentences.iter().map(|s| s.text.clone()).collect();
    let mut notes: Vec<Value> = Vec::new();
    if script_sents.is_empty() {
        return (aligned, json!([]));
    }
    let mut j = 0usize;
    for (i, vs) in vo_sentences.iter().enumerate() {
        let mut best: Option<(usize, f64)> = None;
        for k in j..(j + 3).min(script_sents.len()) {
            let sim = token_similarity(&vs.text, &script_sents[k]);
            if best.map(|(_, bs)| sim > bs).unwrap_or(true) {
                best = Some((k, sim));
            }
        }
        match best {
            Some((k, sim)) if sim >= 0.55 => {
                aligned[i] = script_sents[k].clone();
                notes.push(json!({"vo_sentence": i, "script_sentence": k, "similarity": sim, "applied": true}));
                j = k + 1;
            }
            _ => {
                notes.push(json!({"vo_sentence": i, "applied": false}));
            }
        }
    }
    (aligned, Value::Array(notes))
}

fn extract_keyterms(script: &str) -> Vec<String> {
    let mut terms: Vec<String> = vec!["clip".to_string()];
    for tok in script.split_whitespace() {
        let clean: String = tok.chars().filter(|c| c.is_alphanumeric() || *c == '-').collect();
        if clean.len() > 2
            && clean.chars().next().map(|c| c.is_uppercase()).unwrap_or(false)
            && !terms.iter().any(|t| t.eq_ignore_ascii_case(&clean))
        {
            terms.push(clean);
            if terms.len() >= 31 {
                break;
            }
        }
    }
    terms
}

/// Text for a VO word range, preferring script-aligned sentence text for
/// fully covered sentences and raw words for partial edge sentences.
fn aligned_text_for_words(
    words: &[DeepgramWord],
    sentences: &[SourceSentence],
    aligned: &[String],
    w_start: usize,
    w_end_exclusive: usize,
) -> String {
    let mut parts: Vec<String> = Vec::new();
    for (si, s) in sentences.iter().enumerate() {
        if s.word_end_idx < w_start || s.word_start_idx >= w_end_exclusive {
            continue;
        }
        if s.word_start_idx >= w_start && s.word_end_idx < w_end_exclusive {
            parts.push(aligned.get(si).cloned().unwrap_or_else(|| s.text.clone()));
        } else {
            let lo = s.word_start_idx.max(w_start);
            let hi = (s.word_end_idx + 1).min(w_end_exclusive);
            if lo < hi {
                parts.push(
                    words[lo..hi]
                        .iter()
                        .map(|w| w.punctuated_word.as_deref().unwrap_or(&w.word))
                        .collect::<Vec<_>>()
                        .join(" "),
                );
            }
        }
    }
    parts.join(" ")
}

fn count_script_markers(script: &str) -> usize {
    // Normalize the WHOLE script first: "clip,clip,clip" (commas, no spaces)
    // must count as one marker triple, not a single opaque token.
    let toks: Vec<String> = normalize_for_match(script).split_whitespace().map(|s| s.to_string()).collect();
    let mut count = 0usize;
    let mut i = 0usize;
    while i + 2 < toks.len() {
        if toks[i] == "clip" && toks[i + 1] == "clip" && toks[i + 2] == "clip" {
            count += 1;
            i += 3;
        } else {
            i += 1;
        }
    }
    count
}

struct PlanRow {
    vo_ref: Option<String>,
    script_text: Option<String>,
    side_status: Option<String>,
    source_path: Option<String>,
    vo_path: Option<String>,
    edl_json: Option<String>,
    defects_json: Option<String>,
    branding_json: Option<String>,
    source_words_json: Option<String>,
    vo_words_json: Option<String>,
    vo_sentences_json: Option<String>,
    aligned_texts_json: Option<String>,
    segment_plan_json: Option<String>,
    matches_json: Option<String>,
    script_alignment_json: Option<String>,
    source_sentences_json: Option<String>,
    defect_chat_json: Option<String>,
}

fn parse_stored<T: serde::de::DeserializeOwned>(s: &Option<String>) -> Option<T> {
    s.as_deref().and_then(|t| serde_json::from_str::<T>(t).ok())
}

async fn load_plan_row(db: &DbPool, task_id: &str) -> Result<PlanRow> {
    // NOTE: sqlx tuple FromRow caps at 16 columns — defect_chat_json is fetched separately below.
    let row: Option<(Option<String>, Option<String>, Option<String>, Option<String>, Option<String>, Option<String>, Option<String>, Option<String>, Option<String>, Option<String>, Option<String>, Option<String>, Option<String>, Option<String>, Option<String>, Option<String>)> =
        sqlx::query_as(
            "SELECT vo_path, script_text, status, source_path, vo_path, edl_json, defects_json, branding_json, source_words_json, vo_words_json, vo_sentences_json, aligned_texts_json, segment_plan_json, matches_json, script_alignment_json, source_sentences_json FROM narrate_direct_plans WHERE task_id = ?",
        )
        .bind(task_id)
        .fetch_optional(db)
        .await?;
    let (vo_path, script_text, side_status, source_path, _vo_path2, edl_json, defects_json, branding_json, source_words_json, vo_words_json, vo_sentences_json, aligned_texts_json, segment_plan_json, matches_json, script_alignment_json, source_sentences_json) =
        row.context("narrate_direct_plans row missing")?;
    let defect_chat_json: Option<String> = sqlx::query_scalar("SELECT defect_chat_json FROM narrate_direct_plans WHERE task_id = ?")
        .bind(task_id).fetch_optional(db).await.ok().flatten().flatten();
    Ok(PlanRow { vo_ref: vo_path.clone(), script_text, side_status, source_path, vo_path, edl_json, defects_json, branding_json, source_words_json, vo_words_json, vo_sentences_json, aligned_texts_json, segment_plan_json, matches_json, script_alignment_json, source_sentences_json, defect_chat_json })
}

/// VO caption words for one kept narration range, shifted to the final
/// timeline, with script-aligned text where word counts match 1:1.
/// Timestamps always come from the audio words (D7).
fn narration_caption_words(
    vo_words: &[DeepgramWord],
    vo_sentences: &[SourceSentence],
    aligned_texts: &[String],
    vs: f64,
    ve: f64,
    final_start: f64,
) -> Vec<DeepgramWord> {
    let mut out = Vec::new();
    for (wi, word) in vo_words.iter().enumerate() {
        if word.start < vs || word.end > ve + 0.5 {
            continue;
        }
        let mut c = word.clone();
        c.start += final_start - vs;
        c.end += final_start - vs;
        if let Some(sent) = vo_sentences.iter().find(|s| wi >= s.word_start_idx && wi <= s.word_end_idx) {
            if let Some(aligned) = aligned_texts.get(sent.index) {
                let toks: Vec<&str> = aligned.split_whitespace().collect();
                let count = sent.word_end_idx - sent.word_start_idx + 1;
                if toks.len() == count {
                    c.punctuated_word = Some(toks[wi - sent.word_start_idx].to_string());
                }
            }
        }
        out.push(c);
    }
    out
}

async fn set_statuses(db: &DbPool, task_id: &str, status: &str, message: &str) {
    let _ = sqlx::query(
        "UPDATE tasks SET status=?, progress_message=?, updated_at=datetime('now') WHERE id=? AND cancel_requested=0",
    )
    .bind(status)
    .bind(message)
    .bind(task_id)
    .execute(db)
    .await;
}

/// Entry point dispatched from worker lib.rs for source_type="narrate-direct".
/// Owns its status transitions (early-return branch): plan stage ends in
/// needs_rerecord / needs_review / ready; render stage ends completed.
/// Real YouTube title for naming: `cfg.source_title` as stored, unless it is
/// still the raw URL placeholder from submit time — then fetch via yt-dlp
/// (the API also spawns this fetch at submit so the task is named within
/// seconds; this is the guarantee before any filename is derived) and
/// persist it so History/task lists show the real title immediately.
async fn resolve_source_title(db: &DbPool, cfg: &PipelineConfig, task_id_str: &str) -> String {
    let stored = cfg.source_title.trim();
    let placeholder = stored.is_empty()
        || stored.starts_with("http://")
        || stored.starts_with("https://")
        || stored.starts_with("upload://");
    if !placeholder {
        return stored.to_string();
    }
    match fetch_video_title(&cfg.url).await {
        Some(t) => {
            let _ = sqlx::query(
                "UPDATE tasks SET source_title = ? WHERE id = ?",
            )
            .bind(&t)
            .bind(task_id_str)
            .execute(db)
            .await;
            info!("Task {} named from yt-dlp title: {}", task_id_str, t);
            t
        }
        None => stored.to_string(),
    }
}

pub async fn process_narrate_direct_task(
    db: &DbPool,
    cfg: &PipelineConfig,
    output_dir: &Path,
    task_id_str: &str,
) -> Result<()> {
    // Name the task from the real YouTube title as early as processing
    // starts (submit-time spawn usually beat us to it — then this is a no-op).
    let _ = resolve_source_title(db, cfg, task_id_str).await;
    let row = load_plan_row(db, task_id_str).await?;
    if row.side_status.as_deref() == Some("render") {
        render_direct(db, cfg, output_dir, task_id_str, &row).await
    } else {
        plan_direct(db, cfg, output_dir, task_id_str, &row).await
    }
}

async fn run_source_stage(
    db: &DbPool,
    cfg: &PipelineConfig,
    task_id_str: &str,
) -> Result<(PathBuf, f64, Vec<DeepgramWord>, Vec<SourceSentence>)> {
    emit_progress(db, task_id_str, 5, "Downloading source video…", "processing").await;
    let source_path = download_youtube(&cfg.url, &cfg.temp_dir, &cfg.source_quality).await?;
    let source_dur = get_video_duration(&source_path).await.unwrap_or(0.0);
    emit_progress(db, task_id_str, 15, "Transcribing source…", "processing").await;
    let source_audio = extract_audio(&source_path, &cfg.temp_dir).await?;
    let (source_tr, source_utts) = match transcribe_with_deepgram_ex(&source_audio, &cfg.deepgram_api_key, &[], true).await {
        Ok(v) => v,
        Err(e) => {
            let msg = format!("{:?}", e);
            store_provider_error(db, task_id_str, "transcribe_source", &msg).await;
            bail!("{}", msg)
        }
    };
    let sentences = build_sentence_index(&source_tr.words, &source_utts);
    // checkpoint immediately so a later failure never re-transcribes the source
    let _ = sqlx::query(
        "UPDATE narrate_direct_plans SET source_path=?, source_words_json=?, source_sentences_json=?, updated_at=datetime('now') WHERE task_id=?",
    )
    .bind(source_path.to_str().unwrap_or_default())
    .bind(serde_json::to_string(&source_tr.words).unwrap_or_default())
    .bind(serde_json::to_string(&sentences).unwrap_or_default())
    .bind(task_id_str)
    .execute(db)
    .await;
    Ok((source_path, source_dur, source_tr.words, sentences))
}

async fn run_vo_stage(
    db: &DbPool,
    cfg: &PipelineConfig,
    task_id_str: &str,
    vo_path: &Path,
    script: &str,
) -> Result<(Vec<DeepgramWord>, Vec<SourceSentence>, Vec<String>, Value)> {
    emit_progress(db, task_id_str, 30, "Transcribing your narration…", "processing").await;
    let keyterms = extract_keyterms(script);
    let (vo_tr, vo_utts) = match transcribe_with_deepgram_ex(vo_path, &cfg.deepgram_api_key, &keyterms, true).await {
        Ok(v) => v,
        Err(e) => {
            let msg = format!("{:?}", e);
            store_provider_error(db, task_id_str, "transcribe_vo", &msg).await;
            bail!("{}", msg)
        }
    };
    let sentences = build_sentence_index(&vo_tr.words, &vo_utts);
    let (aligned, notes) = align_script(&sentences, script);
    // checkpoint immediately so a later failure never re-transcribes the VO
    let _ = sqlx::query(
        "UPDATE narrate_direct_plans SET vo_words_json=?, vo_sentences_json=?, aligned_texts_json=?, script_alignment_json=?, updated_at=datetime('now') WHERE task_id=?",
    )
    .bind(serde_json::to_string(&vo_tr.words).unwrap_or_default())
    .bind(serde_json::to_string(&sentences).unwrap_or_default())
    .bind(serde_json::to_string(&aligned).unwrap_or_default())
    .bind(serde_json::to_string(&notes).unwrap_or_default())
    .bind(task_id_str)
    .execute(db)
    .await;
    Ok((vo_tr.words, sentences, aligned, notes))
}

async fn plan_direct(
    db: &DbPool,
    cfg: &PipelineConfig,
    output_dir: &Path,
    task_id_str: &str,
    row: &PlanRow,
) -> Result<()> {
    let vo_ref = row.vo_ref.clone().context("VO audio missing: upload a recording first")?;
    let script = row.script_text.clone().unwrap_or_default();
    let temp_dir = PathBuf::from(&cfg.temp_dir);

    // --- source: download + transcribe + sentence index (checkpointed) ---
    // Inputs for a job are immutable (URL/quality/VO/script fixed at create),
    // so stored checkpoints for this task are always safe to reuse on retry.
    // Disk gate (download estimate) applies ONLY when a fresh download is
    // actually needed — a re-plan with a valid source checkpoint on disk
    // must never die on the download estimate (job 7ac3196d: re-plan after
    // defect waivers failed at 874MB free and matching never ran, leaving
    // a stale narration-only EDL that later rendered).
    let ckpt_src_words: Option<Vec<DeepgramWord>> = parse_stored(&row.source_words_json);
    let ckpt_src_sents: Option<Vec<SourceSentence>> = parse_stored(&row.source_sentences_json);
    let reuse_src_ckpt = matches!(&row.source_path, Some(p) if Path::new(p).exists())
        && ckpt_src_words.as_ref().map(|w| !w.is_empty()).unwrap_or(false)
        && ckpt_src_sents.as_ref().map(|s| !s.is_empty()).unwrap_or(false);
    if !reuse_src_ckpt {
        let est: u64 = match cfg.source_quality.as_str() {
            "720" => 350_000_000,
            "1080" => 600_000_000,
            _ => 1_400_000_000,
        };
        check_disk(&temp_dir, est, "source download")?;
    }
    let (source_path, source_dur, source_words_vec, source_sentences) =
        if let (Some(p), Some(words), Some(sents)) = (&row.source_path, &ckpt_src_words, &ckpt_src_sents) {
            let path = PathBuf::from(p);
            if path.exists() && !words.is_empty() && !sents.is_empty() {
                info!("narrate-direct {} reusing source checkpoint ({} words)", task_id_str, words.len());
                let dur = get_video_duration(&path).await.unwrap_or(0.0);
                (path, dur, words.clone(), sents.clone())
            } else {
                run_source_stage(db, cfg, task_id_str).await?
            }
        } else {
            run_source_stage(db, cfg, task_id_str).await?
        };
    if source_dur <= 0.0 {
        bail!("Could not measure source duration");
    }
    if source_sentences.is_empty() {
        bail!("Source transcription produced no sentences");
    }

    // --- VO: transcribe + markers + script alignment (checkpointed) ---
    if check_cancelled(db, task_id_str).await { return Ok(()); }
    let vo_path = resolve_upload_path(&vo_ref, &cfg.temp_dir);
    if !vo_path.exists() {
        bail!("Uploaded narration audio not found: {}", vo_path.display());
    }
    let vo_dur = get_video_duration(&vo_path).await.unwrap_or(0.0);
    let ckpt_vo_words: Option<Vec<DeepgramWord>> = parse_stored(&row.vo_words_json);
    let ckpt_vo_sents: Option<Vec<SourceSentence>> = parse_stored(&row.vo_sentences_json);
    let ckpt_aligned: Option<Vec<String>> = parse_stored(&row.aligned_texts_json);
    let (vo_words_vec, vo_sentences, aligned_texts, alignment_notes) =
        if let (Some(words), Some(sents), Some(aligned)) = (&ckpt_vo_words, &ckpt_vo_sents, &ckpt_aligned) {
            if !words.is_empty() && !sents.is_empty() {
                info!("narrate-direct {} reusing VO checkpoint ({} words)", task_id_str, words.len());
                let notes: Value = parse_stored(&row.script_alignment_json).unwrap_or_else(|| json!([]));
                (words.clone(), sents.clone(), aligned.clone(), notes)
            } else {
                run_vo_stage(db, cfg, task_id_str, &vo_path, &script).await?
            }
        } else {
            run_vo_stage(db, cfg, task_id_str, &vo_path, &script).await?
        };
    let vo_dur = if vo_dur > 0.0 { vo_dur } else { vo_words_vec.last().map(|w| w.end).unwrap_or(0.0) };
    let markers = detect_markers(&vo_words_vec);
    let mut defects: Vec<Defect> = marker_pair_defects(&vo_words_vec, &markers);
    if !script.trim().is_empty() {
        let script_marks = count_script_markers(&script);
        if script_marks != markers.len() {
            defects.push(Defect {
                code: "SCRIPT_AUDIO_MARKER_MISMATCH".to_string(),
                blocking: true,
instruction_index: None,
                after_word_idx: None,
                message: format!(
                    "Script contains {} 'clip clip clip' markers but {} were detected in the audio. Re-record or fix the script so they match.",
                    script_marks, markers.len()
                ),
                say_exactly: Some("clip clip clip".to_string()),
            });
        }
    }

    // --- intervals from marker pairs ---
    struct Interval { instr_text: String, instr_w_start: usize, instr_w_end: usize, evidence: Option<(usize, usize, f64, f64, bool, f64, String)> }
    let mut intervals: Vec<Interval> = Vec::new();
    let mut narration_ranges: Vec<(f64, f64)> = Vec::new(); // (vo_start, vo_end)
    let mut prev_end = 0.0f64;
    let pair_count = markers.len() / 2;
    for p in 0..pair_count {
        let open = &markers[p * 2];
        let close = &markers[p * 2 + 1];
        if open.start > prev_end + 0.05 {
            narration_ranges.push((prev_end, open.start));
        }
        let ws = open.word_end_idx + 1;
        let we = close.word_start_idx;
        let text = aligned_text_for_words(&vo_words_vec, &vo_sentences, &aligned_texts, ws, we);
        intervals.push(Interval { instr_text: text, instr_w_start: ws, instr_w_end: we, evidence: None });
        prev_end = close.end;
    }
    // User-approved waiver: close the final unclosed interval at end-of-audio
    // so its evidence moment is kept (narration after it ends up inside the
    // interval and is dropped — the user chose this in defect chat).
    let waived = waived_modes(&row.defect_chat_json);
    let eof_close = waived.iter().any(|(c, m)| c == "UNCLOSED_INTERVAL" && m == "close_at_eof");
    if eof_close && markers.len() % 2 == 1 && !markers.is_empty() {
        let open = &markers[markers.len() - 1];
        if open.start > prev_end + 0.05 {
            narration_ranges.push((prev_end, open.start));
        }
        let ws = open.word_end_idx + 1;
        let we = vo_words_vec.len();
        // A stray trailing marker with no words after it (job 7ac3196d:
        // "…arrived. clip clip clip" then EOF) is NOT an instruction —
        // closing it at EOF would create an empty interval and a bogus
        // best-candidate match. Only close when instruction words exist.
        if ws < we {
            let text = aligned_text_for_words(&vo_words_vec, &vo_sentences, &aligned_texts, ws, we);
            intervals.push(Interval { instr_text: text, instr_w_start: ws, instr_w_end: we, evidence: None });
        }
        prev_end = vo_dur;
    }
    if markers.len() % 2 == 0 && vo_dur > prev_end + 0.05 {
        narration_ranges.push((prev_end, vo_dur));
    }
    apply_waivers(&mut defects, &waived);
    let has_blocking = defects.iter().any(|d| d.blocking);

    // --- Call A: completeness classification (only when structurally paired) ---
    let mut segment_plan_json = json!(null);
    if !has_blocking && markers.len() >= 2 {
        emit_progress(db, task_id_str, 45, "Checking narration structure…", "processing").await;
        let mut vo_listing = String::new();
        for (i, t) in aligned_texts.iter().enumerate() {
            vo_listing.push_str(&format!("[{}] {}\n", i, t));
        }
        let mut marker_notes = String::new();
        for (mi, m) in markers.iter().enumerate() {
            let sent = vo_sentences.iter().find(|s| m.word_start_idx >= s.word_start_idx && m.word_start_idx <= s.word_end_idx).map(|s| s.index).unwrap_or(0);
            marker_notes.push_str(&format!("marker {} at sentence {}\n", mi, sent));
        }
        let system = "You verify narration structure. The user speaks 'clip clip clip' to open and close instruction intervals. Return ONLY JSON: {\"complete\": bool, \"defects\": [{\"code\": string, \"after_sentence_index\": int, \"message\": string}], \"instruction_ranges\": [{\"instruction_index\": int, \"sentence_start\": int, \"sentence_end\": int}]}. complete=false if any interval is unclosed, empty, or nested. Never invent sentence indices.";
        let user = format!("MARKERS:\n{}\nSENTENCES:\n{}", marker_notes, vo_listing);
        let ckpt_plan: Option<Value> = parse_stored(&row.segment_plan_json).filter(|v: &Value| !v.is_null() && v.get("complete").is_some());
        let v = match ckpt_plan {
            Some(v) => { info!("narrate-direct {} reusing Call A checkpoint", task_id_str); v }
            None => gemini_or_store(db, task_id_str, cfg, "call_a_vo_plan", system, user, 4096).await?,
        };
        segment_plan_json = v.clone();
        if v["complete"].as_bool() == Some(false) {
            if let Some(arr) = v["defects"].as_array() {
                for d in arr {
                    let after_sent = d["after_sentence_index"].as_u64().unwrap_or(0) as usize;
                    let after_word = vo_sentences.get(after_sent).map(|s| s.word_end_idx);
                    defects.push(Defect {
                        code: d["code"].as_str().unwrap_or("UNCLOSED_INTERVAL").to_string(),
                        blocking: true,
instruction_index: None,
                        after_word_idx: after_word,
                        message: d["message"].as_str().unwrap_or("Incomplete 'clip clip clip' interval.").to_string(),
                        say_exactly: Some("clip clip clip".to_string()),
                    });
                }
            }
            if !v["defects"].is_array() || v["defects"].as_array().map(|a| a.is_empty()).unwrap_or(true) {
                defects.push(Defect {
                    code: "UNCLOSED_INTERVAL".to_string(),
                    blocking: true,
instruction_index: None,
                    after_word_idx: markers.last().map(|m| m.word_end_idx),
                    message: "AI reports an incomplete 'clip clip clip' interval.".to_string(),
                    say_exactly: Some("clip clip clip".to_string()),
                });
            }
        }
        // validate AI ranges against engine ranges
        if let Some(ranges) = v["instruction_ranges"].as_array() {
            if ranges.len() != intervals.len() {
                // Quick fix: show the AI its own previous answer + the exact
                // expected count ONCE so it can recount. This is a content
                // correction, NOT a provider retry — transport/quota errors
                // still surface immediately (no automatic retry anywhere).
                // If the recount still mismatches, demote to a visible
                // non-blocking warning: engine intervals are authoritative,
                // so a miscount can no longer false-block a good recording.
                let corr_system = "You previously returned a narration structure JSON, but the number of instruction_ranges was wrong. Return ONLY corrected JSON in the same schema: {\"complete\": bool, \"defects\": [], \"instruction_ranges\": [{\"instruction_index\": int, \"sentence_start\": int, \"sentence_end\": int}]} with EXACTLY the expected number of instruction_ranges — one per interval, in order, indices 0..N-1.";
                let corr_user = format!(
                    "EXPECTED INTERVAL COUNT: {}\nMARKER NOTES:\n{}\nYOUR PREVIOUS ANSWER:\n{}\nSENTENCES:\n{}",
                    intervals.len(),
                    marker_notes,
                    serde_json::to_string(&v).unwrap_or_default(),
                    vo_listing
                );
                match gemini_json_worker(cfg, corr_system, corr_user, 4096).await {
                    Ok(v2) if v2["instruction_ranges"].as_array().map(|a| a.len()) == Some(intervals.len()) => {
                        info!("narrate-direct Call A recount corrected ({} ranges)", intervals.len());
                        segment_plan_json = v2;
                    }
                    Ok(v2) => {
                        let got = v2["instruction_ranges"].as_array().map(|a| a.len()).unwrap_or(0);
                        defects.push(Defect {
                            code: "AI_RANGE_COUNT_MISMATCH".to_string(),
                            blocking: false,
instruction_index: None,
                            after_word_idx: None,
                            message: format!("AI returned {} instruction ranges for {} intervals even after recount — engine intervals used instead (non-blocking).", got, intervals.len()),
                            say_exactly: None,
                        });
                    }
                    Err(e) => {
                        defects.push(Defect {
                            code: "AI_RANGE_COUNT_MISMATCH".to_string(),
                            blocking: false,
instruction_index: None,
                            after_word_idx: None,
                            message: format!("AI recount unavailable ({}); engine intervals used instead (non-blocking).", e),
                            say_exactly: None,
                        });
                    }
                }
            }
        }
    }

    // checkpoint Call A result so a later failure never re-bills it
    if !segment_plan_json.is_null() {
        let _ = sqlx::query("UPDATE narrate_direct_plans SET segment_plan_json=?, updated_at=datetime('now') WHERE task_id=?")
            .bind(serde_json::to_string(&segment_plan_json).unwrap_or_default())
            .bind(task_id_str)
            .execute(db)
            .await;
    }

    // --- Call B per instruction ---
    let corrections_map: std::collections::HashMap<usize, String> = parse_stored::<Vec<Value>>(&row.matches_json)
        .unwrap_or_default().iter()
        .filter_map(|m| {
            let ii = m["instruction_index"].as_u64()? as usize;
            let tx = m["user_correction"].as_str()?.to_string();
            if tx.trim().is_empty() { None } else { Some((ii, tx)) }
        }).collect();
    apply_waivers(&mut defects, &waived);
    let blocking_now = defects.iter().any(|d| d.blocking);
    let mut match_notes: Vec<Value> = Vec::new();
    let mut evidence_ranges: Vec<(f64, f64)> = Vec::new();
    if !blocking_now {
        let ckpt_matches: Vec<Value> = parse_stored(&row.matches_json).unwrap_or_default();
        for c in ckpt_matches.iter().filter(|m| m["user_correction"].is_string() && !m["source_start"].is_number()) {
            match_notes.push(c.clone());
        }
        let total_intervals = intervals.len();
        for (ii, iv) in intervals.iter_mut().enumerate() {
            if check_cancelled(db, task_id_str).await { return Ok(()); }
            emit_progress(db, task_id_str, 50 + ((ii * 30 / total_intervals.max(1)) as i32), &format!("Finding source moment {} of {}…", ii + 1, total_intervals), "processing").await;
            // Resume: reuse a checkpointed match for this bracket (no AI call).
            if let Some(m) = ckpt_matches.iter().find(|m| m["instruction_index"].as_u64() == Some(ii as u64) && m["source_start"].is_number()) {
                let ss = m["start_sentence"].as_u64().unwrap_or(0) as usize;
                let es = m["end_sentence"].as_u64().unwrap_or(0) as usize;
                let st = m["source_start"].as_f64().unwrap_or(0.0);
                let en = m["source_end"].as_f64().unwrap_or(0.0);
                let conf = m["confidence"].as_f64().unwrap_or(0.0);
                let matched = m["matched_text"].as_str().unwrap_or("").to_string();
                let hard = m["flags"].as_array().map(|a| a.iter().any(|f| f.as_str() == Some("HARD_CUT_AT_20S"))).unwrap_or(false);
                info!("narrate-direct {} reusing bracket {} checkpoint", task_id_str, ii);
                evidence_ranges.push((st, en));
                iv.evidence = Some((ss, es, st, en, hard, conf, matched));
                match_notes.push(m.clone());
                // P8: checkpointed match without an AI crop = a previous run
                // paused on this bracket's AI call. Place it now (only this
                // segment's 3 screenshots are re-sent); others stay saved.
                if crate::pipeline::ai_crop::ai_crop_applicable(cfg)
                    && m.get("crop_keyframes").and_then(|c| c.as_array()).map(|a| a.is_empty()).unwrap_or(true)
                {
                    let kfs = ai_place_evidence(db, cfg, task_id_str, &source_path, output_dir, st, en, ii, total_intervals).await?;
                    if let Some(entry) = match_notes.last_mut() {
                        entry["crop_keyframes"] = ai_kfs_to_json(&kfs);
                        entry["crop_source"] = json!("ai");
                    }
                    let _ = sqlx::query("UPDATE narrate_direct_plans SET matches_json=?, updated_at=datetime('now') WHERE task_id=?")
                        .bind(serde_json::to_string(&match_notes).unwrap_or_default())
                        .bind(task_id_str)
                        .execute(db)
                        .await;
                }
                continue;
            }
            match_notes.retain(|m| !(m["instruction_index"].as_u64() == Some(ii as u64) && !m["source_start"].is_number()));
            let windows = source_windows(&source_sentences);
            let mut best: Option<(usize, usize, f64, String, String)> = None; // start_sent, end_sent, conf, matched_text, reasoning
            let mut candidate: Option<(usize, usize, f64, String, String)> = None; // best AI suggestion when found=false
            for (w_lo, w_hi) in &windows {
                let listing: Vec<String> = source_sentences[*w_lo..=*w_hi].iter()
                    .map(|s| format!("[{}] {}…{}", s.index, fmt_mmss(s.start), s.text))
                    .collect();
                let system = "You locate the exact moment in a video transcript that a narration instruction describes. Return ONLY JSON: {\"found\": bool, \"start_sentence\": int, \"end_sentence\": int, \"confidence\": 0..1, \"matched_text\": string, \"reasoning\": string}. Indices MUST be sentence numbers from the list. matched_text MUST copy the cited sentences VERBATIM from the list (even if the transcript misspells/mishears words) but be AT MOST ~240 characters: quote only the shortest phrase spanning the start-quote to the end-quote, NEVER whole long sentences (some transcript sentences run for minutes — quoting them blows up the reply). The transcript may mishear proper names and words (e.g. it may write 'grown academy' where the speaker said 'GR Academy') — if the instruction quote differs from a span only by such mishearings, still return found=true with that span. If nothing matches, return found=false but still fill start_sentence/end_sentence/matched_text with your BEST candidate span (verbatim, confidence <= 0.5). Prefer the span whose meaning matches the instruction; keep it short (whole sentences only).";
                let corr_note = corrections_map.get(&ii).map(|c| format!("\n\nUSER CORRECTION (authoritative — the user is correcting a transcript mishearing; trust this over the instruction wording):\n{}", c)).unwrap_or_default();
                let user = format!("INSTRUCTION:\n{}\n{}\n\nSOURCE SENTENCES:\n{}", iv.instr_text, corr_note, listing.join("\n"));
                let v = gemini_or_store(db, task_id_str, cfg, "call_b_match", system, user, 4096).await?;
                {
                    let ss = v["start_sentence"].as_u64().unwrap_or(0) as usize;
                    let es = v["end_sentence"].as_u64().unwrap_or(0) as usize;
                    let conf = v["confidence"].as_f64().unwrap_or(0.0);
                    let matched = v["matched_text"].as_str().unwrap_or("").to_string();
                    let reasoning = v["reasoning"].as_str().unwrap_or("").to_string();
                    if ss >= *w_lo && es <= *w_hi && ss <= es && valid_matched_text(&source_sentences, ss, es, &matched) {
                        if v["found"].as_bool() == Some(true) {
                            if best.as_ref().map(|b| conf > b.2).unwrap_or(true) {
                                best = Some((ss, es, conf, matched.clone(), reasoning.clone()));
                            }
                        } else if candidate.as_ref().map(|b| conf > b.2).unwrap_or(true) {
                            candidate = Some((ss, es, conf.min(0.5), matched.clone(), reasoning.clone()));
                        }
                    }
                }
            }
            let mut best_was_suggested = false;
            let best = match best { Some(b) => Some(b), None => { best_was_suggested = candidate.is_some(); candidate } };
            match best {
                Some((ss, es, conf, matched, reasoning)) => {
                    let matched = if matched_is_exact(&source_sentences, ss, es, &matched) { matched } else { source_sentences[ss..=es].iter().map(|s| s.text.as_str()).collect::<Vec<_>>().join(" ") };
                    let (st, en, hard) = resolve_boundaries(&source_words_vec, &source_sentences, ss, es);
                    let mut flags: Vec<String> = Vec::new();
                    if hard { flags.push("HARD_CUT_AT_20S".to_string()); }
                    if best_was_suggested { flags.push("AI_SUGGESTED_CANDIDATE".to_string()); }
                    if conf < CONFIDENCE_MIN { flags.push("LOW_CONFIDENCE_MATCH".to_string()); }
                    if evidence_ranges.iter().any(|&ev| st < ev.1 && ev.0 < en) { flags.push("OVERLAPPING_EVIDENCE".to_string()); }
                    if en - st < 1.5 { flags.push("LOW_CONFIDENCE_MATCH".to_string()); }
                    evidence_ranges.push((st, en));
                    iv.evidence = Some((ss, es, st, en, hard, conf, matched.clone()));
                    match_notes.push(json!({"instruction_index": ii, "start_sentence": ss, "end_sentence": es, "source_start": st, "source_end": en, "confidence": conf, "matched_text": matched, "reasoning": reasoning, "instruction_text": iv.instr_text.clone(), "flags": flags, "suggested": best_was_suggested, "user_correction": corrections_map.get(&ii).cloned().unwrap_or_default()}));
                }
                None => {
                    defects.push(Defect {
                        code: "MATCH_NOT_FOUND".to_string(),
                        blocking: true,
instruction_index: Some(ii),
                        after_word_idx: Some(iv.instr_w_end.min(vo_words_vec.len().saturating_sub(1))),
                        message: format!("No confident source moment matched instruction {}: \"{}\"", ii + 1, truncate(&iv.instr_text, 120)),
                        say_exactly: None,
                    });
                    match_notes.push(json!({"instruction_index": ii, "found": false, "instruction_text": iv.instr_text.clone(), "user_correction": corrections_map.get(&ii).cloned().unwrap_or_default()}));
                }
            }
            // checkpoint this bracket immediately (resume skips AI for it)
            let _ = sqlx::query("UPDATE narrate_direct_plans SET matches_json=?, updated_at=datetime('now') WHERE task_id=?")
                .bind(serde_json::to_string(&match_notes).unwrap_or_default())
                .bind(task_id_str)
                .execute(db)
                .await;
            // P8 AI crop for this bracket (evidence only; narration slices keep
            // static crop). Runs AFTER the match checkpoint above, so an AI
            // failure pauses with the Call-B match saved — resume reuses the
            // match and re-sends only this segment's 3 screenshots.
            if crate::pipeline::ai_crop::ai_crop_applicable(cfg) {
                if let Some(ev) = &iv.evidence {
                    let kfs = ai_place_evidence(db, cfg, task_id_str, &source_path, output_dir, ev.2, ev.3, ii, total_intervals).await?;
                    if let Some(entry) = match_notes.iter_mut().find(|m| m["instruction_index"].as_u64() == Some(ii as u64) && m["source_start"].is_number()) {
                        entry["crop_keyframes"] = ai_kfs_to_json(&kfs);
                        entry["crop_source"] = json!("ai");
                    }
                    let _ = sqlx::query("UPDATE narrate_direct_plans SET matches_json=?, updated_at=datetime('now') WHERE task_id=?")
                        .bind(serde_json::to_string(&match_notes).unwrap_or_default())
                        .bind(task_id_str)
                        .execute(db)
                        .await;
                }
            }
        }
    }

    // (matches are checkpointed per-bracket inside the loop below via matches_json)

    // --- EDL assembly ---
    emit_progress(db, task_id_str, 85, "Assembling edit plan…", "processing").await;
    let total_narration: f64 = narration_ranges.iter().map(|(s, e)| e - s).sum();
    let all_slices = plan_narration_slices(source_dur, total_narration, &evidence_ranges);
    let durations: Vec<f64> = narration_ranges.iter().map(|(s, e)| e - s).collect();
    let seg_slices = distribute_slices(&all_slices, &durations);

    let mut segments: Vec<Value> = Vec::new();
    let mut caption_words: Vec<DeepgramWord> = Vec::new();
    let mut cursor = 0.0f64;
    // Emit in true timeline order (see timeline_events): narration before
    // an interval, then that interval's evidence. Index-pairing
    // narration_ranges[ni] with intervals[ni] broke whenever the recording
    // opened with 'clip clip clip' (no leading narration range): the video
    // began with the post-instruction narration, every evidence clip sat
    // one segment late, and the last interval's evidence was dropped.
    let open_starts: Vec<f64> = (0..intervals.len()).map(|p| markers[p * 2].start).collect();
    for event in timeline_events(&narration_ranges, &open_starts) {
        match event {
            TimelineEvent::Narration(ni) => {
                let (vs, ve) = narration_ranges[ni];
                let dur = ve - vs;
                let slices_json: Vec<Value> = seg_slices.get(ni).cloned().unwrap_or_default().iter()
                    .map(|s| json!({"source_start": s.source_start, "source_end": s.source_end, "zone": s.zone, "sweep": s.sweep}))
                    .collect();
                let mut narr_seg = json!({"type": "narration", "vo_start": vs, "vo_end": ve, "final_start": cursor, "slices": slices_json});
                if cfg.crop_position == "colab" {
                    narr_seg["tracking_pending"] = json!(true);
                }
                segments.push(narr_seg);
                // VO caption words with script-aligned text where word counts match
                // 1:1 (timestamps always from audio — plan D7); evidence words below
                // come from the separate source transcript (merged track, plan §10).
                caption_words.extend(narration_caption_words(&vo_words_vec, &vo_sentences, &aligned_texts, vs, ve, cursor));
                cursor += dur;
            }
            TimelineEvent::Evidence(p) => {
                if let Some(iv) = intervals.get(p) {
                    if let Some((ss, es, st, en, _hard, conf, matched)) = &iv.evidence {
                        let flags = match_notes.iter()
                            .find(|m| m["instruction_index"] == json!(p))
                            .and_then(|m| m["flags"].as_array()).cloned().unwrap_or_default();
                        let mut ev_seg = json!({
                            "type": "evidence", "instruction_index": p,
                            "instruction_text": iv.instr_text,
                            "start_sentence": ss, "end_sentence": es,
                            "source_start": st, "source_end": en,
                            "final_start": cursor,
                            "crop": resolve_crop_position(&cfg.crop_position, p), "confidence": conf,
                            "matched_text": matched,
                            "flags": flags, "acked": false
                        });
                        // P8: AI-placed crop from the bracket checkpoint (if any) —
                        // render_direct prefers crop_keyframes over the static crop.
                        if let Some(m) = match_notes.iter().find(|m| m["instruction_index"].as_u64() == Some(p as u64)) {
                            if let Some(kfs) = m.get("crop_keyframes").filter(|c| c.as_array().map(|a| !a.is_empty()).unwrap_or(false)) {
                                ev_seg["crop_keyframes"] = kfs.clone();
                                ev_seg["crop_source"] = json!("ai");
                            }
                        }
                        if cfg.crop_position == "colab" {
                            ev_seg["tracking_pending"] = json!(true);
                        }
                        segments.push(ev_seg);
                        let cap_start = caption_words.len();
                        caption_words.extend(shift_words(&source_words_vec, *st, *en, cursor));
                        if let Some(corr) = corrections_map.get(&p) {
                            apply_quoted_correction(&mut caption_words[cap_start..], corr);
                        }
                        cursor += en - st;
                    }
                }
            }
        }
    }
    caption_words.sort_by(|a, b| a.start.partial_cmp(&b.start).unwrap_or(std::cmp::Ordering::Equal));
    let total_est = estimate_duration(&narration_ranges, &evidence_ranges);
    let branding: Value = row.branding_json.as_deref()
        .and_then(|s| serde_json::from_str::<Value>(s).ok())
        .unwrap_or_else(|| json!({"enabled": false}));
    let edl = json!({
        "version": 1, "vo_version": 1, "source_duration": source_dur,
        "estimated_duration": total_est,
        "branding": branding,
        "segments": segments,
        "caption_words": caption_words.iter().map(|w| json!({
            "word": w.word, "start": w.start, "end": w.end,
            "confidence": w.confidence, "punctuated_word": w.punctuated_word
        })).collect::<Vec<_>>()
    });

    let blocking = defects.iter().any(|d| d.blocking);
    let review_flags = match_notes.iter().any(|m| m["flags"].as_array().map(|a| !a.is_empty()).unwrap_or(false));
    let final_status = if blocking { "needs_rerecord" } else if review_flags { "needs_review" } else { "ready" };
    let final_msg = match final_status {
        "needs_rerecord" => "Narration structure is incomplete — see defects and re-record.",
        "needs_review" => "Edit plan ready — review flagged moments, then render.",
        _ => "Edit plan ready — render when ready.",
    };

    sqlx::query(
        "UPDATE narrate_direct_plans SET source_path=?, vo_path=?, source_words_json=?, vo_words_json=?, vo_sentences_json=?, aligned_texts_json=?, source_sentences_json=?, script_alignment_json=?, segment_plan_json=?, defects_json=?, matches_json=?, edl_json=?, edl_version=1, status=?, updated_at=datetime('now') WHERE task_id=?",
    )
    .bind(source_path.to_str().unwrap_or_default())
    .bind(vo_path.to_str().unwrap_or_default())
    .bind(serde_json::to_string(&source_words_vec).unwrap_or_default())
    .bind(serde_json::to_string(&vo_words_vec).unwrap_or_default())
    .bind(serde_json::to_string(&vo_sentences).unwrap_or_default())
    .bind(serde_json::to_string(&aligned_texts).unwrap_or_default())
    .bind(serde_json::to_string(&source_sentences).unwrap_or_default())
    .bind(serde_json::to_string(&alignment_notes).unwrap_or_default())
    .bind(serde_json::to_string(&segment_plan_json).unwrap_or_default())
    .bind(serde_json::to_string(&defects).unwrap_or_default())
    .bind(serde_json::to_string(&match_notes).unwrap_or_default())
    .bind(serde_json::to_string(&edl).unwrap_or_default())
    .bind(final_status)
    .bind(task_id_str)
    .execute(db)
    .await?;

    set_statuses(db, task_id_str, final_status, final_msg).await;
    let _ = output_dir;
    info!("narrate-direct plan {} -> {} ({} segments, est {:.1}s)", task_id_str, final_status, intervals.len(), total_est);
    Ok(())
}

fn truncate(s: &str, n: usize) -> String {
    if s.chars().count() <= n { s.to_string() } else { format!("{}…", s.chars().take(n).collect::<String>()) }
}

fn fmt_mmss(secs: f64) -> String {
    let s = secs.max(0.0) as u64;
    format!("{:02}:{:02}", s / 60, s % 60)
}

fn matched_is_exact(sentences: &[SourceSentence], ss: usize, es: usize, matched: &str) -> bool {
    if matched.trim().is_empty() || ss > es || es >= sentences.len() {
        return false;
    }
    let concat: Vec<&str> = sentences[ss..=es].iter().map(|s| s.text.as_str()).collect();
    normalize_for_match(&concat.join(" ")).contains(&normalize_for_match(matched))
}

fn levenshtein(a: &str, b: &str) -> usize {
    let a: Vec<char> = a.chars().collect();
    let b: Vec<char> = b.chars().collect();
    if a.is_empty() { return b.len(); }
    if b.is_empty() { return a.len(); }
    let mut prev: Vec<usize> = (0..=b.len()).collect();
    let mut cur: Vec<usize> = vec![0; b.len() + 1];
    for i in 1..=a.len() {
        cur[0] = i;
        for j in 1..=b.len() {
            let cost = if a[i - 1] == b[j - 1] { 0 } else { 1 };
            cur[j] = (prev[j] + 1).min(cur[j - 1] + 1).min(prev[j - 1] + cost);
        }
        std::mem::swap(&mut prev, &mut cur);
    }
    prev[b.len()]
}

/// Token-level tolerance for STT mishearings of names/words
/// (e.g. instruction "GR Academy" vs source transcript "grown academy").
fn tokens_approx_equal(a: &str, b: &str) -> bool {
    if a == b { return true; }
    let (short, long) = if a.len() <= b.len() { (a, b) } else { (b, a) };
    if short.len() >= 2 && long.starts_with(short) { return true; }
    levenshtein(a, b) <= 2
}

fn fuzzy_token_window(source_tokens: &[String], matched_tokens: &[String]) -> bool {
    if matched_tokens.is_empty() || matched_tokens.len() > source_tokens.len() { return false; }
    let need = ((matched_tokens.len() as f64) * 0.8).ceil() as usize;
    for win in source_tokens.windows(matched_tokens.len()) {
        let hits = win.iter().zip(matched_tokens.iter()).filter(|(s, m)| tokens_approx_equal(s, m)).count();
        if hits >= need { return true; }
    }
    false
}

fn valid_matched_text(sentences: &[SourceSentence], ss: usize, es: usize, matched: &str) -> bool {
    if matched_is_exact(sentences, ss, es, matched) { return true; }
    if matched.trim().is_empty() || ss > es || es >= sentences.len() { return false; }
    let concat: Vec<&str> = sentences[ss..=es].iter().map(|s| s.text.as_str()).collect();
    let src_tokens: Vec<String> = normalize_for_match(&concat.join(" ")).split_whitespace().map(|s| s.to_string()).collect();
    let mat_tokens: Vec<String> = normalize_for_match(matched).split_whitespace().map(|s| s.to_string()).collect();
    fuzzy_token_window(&src_tokens, &mat_tokens)
}

/// Apply a user correction's quoted phrase to caption words in-place
/// (text only — timestamps/word positions never change). 1:1 token
/// alignment against a fuzzily-matching contiguous span; no-op if none.
fn apply_quoted_correction(words: &mut [DeepgramWord], correction: &str) {
    let quoted: Vec<String> = correction.split(['"', '\u{201c}', '\u{201d}']).filter(|s| s.split_whitespace().count() >= 2).map(|s| s.to_string()).collect();
    // Correction convention: "...wrote <garbled> ... actually says <correct>" —
    // the LAST quoted span is the replacement wording.
    let Some(phrase) = quoted.last() else { return };
    let phrase_tokens: Vec<String> = phrase.split_whitespace().map(|s| normalize_for_match(s)).filter(|s| !s.is_empty()).collect();
    if phrase_tokens.is_empty() || words.len() < phrase_tokens.len() { return; }
    let word_tokens: Vec<String> = words.iter().map(|w| normalize_for_match(&w.word)).collect();
    for start in 0..=(words.len() - phrase_tokens.len()) {
        let win = &word_tokens[start..start + phrase_tokens.len()];
        let hits = win.iter().zip(phrase_tokens.iter()).filter(|(s, m)| tokens_approx_equal(s, m)).count();
        if hits >= ((phrase_tokens.len() as f64) * 0.8).ceil() as usize {
            for (k, w) in words[start..start + phrase_tokens.len()].iter_mut().enumerate() {
                let clean: String = phrase.split_whitespace().nth(k).unwrap_or("").trim_matches(|c: char| !c.is_alphanumeric()).to_string();
                if !clean.is_empty() {
                    w.word = clean.clone();
                    if w.punctuated_word.is_some() { w.punctuated_word = Some(clean); }
                }
            }
            return;
        }
    }
}

/// Sentence-index windows for Call B: one window normally; 600s windows
/// with 60s overlap (global indices) for very long sources.
fn source_windows(sentences: &[SourceSentence]) -> Vec<(usize, usize)> {
    if sentences.is_empty() {
        return Vec::new();
    }
    let total_span = sentences.last().unwrap().end - sentences.first().unwrap().start;
    if sentences.len() <= 1500 || total_span <= 900.0 {
        return vec![(0, sentences.len() - 1)];
    }
    let mut windows = Vec::new();
    let start0 = sentences.first().unwrap().start;
    let mut w_start_time = start0;
    while w_start_time < sentences.last().unwrap().end {
        let w_end_time = w_start_time + 600.0;
        let lo = sentences.iter().position(|s| s.end > w_start_time).unwrap_or(sentences.len() - 1);
        let hi = sentences.iter().rposition(|s| s.start < w_end_time).unwrap_or(lo);
        windows.push((lo, hi));
        w_start_time += 540.0;
    }
    windows
}

fn drawtext_escape(s: &str) -> String {
    s.replace('\\', "\\\\").replace(':', "\\:").replace('\'', "\\'")
}

/// Outro CTA card (opt-in per job, D12): frozen source frame + slow zoom +
/// branding lines + silent audio track. Mirrors pipeline/narrate.rs.
async fn build_cta_card_direct(
    source: &Path,
    branding: &Value,
    duration: f64,
    out_path: &Path,
    aspect: &str,
    crop_position: &str,
) -> Result<()> {
    let (w, h) = output_dimensions(aspect);
    let parent = out_path.parent().unwrap_or(Path::new("."));
    let stem = out_path.file_stem().unwrap_or_default().to_string_lossy().to_string();
    let frame_path = parent.join(format!("{}_frame.png", stem));
    let cf = build_crop_filter(aspect, crop_position);
    let vf = if cf.is_empty() {
        format!("scale={}:{}:force_original_aspect_ratio=increase,crop={}:{}", w, h, w, h)
    } else {
        cf
    };
    run_ffmpeg(&[
        "-y".into(), "-ss".into(), "1".into(), "-i".into(), source.to_str().context("bad path")?.to_string(),
        "-vf".into(), vf, "-frames:v".into(), "1".into(),
        frame_path.to_str().context("bad path")?.to_string(),
    ]).await?;

    let font = "/usr/share/fonts/truetype/dejavu/DejaVuSans-Bold.ttf";
    let mut lines: Vec<String> = Vec::new();
    for key in ["cta_text", "channel_name", "channel_link", "website"] {
        if let Some(t) = branding[key].as_str() {
            if !t.trim().is_empty() {
                lines.push(t.trim().to_string());
            }
        }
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
        "-y".into(), "-loop".into(), "1".into(), "-i".into(), frame_path.to_str().context("bad path")?.to_string(),
        "-f".into(), "lavfi".into(), "-i".into(), "anullsrc=channel_layout=stereo:sample_rate=44100".into(),
        "-vf".into(), filters.join(","), "-t".into(), duration.to_string(),
        "-c:v".into(), "libx264".into(), "-preset".into(), "fast".into(), "-crf".into(), "18".into(), "-pix_fmt".into(), "yuv420p".into(),
        "-c:a".into(), "aac".into(), "-shortest".into(),
        out_path.to_str().context("bad path")?.to_string(),
    ]).await?;
    let _ = tokio::fs::remove_file(&frame_path).await;
    Ok(())
}

fn crop_vf(aspect: &str, crop_position: &str, out_w: u32, out_h: u32) -> String {
    let cf = build_crop_filter(aspect, crop_position);
    if cf.is_empty() {
        format!("scale={}:{}:force_original_aspect_ratio=increase,crop={}:{},setsar=1,fps=30", out_w, out_h, out_w, out_h)
    } else {
        format!("{},fps=30", cf)
    }
}

async fn render_direct(
    db: &DbPool,
    cfg: &PipelineConfig,
    output_dir: &Path,
    task_id_str: &str,
    row: &PlanRow,
) -> Result<()> {
    let source_path = PathBuf::from(row.source_path.clone().context("source_path missing on plan row")?);
    let vo_path = PathBuf::from(row.vo_path.clone().context("vo_path missing on plan row")?);
    let edl: Value = serde_json::from_str(row.edl_json.as_deref().context("edl_json missing")?).context("invalid stored EDL")?;

    // render gates: blocking defects + unacknowledged low-confidence
    if let Some(defects) = row.defects_json.as_deref().and_then(|s| serde_json::from_str::<Value>(s).ok()) {
        if let Some(arr) = defects.as_array() {
            if arr.iter().any(|d| d["blocking"].as_bool() == Some(true)) {
                bail!("Render refused: blocking defects present (needs_rerecord)");
            }
        }
    }
    let segments = edl["segments"].as_array().context("EDL has no segments")?.clone();
    // Stale-plan gate: if the VO contains clip…clip…clip… instruction
    // intervals, the EDL MUST contain one evidence segment per interval.
    // A narration-only EDL means analysis was blocked/failed before
    // matching ran (e.g. waivers demoted defects but the re-plan died on
    // disk) — rendering it silently produces a narration-only video.
    {
        let vo_words: Vec<DeepgramWord> = parse_stored(&row.vo_words_json).unwrap_or_default();
        let markers_found = detect_markers(&vo_words);
        let n_markers = markers_found.len();
        if n_markers >= 2 {
            let eof_close = waived_modes(&row.defect_chat_json)
                .iter().any(|(c, m)| c == "UNCLOSED_INTERVAL" && m == "close_at_eof");
            // EOF-closed interval counts only when words follow the stray
            // opening marker (mirrors plan_direct); a trailing marker at
            // EOF with nothing after it is not an instruction.
            let eof_has_words = n_markers % 2 == 1
                && markers_found.last().map(|m| m.word_end_idx + 1 < vo_words.len()).unwrap_or(false);
            let expected = n_markers / 2 + if eof_close && eof_has_words { 1 } else { 0 };
            let have = segments.iter().filter(|s| s["type"] == "evidence").count();
            if have < expected {
                bail!("Render refused: this plan has {} of {} instruction moments matched — the analysis is stale or incomplete. Click \"Retry analysis\" and wait for the edit plan to finish, then render again.", have, expected);
            }
        }
    }
    for seg in &segments {
        if seg["type"] == "evidence" {
            let conf = seg["confidence"].as_f64().unwrap_or(1.0);
            if conf < CONFIDENCE_MIN && seg["acked"].as_bool() != Some(true) {
                bail!("Render refused: unacknowledged low-confidence evidence at instruction {}", seg["instruction_index"]);
            }
            // P10: Colab mode requires imported tracking for every evidence segment.
            if cfg.crop_position == "colab"
                && seg.get("tracking_rects").and_then(|r| r.as_array()).map(|a| a.is_empty()).unwrap_or(true)
            {
                bail!("Render refused: Colab tracking JSON missing for moment {} — download its Colab bundle, run tracking, and import the JSON first", seg["instruction_index"].as_u64().unwrap_or(0) + 1);
            }
        }
    }
    let (src_w, src_h) = crate::pipeline::edit::probe_size(source_path.to_str().unwrap_or_default()).await.unwrap_or((1920, 1080));

    let mut total_est = edl["estimated_duration"].as_f64().unwrap_or(0.0);
    let src_len = tokio::fs::metadata(&source_path).await.map(|m| m.len()).unwrap_or(0);
    let needed = src_len + (total_est * 2_000_000.0) as u64 + 500_000_000;
    check_disk(output_dir, needed, "render")?;

    let (out_w, out_h) = output_dimensions(&cfg.aspect_ratio);
    // Output filename slug: real YouTube title + video ID (dedupes same-title
    // videos and makes re-renders of one video land on the same name).
    let title = resolve_source_title(db, cfg, task_id_str).await;
    let slug = slugify_title_with_id(
        if title.trim().is_empty() { "narrated-direct" } else { &title },
        extract_video_id(&cfg.url).as_deref(),
    );
    let mut seg_files: Vec<PathBuf> = Vec::new();

    for (i, seg) in segments.iter().enumerate() {
        if check_cancelled(db, task_id_str).await { return Ok(()); }
        let pct = 10 + ((i * 70 / segments.len().max(1)) as i32);
        emit_progress(db, task_id_str, pct, &format!("Rendering segment {} of {}…", i + 1, segments.len()), "processing").await;
        let out_path = output_dir.join(format!("{}-seg{:02}.mp4", slug, i + 1));
        match seg["type"].as_str().unwrap_or("") {
            "narration" => {
                let vs = seg["vo_start"].as_f64().unwrap_or(0.0);
                let ve = seg["vo_end"].as_f64().unwrap_or(vs);
                let dur = (ve - vs).max(0.1);
                let slices = seg["slices"].as_array().cloned().unwrap_or_default();
                let vf = crop_vf(&cfg.aspect_ratio, &resolve_crop_position(&cfg.crop_position, i), out_w, out_h);
                // P12: optional imported tracking for narration visuals. Rects
                // are relative to the composed segment timeline; each slice
                // re-renders tracked from its own source range with its
                // sub-range of entries (t shifted by the slice offset).
                let narr_entries = seg["tracking_rects"].as_array()
                    .map(|arr| parse_track_entries(arr))
                    .unwrap_or_default();
                let mut parts: Vec<PathBuf> = Vec::new();
                let mut slice_offset = 0.0f64;
                for (j, sl) in slices.iter().enumerate() {
                    let ss = sl["source_start"].as_f64().unwrap_or(0.0);
                    let se = sl["source_end"].as_f64().unwrap_or(ss);
                    let part = output_dir.join(format!("{}-seg{:02}-slice{:03}.mp4", slug, i + 1, j));
                    let sub: Vec<crate::pipeline::clip::TrackEntry> = narr_entries.iter()
                        .filter(|e| e.t >= slice_offset && e.t < slice_offset + (se - ss).max(0.1))
                        .map(|e| crate::pipeline::clip::TrackEntry { t: e.t - slice_offset, rects: e.rects.clone(), stacked: e.stacked })
                        .collect();
                    if !sub.is_empty() {
                        let joined = render_tracked_video(&source_path, output_dir, &format!("{}-seg{:02}-slice{:03}-tk", slug, i + 1, j), ss, se, &cfg.aspect_ratio, &sub, src_w, src_h).await?;
                        tokio::fs::rename(&joined, &part).await?;
                    } else {
                        run_ffmpeg(&[
                            "-y".into(), "-ss".into(), ss.to_string(), "-i".into(), source_path.to_str().context("bad path")?.to_string(),
                            "-t".into(), (se - ss).to_string(), "-vf".into(), vf.clone(), "-an".into(),
                            "-c:v".into(), "libx264".into(), "-preset".into(), "fast".into(), "-crf".into(), "18".into(), "-pix_fmt".into(), "yuv420p".into(),
                            part.to_str().context("bad path")?.to_string(),
                        ]).await?;
                    }
                    slice_offset += (se - ss).max(0.0);
                    parts.push(part);
                }
                let visual_path = if parts.len() == 1 {
                    parts[0].clone()
                } else if parts.is_empty() {
                    bail!("narration segment {} has no slices", i + 1);
                } else {
                    let list_path = output_dir.join(format!("{}-seg{:02}-list.txt", slug, i + 1));
                    let mut list = String::new();
                    for p in &parts {
                        list.push_str(&format!("file '{}'\n", p.to_str().unwrap_or_default().replace('\'', "'\\''")));
                    }
                    tokio::fs::write(&list_path, list).await?;
                    let joined = output_dir.join(format!("{}-seg{:02}-joined.mp4", slug, i + 1));
                    run_ffmpeg(&[
                        "-y".into(), "-f".into(), "concat".into(), "-safe".into(), "0".into(), "-i".into(), list_path.to_str().context("bad path")?.to_string(),
                        "-c:v".into(), "libx264".into(), "-preset".into(), "fast".into(), "-crf".into(), "18".into(), "-pix_fmt".into(), "yuv420p".into(),
                        joined.to_str().context("bad path")?.to_string(),
                    ]).await?;
                    let _ = tokio::fs::remove_file(&list_path).await;
                    joined
                };
                let vo_wav = output_dir.join(format!("{}-seg{:02}-vo.wav", slug, i + 1));
                extract_audio_wav(&vo_path, vs, dur, &vo_wav).await?;
                let afade = seg_audio_chain(dur, 0.03);
                let mux_res = run_ffmpeg(&[
                    "-y".into(), "-i".into(), visual_path.to_str().context("bad path")?.to_string(),
                    "-i".into(), vo_wav.to_str().context("bad path")?.to_string(),
                    "-t".into(), dur.to_string(), "-map".into(), "0:v".into(), "-map".into(), "1:a".into(),
                    "-af".into(), afade, "-c:v".into(), "copy".into(), "-c:a".into(), "aac".into(), "-b:a".into(), "192k".into(),
                    out_path.to_str().context("bad path")?.to_string(),
                ]).await;
                let _ = tokio::fs::remove_file(&vo_wav).await;
                mux_res?;
                for p in &parts { let _ = tokio::fs::remove_file(p).await; }
                if visual_path.to_str() != parts.first().and_then(|p| p.to_str()) {
                    let _ = tokio::fs::remove_file(&visual_path).await;
                }
            }
            "evidence" => {
                let ss = seg["source_start"].as_f64().unwrap_or(0.0);
                let se = seg["source_end"].as_f64().unwrap_or(ss);
                let dur = (se - ss).max(0.1);
                let afade = seg_audio_chain(dur, 0.08);
                let kfs: Vec<(f64, f64)> = seg["crop_keyframes"].as_array()
                    .map(|arr| arr.iter().filter_map(|k| Some((k["t"].as_f64()?, k["x_frac"].as_f64()?.clamp(0.0, 1.0)))).collect())
                    .unwrap_or_default();
                // P10/P11: imported Colab tracking entries take precedence.
                let trects = seg["tracking_rects"].as_array()
                    .map(|arr| parse_track_entries(arr))
                    .unwrap_or_default();
                if !trects.is_empty() {
                    let prefix = format!("{}-seg{:02}-evtk", slug, i + 1);
                    let joined = render_tracked_video(&source_path, output_dir, &prefix, ss, se, &cfg.aspect_ratio, &trects, src_w, src_h).await?;
                    let src_wav = output_dir.join(format!("{}-seg{:02}-src.wav", slug, i + 1));
                    extract_audio_wav(&source_path, ss, dur, &src_wav).await?;
                    let res = run_ffmpeg(&[
                        "-y".into(), "-i".into(), joined.to_str().context("bad path")?.to_string(),
                        "-i".into(), src_wav.to_str().context("bad path")?.to_string(),
                        "-t".into(), dur.to_string(), "-map".into(), "0:v".into(), "-map".into(), "1:a".into(),
                        "-af".into(), afade.clone(), "-c:v".into(), "copy".into(), "-c:a".into(), "aac".into(), "-b:a".into(), "192k".into(),
                        out_path.to_str().context("bad path")?.to_string(),
                    ]).await;
                    let _ = tokio::fs::remove_file(&src_wav).await;
                    let _ = tokio::fs::remove_file(&joined).await;
                    res?;
                } else if !kfs.is_empty() {
                    // User-placed keyframed crop: silent keyframed video + source audio w/ fades
                    let prefix = format!("{}-seg{:02}-evkf", slug, i + 1);
                    let joined = render_keyframed_video(&source_path, output_dir, &prefix, ss, se, &cfg.aspect_ratio, &kfs).await?;
                    let src_wav = output_dir.join(format!("{}-seg{:02}-src.wav", slug, i + 1));
                    extract_audio_wav(&source_path, ss, dur, &src_wav).await?;
                    let res = run_ffmpeg(&[
                        "-y".into(), "-i".into(), joined.to_str().context("bad path")?.to_string(),
                        "-i".into(), src_wav.to_str().context("bad path")?.to_string(),
                        "-t".into(), dur.to_string(), "-map".into(), "0:v".into(), "-map".into(), "1:a".into(),
                        "-af".into(), afade.clone(), "-c:v".into(), "copy".into(), "-c:a".into(), "aac".into(), "-b:a".into(), "192k".into(),
                        out_path.to_str().context("bad path")?.to_string(),
                    ]).await;
                    let _ = tokio::fs::remove_file(&src_wav).await;
                    let _ = tokio::fs::remove_file(&joined).await;
                    res?;
                } else {
                    let crop_raw = seg["crop"].as_str().unwrap_or(&cfg.crop_position);
                    let crop = resolve_crop_position(crop_raw, seg["instruction_index"].as_u64().unwrap_or(i as u64) as usize);
                    let vf = crop_vf(&cfg.aspect_ratio, &crop, out_w, out_h);
                    run_ffmpeg(&[
                        "-y".into(), "-ss".into(), ss.to_string(), "-i".into(), source_path.to_str().context("bad path")?.to_string(),
                        "-t".into(), dur.to_string(), "-vf".into(), vf, "-af".into(), afade,
                        "-c:v".into(), "libx264".into(), "-preset".into(), "fast".into(), "-crf".into(), "18".into(), "-pix_fmt".into(), "yuv420p".into(),
                        "-c:a".into(), "aac".into(), "-b:a".into(), "192k".into(),
                        out_path.to_str().context("bad path")?.to_string(),
                    ]).await?;
                }
            }
            _ => continue,
        }
        seg_files.push(out_path);
    }
    // opt-in outro CTA card (default off, D12) — silent 4s card appended last
    if edl["branding"]["enabled"].as_bool() == Some(true) {
        let card_path = output_dir.join(format!("{}-outro-card.mp4", slug));
        build_cta_card_direct(&source_path, &edl["branding"], 4.0, &card_path, &cfg.aspect_ratio, &resolve_crop_position(&cfg.crop_position, segments.len())).await?;
        seg_files.push(card_path);
        total_est += 4.0;
    }
    if seg_files.is_empty() {
        bail!("Direct render produced no segments");
    }

    // final assembly: normalize each segment with per-segment progress
    // (85-95 band), then concat-copy (identical params => no re-encode).
    let assembled = output_dir.join(format!("{}-assembled.mp4", slug));
    let seg_total = seg_files.len().max(1);
    let mut norm_files: Vec<PathBuf> = Vec::new();
    for (i, s) in seg_files.iter().enumerate() {
        if check_cancelled(db, task_id_str).await { return Ok(()); }
        let pct = 85 + ((i * 10 / seg_total) as i32).min(9);
        emit_progress(db, task_id_str, pct, &format!("Assembling final video… segment {} of {}", i + 1, seg_total), "processing").await;
        let norm = output_dir.join(format!("{}-norm{:02}.mp4", slug, i + 1));
        // Reset audio timestamps and pad/trim audio to the segment's probed
        // duration so concat-copy joins segments sample-accurately (audio
        // must never be shorter than its video at a boundary).
        let seg_dur = get_video_duration(s).await.unwrap_or(0.0);
        let norm_af = if seg_dur > 0.0 {
            format!("asetpts=PTS-STARTPTS,apad,atrim=end={seg_dur:.3}")
        } else {
            "asetpts=PTS-STARTPTS".to_string()
        };
        run_ffmpeg(&[
            "-y".into(), "-i".into(), s.to_str().context("bad path")?.to_string(),
            "-vf".into(), format!("scale={out_w}:{out_h}:force_original_aspect_ratio=decrease,pad={out_w}:{out_h}:(ow-iw)/2:(oh-ih)/2,setsar=1,fps=30"),
            "-af".into(), norm_af,
            "-c:v".into(), "libx264".into(), "-preset".into(), "fast".into(), "-crf".into(), "18".into(),
            "-pix_fmt".into(), "yuv420p".into(), "-c:a".into(), "aac".into(), "-b:a".into(), "192k".into(), "-ar".into(), "44100".into(),
            norm.to_str().context("bad path")?.to_string(),
        ]).await?;
        norm_files.push(norm);
    }
    emit_progress(db, task_id_str, 95, "Assembling final video… joining segments", "processing").await;
    {
        let list_path = output_dir.join(format!("{}-asm-list.txt", slug));
        let mut list = String::new();
        for f in &norm_files { list.push_str(&format!("file '{}'\n", f.to_str().unwrap_or_default().replace('\'', "'\\''"))); }
        tokio::fs::write(&list_path, list).await?;
        let res = run_ffmpeg(&[
            "-y".into(), "-f".into(), "concat".into(), "-safe".into(), "0".into(),
            "-i".into(), list_path.to_str().context("bad path")?.to_string(),
            "-c".into(), "copy".into(), assembled.to_str().context("bad path")?.to_string(),
        ]).await;
        let _ = tokio::fs::remove_file(&list_path).await;
        res?;
    }
    for f in &seg_files { let _ = tokio::fs::remove_file(f).await; }
    for f in &norm_files { let _ = tokio::fs::remove_file(f).await; }

    // merged captions: single burn on the assembled final file
    let mut style = get_caption_style(&cfg.caption_template, &cfg.font_family, cfg.font_size, &cfg.font_color);
    {
        let h = cfg.highlight_color.trim_start_matches('#');
        if h.len() == 6 {
            style.highlight_color = format!("&H00{}{}{}&", &h[4..6], &h[2..4], &h[0..2]);
        }
    }
    style.word_pop = cfg.caption_animation == "word_pop";
    if cfg.caption_pos_y >= 0.0 {
        style.position_y_frac = cfg.caption_pos_y;
    }
    style.position_x_frac = cfg.caption_pos_x.clamp(0.05, 0.95);

    let final_path = if cfg.add_subtitles {
        // Rebuild the merged caption track from the CURRENT EDL ranges +
        // stored word lists, so user range edits in review are reflected
        // (previously captions were frozen at plan time). Falls back to
        // the EDL's stored caption_words if stored lists are unavailable.
        let parse_words = |s: &Option<String>| -> Option<Vec<DeepgramWord>> {
            s.as_deref().and_then(|t| serde_json::from_str::<Vec<DeepgramWord>>(t).ok())
        };
        let mut words_owned: Vec<DeepgramWord> = Vec::new();
        if let (Some(src_words), Some(vo_words)) = (parse_words(&row.source_words_json), parse_words(&row.vo_words_json)) {
            let vo_sents: Vec<SourceSentence> = row.vo_sentences_json.as_deref()
                .and_then(|t| serde_json::from_str(t).ok()).unwrap_or_default();
            let aligned: Vec<String> = row.aligned_texts_json.as_deref()
                .and_then(|t| serde_json::from_str(t).ok()).unwrap_or_default();
            for seg in &segments {
                let fs = seg["final_start"].as_f64().unwrap_or(0.0);
                match seg["type"].as_str().unwrap_or("") {
                    "narration" => {
                        let vs = seg["vo_start"].as_f64().unwrap_or(0.0);
                        let ve = seg["vo_end"].as_f64().unwrap_or(vs);
                        words_owned.extend(narration_caption_words(&vo_words, &vo_sents, &aligned, vs, ve, fs));
                    }
                    "evidence" => {
                        let st = seg["source_start"].as_f64().unwrap_or(0.0);
                        let en = seg["source_end"].as_f64().unwrap_or(st);
                        words_owned.extend(shift_words(&src_words, st, en, fs));
                    }
                    _ => {}
                }
            }
            words_owned.sort_by(|a, b| a.start.partial_cmp(&b.start).unwrap_or(std::cmp::Ordering::Equal));
        }
        if words_owned.is_empty() {
            words_owned = edl["caption_words"].as_array().cloned().unwrap_or_default().iter()
                .filter_map(|w| Some(DeepgramWord {
                    word: w["word"].as_str()?.to_string(),
                    start: w["start"].as_f64()?,
                    end: w["end"].as_f64()?,
                    confidence: w["confidence"].as_f64().unwrap_or(1.0),
                    punctuated_word: w["punctuated_word"].as_str().map(|s| s.to_string()),
                    speaker: None,
                }))
                .collect();
        }
        if words_owned.is_empty() {
            assembled.clone()
        } else {
            let refs: Vec<&DeepgramWord> = words_owned.iter().collect();
            match burn_captions(&assembled, output_dir, &refs, 0.0, &style, None, total_est, out_w, out_h, &slug).await {
                Ok(p) => {
                    let _ = tokio::fs::remove_file(&assembled).await;
                    p
                }
                Err(e) => {
                    warn!("merged caption burn failed: {}", e);
                    assembled.clone()
                }
            }
        }
    } else {
        let named = output_dir.join(format!("{}-narrated-direct.mp4", slug));
        let _ = tokio::fs::rename(&assembled, &named).await;
        named
    };

    let filename = final_path.file_name().unwrap_or_default().to_string_lossy().to_string();
    let transcript_text = segments.iter()
        .filter(|s| s["type"] == "evidence")
        .filter_map(|s| s["matched_text"].as_str())
        .collect::<Vec<_>>()
        .join(" ");
    sqlx::query(
        "INSERT INTO generated_clips (id, task_id, clip_order, filename, file_path, start_time, end_time, duration, transcript_text, relevance_score, virality_score, hook_score, engagement_score, value_score, shareability_score, hook_type, hook_title, reasoning) VALUES (?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?)",
    )
    .bind(uuid::Uuid::new_v4().to_string())
    .bind(task_id_str)
    .bind(0)
    .bind(&filename)
    .bind(final_path.to_str().unwrap_or_default())
    .bind("00:00")
    .bind(fmt_mmss(total_est))
    .bind(total_est)
    .bind(&transcript_text)
    .bind(0.0).bind(0).bind(0).bind(0).bind(0).bind(0)
    .bind("compilation")
    .bind("Narrated Direct compilation")
    .bind("Assembled by Narrate Direct (clip clip clip)")
    .execute(db)
    .await?;

    sqlx::query(
        "UPDATE narrate_direct_plans SET status='completed', updated_at=datetime('now') WHERE task_id=?",
    ).bind(task_id_str).execute(db).await?;
    sqlx::query(
        "UPDATE tasks SET status='completed', progress=100, progress_message='Narrated Direct video ready!', completed_at=datetime('now'), updated_at=datetime('now') WHERE id=? AND cancel_requested=0",
    ).bind(task_id_str).execute(db).await?;
    info!("narrate-direct render {} completed: {:.1}s -> {}", task_id_str, total_est, final_path.display());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn w(word: &str, start: f64, end: f64) -> DeepgramWord {
        DeepgramWord {
            word: word.to_string(),
            start,
            end,
            confidence: 1.0,
            punctuated_word: None,
            speaker: None,
        }
    }

    fn sent(index: usize, text: &str) -> SourceSentence {
        SourceSentence { index, start: (index * 10) as f64, end: (index * 10 + 5) as f64, text: text.to_string(), word_start_idx: 0, word_end_idx: 0, segmentation: "punct".to_string() }
    }

    #[test]
    fn salvage_truncated_call_b_recovers_fields() {
        // Live case: reply cut off inside a giant verbatim matched_text
        let raw = "{\"found\": true, \"start_sentence\": 79, \"end_sentence\": 80, \"confidence\": 1, \"matched_text\": \"I had a plan. I said, okay. Why don't I use money, borrow money instead of paying house rent? So that was what came to my";
        let v = salvage_truncated_call_b(raw).expect("salvaged");
        assert_eq!(v["found"], json!(true));
        assert_eq!(v["start_sentence"], json!(79));
        assert_eq!(v["end_sentence"], json!(80));
        assert_eq!(v["confidence"], json!(1.0));
        assert!(v["matched_text"].as_str().unwrap().contains("I had a plan"));
        assert!(salvage_truncated_call_b("{\"complete\": true}").is_none());
    }

    #[test]
    fn fuzzy_match_tolerates_stt_name_mishearing() {
        // Live case: instruction said "GR Academy", Deepgram wrote "grown academy"
        let sents = vec![
            sent(0, "Some intro words here."),
            sent(1, "The truth of the matter is joining grown academy is not enough to prove you will become rich."),
        ];
        assert!(valid_matched_text(&sents, 1, 1, "The truth of the matter is joining GR Academy is not enough"));
        assert!(!valid_matched_text(&sents, 1, 1, "completely unrelated phrase about cooking pasta"));
        assert!(matched_is_exact(&sents, 1, 1, "joining grown academy is not enough"));
    }

    #[test]
    fn quoted_correction_rewrites_caption_words_only() {
        let mut words = vec![w("joining", 0.0, 0.5), w("grown", 0.5, 0.9), w("academy", 0.9, 1.4)];
        words[1].punctuated_word = Some("grown".to_string());
        apply_quoted_correction(&mut words, "transcript wrote \"grown academy\" but speaker said \"GR Academy\"");
        // last quoted span (the correction) aligned 1:1 -> GR Academy, timestamps untouched
        assert_eq!(words[0].word, "joining");
        assert_eq!(words[1].word, "GR");
        assert_eq!(words[2].word, "Academy");
        assert!((words[0].start - 0.0).abs() < 1e-9 && (words[1].end - 0.9).abs() < 1e-9);
    }

    #[test]
    fn marker_triple_spaced_detected() {
        let words = vec![
            w("hello", 0.0, 0.4),
            w("clip", 1.0, 1.3), w("clip", 1.6, 1.9), w("clip", 2.2, 2.5),
            w("show", 3.0, 3.4),
        ];
        let hits = detect_markers(&words);
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].word_start_idx, 1);
        assert!((hits[0].start - 1.0).abs() < 1e-9);
    }

    #[test]
    fn double_clip_is_not_marker() {
        let words = vec![w("clip", 0.0, 0.3), w("clip", 0.5, 0.8), w("art", 1.0, 1.3)];
        assert!(detect_markers(&words).is_empty());
        let defects = marker_pair_defects(&words, &[]);
        assert_eq!(defects[0].code, "MARKER_NOT_FOUND");
    }

    #[test]
    fn odd_markers_unclosed() {
        let words = vec![w("clip", 0.0, 0.3), w("clip", 0.5, 0.8), w("clip", 1.0, 1.3)];
        let hits = detect_markers(&words);
        let defects = marker_pair_defects(&words, &hits);
        assert_eq!(defects.len(), 1);
        assert_eq!(defects[0].code, "UNCLOSED_INTERVAL");
        assert_eq!(defects[0].after_word_idx, Some(2));
    }

    #[test]
    fn sentence_index_gap_split() {
        let words = vec![
            w("hello", 0.0, 0.4), w("world.", 0.5, 0.9),
            w("again", 2.0, 2.4), w("now", 2.5, 2.8),
        ];
        let s = build_sentence_index(&words, &[]);
        assert_eq!(s.len(), 2);
        assert_eq!(s[0].word_end_idx, 1);
        assert_eq!(s[1].word_start_idx, 2);
    }

    #[test]
    fn slices_partition_and_rotate() {
        let slices = plan_narration_slices(2423.0, 27.0, &[]);
        let total: f64 = slices.iter().map(|s| s.source_end - s.source_start).sum();
        assert!((total - 27.0).abs() < 0.01, "total={total}");
        // rotation Beg, End, Mid
        assert_eq!(slices[0].zone, "beg");
        assert_eq!(slices[1].zone, "end");
        assert_eq!(slices[2].zone, "mid");
        assert!(slices[0].source_start >= 120.0 - 1e-9);
        // end slice taken from the tail backwards
        assert!(slices[1].source_end <= 2423.0 - 120.0 + 1e-9);
    }

    #[test]
    fn slices_avoid_evidence() {
        let ev = vec![(120.0, 200.0)];
        let slices = plan_narration_slices(2423.0, 12.0, &ev);
        for s in &slices {
            assert!(!overlaps((s.source_start, s.source_end), ev[0]), "slice {:?} hits evidence", s);
        }
        let total: f64 = slices.iter().map(|s| s.source_end - s.source_start).sum();
        assert!((total - 12.0).abs() < 0.01, "total={total}");
    }

    #[test]
    fn slices_wrap_and_reuse_after_full_sweep() {
        // usable range ≈ 2183s < 3000s narration -> zones must wrap (sweep 1)
        let slices = plan_narration_slices(2423.0, 3000.0, &[]);
        let total: f64 = slices.iter().map(|s| s.source_end - s.source_start).sum();
        assert!((total - 3000.0).abs() < 0.01, "total={total}");
        assert!(slices.iter().any(|s| s.sweep == 1), "expected a wrapped sweep");
    }

    #[test]
    fn distribute_slices_splits_across_segments() {
        let all = plan_narration_slices(2423.0, 10.0, &[]);
        let parts = distribute_slices(&all, &[4.0, 6.0]);
        assert_eq!(parts.len(), 2);
        let t0: f64 = parts[0].iter().map(|s| s.source_end - s.source_start).sum();
        let t1: f64 = parts[1].iter().map(|s| s.source_end - s.source_start).sum();
        assert!((t0 - 4.0).abs() < 0.01, "t0={t0}");
        assert!((t1 - 6.0).abs() < 0.01, "t1={t1}");
        // continuity: second segment starts where the first stream left off
        let first_end = parts[0].last().unwrap().source_end;
        let second_start = parts[1].first().unwrap().source_start;
        assert!((first_end - second_start).abs() < 1e-9);
    }

    #[test]
    fn hard_cut_at_word_boundary() {
        // one sentence of 10 words lasting 25s
        let words: Vec<DeepgramWord> = (0..10).map(|i| w("x", i as f64 * 2.5, i as f64 * 2.5 + 2.0)).collect();
        let sents = vec![SourceSentence {
            index: 0, start: 0.0, end: 24.5, text: "x".repeat(10),
            word_start_idx: 0, word_end_idx: 9, segmentation: "forced".into(),
        }];
        let (start, end, hard) = resolve_boundaries(&words, &sents, 0, 0);
        assert!(hard);
        assert!(end - start <= 20.0 + 1e-9);
        // cut lands exactly on a word end
        assert!(words.iter().any(|wd| (wd.end - end).abs() < 1e-9), "end={end}");
    }

    #[test]
    fn shift_words_offsets() {
        let words = vec![w("a", 10.0, 10.4), w("b", 10.5, 10.9), w("c", 30.0, 30.4)];
        let out = shift_words(&words, 10.0, 11.0, 100.0);
        assert_eq!(out.len(), 2);
        assert!((out[0].start - 100.0).abs() < 1e-9);
        assert!((out[1].end - 100.9).abs() < 1e-9);
    }

    #[test]
    fn script_marker_count_handles_commas_and_ellipses() {
        // Job 7ac3196d: pasted script used "clip,clip,clip" — must count.
        assert_eq!(count_script_markers("clip,clip,clip\nhello\nclip,clip,clip"), 2);
        assert_eq!(count_script_markers("clip... clip... clip..."), 1);
        assert_eq!(count_script_markers("clip clip clip and clip clip clip"), 2);
        assert_eq!(count_script_markers("no markers here"), 0);
    }

    #[test]
    fn waivers_demote_only_listed_codes() {
        let mut defects = vec![
            Defect { code: "SCRIPT_AUDIO_MARKER_MISMATCH".into(), blocking: true, instruction_index: None, after_word_idx: None, message: "m".into(), say_exactly: None },
            Defect { code: "UNCLOSED_INTERVAL".into(), blocking: true, instruction_index: None, after_word_idx: None, message: "m".into(), say_exactly: None },
            Defect { code: "MATCH_NOT_FOUND".into(), blocking: true, instruction_index: Some(0), after_word_idx: None, message: "m".into(), say_exactly: None },
        ];
        apply_waivers(&mut defects, &[
            ("SCRIPT_AUDIO_MARKER_MISMATCH".into(), "waive".into()),
            ("UNCLOSED_INTERVAL".into(), "close_at_eof".into()),
        ]);
        assert!(!defects[0].blocking);
        assert!(!defects[1].blocking);
        assert!(defects[2].blocking, "unwaived defects stay blocking");
        // waived_modes parses the stored JSON shape
        let raw = Some(r#"{"waived":{"UNCLOSED_INTERVAL":"drop_unclosed_tail"}}"#.to_string());
        assert_eq!(waived_modes(&raw), vec![("UNCLOSED_INTERVAL".to_string(), "drop_unclosed_tail".to_string())]);
        assert!(waived_modes(&None).is_empty());
    }

    #[test]
    fn timeline_opens_with_evidence_when_recording_starts_with_marker() {
        // "clip clip clip" at t=0: no leading narration range. Evidence 0 must
        // be the FIRST segment (regression: index-pairing put narration first,
        // shifted every evidence clip late, and dropped the last interval).
        let ranges = vec![(30.0, 45.0), (70.0, 90.0)]; // between I0-I1, trailing after I1
        let opens = vec![0.0, 55.0];
        assert_eq!(
            timeline_events(&ranges, &opens),
            vec![
                TimelineEvent::Evidence(0),
                TimelineEvent::Narration(0),
                TimelineEvent::Evidence(1),
                TimelineEvent::Narration(1),
            ]
        );
    }

    #[test]
    fn timeline_normal_and_trailing_cases() {
        // Starts and ends with narration.
        let ranges = vec![(0.0, 10.0), (30.0, 45.0), (70.0, 90.0)];
        assert_eq!(
            timeline_events(&ranges, &[12.0, 55.0]),
            vec![
                TimelineEvent::Narration(0), TimelineEvent::Evidence(0),
                TimelineEvent::Narration(1), TimelineEvent::Evidence(1),
                TimelineEvent::Narration(2),
            ]
        );
        // Ends with a closing marker: no trailing narration range.
        let ranges = vec![(0.0, 10.0), (30.0, 45.0)];
        assert_eq!(
            timeline_events(&ranges, &[12.0, 55.0]),
            vec![
                TimelineEvent::Narration(0), TimelineEvent::Evidence(0),
                TimelineEvent::Narration(1), TimelineEvent::Evidence(1),
            ]
        );
        // Start marker AND end marker, single interval.
        assert_eq!(
            timeline_events(&[], &[0.0]),
            vec![TimelineEvent::Evidence(0)]
        );
    }
}
