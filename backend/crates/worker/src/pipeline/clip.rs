use anyhow::{bail, Context, Result};
use std::path::{Path, PathBuf};
use tracing::info;
use crate::pipeline::dedup::timestamp_to_seconds;

/// Filesystem-safe slug from a video title (lowercase, ASCII, max 60 chars).
pub fn slugify_title(title: &str) -> String {
    // Strip a trailing media extension so upload filenames don't leak ".mp4" into slugs.
    let lower = title.to_ascii_lowercase();
    let title = ["mp4", "mov", "mkv", "webm", "avi", "m4v"]
        .iter()
        .find_map(|ext| lower.strip_suffix(&format!(".{}", ext)))
        .unwrap_or(title);
    let mut slug = String::new();
    let mut last_dash = false;
    for ch in title.chars() {
        if ch.is_ascii_alphanumeric() {
            slug.push(ch.to_ascii_lowercase());
            last_dash = false;
        } else if !last_dash && !slug.is_empty() {
            slug.push('-');
            last_dash = true;
        }
        if slug.len() >= 60 {
            break;
        }
    }
    let slug = slug.trim_matches('-').to_string();
    if slug.len() < 2 { "video".to_string() } else { slug }
}

/// Slug with the source video ID appended (e.g. `me-at-the-zoo-jNQXAC9IVRw`):
/// two different videos can share a title slug, and the same video rendered
/// twice should land on the same recognizable name. Total slug stays ≤60
/// chars (base truncated), mirroring `slugify_title`'s cap. Invalid IDs
/// (anything but `[A-Za-z0-9_-]`) and an ID already present are ignored.
pub fn slugify_title_with_id(title: &str, video_id: Option<&str>) -> String {
    let base = slugify_title(title);
    let Some(vid) = video_id.filter(|v| {
        !v.is_empty() && v.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
    }) else {
        return base;
    };
    if base.ends_with(&format!("-{}", vid.to_ascii_lowercase())) {
        return base;
    }
    let keep = 60usize.saturating_sub(vid.len() + 1).max(2);
    let base = base[..keep.min(base.len())].trim_end_matches('-');
    format!("{}-{}", base, vid)
}

/// Horizontal crop offset expression for a crop width against input width `iw`.
fn crop_x(position: &str, crop_w: u32) -> String {
    match position {
        "left" => "0".to_string(),
        "right" => format!("(iw-{})", crop_w),
        _ => format!("(iw-{})/2", crop_w),
    }
}

/// Resolve a crop setting for segment `idx`. "auto" rotates L/C/R per segment
/// (no ML/face-detection): segment 0=left, 1=center, 2=right, repeating.
/// Any other value passes through (left/right/default center).
pub fn resolve_crop_position(position: &str, idx: usize) -> String {
    match position {
        "auto" => ["left", "center", "right"][idx % 3].to_string(),
        "left" => "left".to_string(),
        "right" => "right".to_string(),
        // "ai": placement comes from AI keyframes (ai_crop); static fallback center.
        "ai" => "center".to_string(),
        // "colab": placement comes from imported tracking JSON (P10) or the
        // awaiting-tracking pause; static fallback center.
        "colab" => "center".to_string(),
        _ => "center".to_string(),
    }
}

/// Build FFmpeg crop/scale filter string for a given aspect ratio + crop position.
pub fn build_crop_filter(aspect_ratio: &str, position: &str) -> String {
    match aspect_ratio {
        "9:16" => {
            format!("scale=-1:1920:flags=lanczos,crop=1080:1920:{}:0,setsar=1", crop_x(position, 1080))
        }
        "1:1" => {
            format!("scale=-1:1080:flags=lanczos,crop=1080:1080:{}:0,setsar=1", crop_x(position, 1080))
        }
        "16:9" => {
            "scale=1920:-1:flags=lanczos,pad=1920:1080:(ow-iw)/2:(oh-ih)/2,setsar=1".to_string()
        }
        "4:3" => {
            format!("scale=-1:1080:flags=lanczos,crop=1440:1080:{}:0,setsar=1", crop_x(position, 1440))
        }
        _ => "".to_string(), // original — no filter
    }
}

/// Crop filter with an explicit horizontal fraction (0=leftmost … 1=rightmost
/// travel). Same scale-then-crop geometry as build_crop_filter.
pub fn build_crop_filter_frac(aspect_ratio: &str, x_frac: f64) -> String {
    let f = x_frac.clamp(0.0, 1.0);
    let fx = |w: u32| format!("(iw-{w})*{f:.4}");
    match aspect_ratio {
        "9:16" => format!("scale=-1:1920:flags=lanczos,crop=1080:1920:{}:0,setsar=1", fx(1080)),
        "1:1" => format!("scale=-1:1080:flags=lanczos,crop=1080:1080:{}:0,setsar=1", fx(1080)),
        "4:3" => format!("scale=-1:1080:flags=lanczos,crop=1440:1080:{}:0,setsar=1", fx(1440)),
        "16:9" => "scale=1920:-1:flags=lanczos,pad=1920:1080:(ow-iw)/2:(oh-ih)/2,setsar=1".to_string(),
        _ => "".to_string(),
    }
}

/// Interpolated x fraction at segment-relative time `t` for sorted
/// (t, x_frac) keyframes. Clamped to first/last outside their range.
pub fn x_frac_at(keyframes: &[(f64, f64)], t: f64) -> f64 {
    if keyframes.is_empty() { return 0.5; }
    if t <= keyframes[0].0 { return keyframes[0].1.clamp(0.0, 1.0); }
    let last = keyframes[keyframes.len() - 1];
    if t >= last.0 { return last.1.clamp(0.0, 1.0); }
    for w in keyframes.windows(2) {
        let (t0, x0) = w[0];
        let (t1, x1) = w[1];
        if t >= t0 && t <= t1 {
            if (t1 - t0).abs() < 1e-9 { return x1.clamp(0.0, 1.0); }
            return (x0 + (x1 - x0) * ((t - t0) / (t1 - t0))).clamp(0.0, 1.0);
        }
    }
    0.5
}

/// Render [start_secs, end_secs] of `source` as a silent video whose crop
/// x follows the keyframes (0.5s chunks at the interpolated position,
/// concatenated). Caller muxes audio. Returns the joined silent file.
pub async fn render_keyframed_video(
    source: &Path,
    output_dir: &Path,
    prefix: &str,
    start_secs: f64,
    end_secs: f64,
    aspect_ratio: &str,
    keyframes: &[(f64, f64)],
) -> Result<PathBuf> {
    tokio::fs::create_dir_all(output_dir).await?;
    let dur = (end_secs - start_secs).max(0.1);
    let mut kf: Vec<(f64, f64)> = keyframes.to_vec();
    kf.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal));
    let mut parts: Vec<PathBuf> = Vec::new();
    let mut t = 0.0f64;
    let mut idx = 0usize;
    while t < dur {
        let chunk = 0.5f64.min(dur - t);
        let xf = x_frac_at(&kf, t + chunk / 2.0);
        let mut vf = build_crop_filter_frac(aspect_ratio, xf);
        if vf.is_empty() {
            vf = "scale=1080:1920:force_original_aspect_ratio=increase,crop=1080:1920,setsar=1".to_string();
        }
        let part = output_dir.join(format!("{}-kf{:03}.mp4", prefix, idx));
        let status = tokio::process::Command::new("ffmpeg")
            .args(["-y", "-ss", &format!("{:.3}", start_secs + t), "-i", source.to_str().context("bad source path")?,
                   "-t", &format!("{:.3}", chunk), "-vf", &vf, "-an",
                   "-c:v", "libx264", "-preset", "fast", "-crf", "18", "-pix_fmt", "yuv420p",
                   part.to_str().context("bad part path")?])
            .status().await?;
        if !status.success() { bail!("Keyframed chunk {} encode failed", idx); }
        parts.push(part);
        t += chunk;
        idx += 1;
    }
    let joined = output_dir.join(format!("{}-kfjoined.mp4", prefix));
    if parts.len() == 1 {
        tokio::fs::copy(&parts[0], &joined).await?;
    } else {
        let list_path = output_dir.join(format!("{}-kflist.txt", prefix));
        let mut list = String::new();
        for p in &parts { list.push_str(&format!("file '{}'\n", p.to_str().unwrap_or_default().replace('\'', "'\\''"))); }
        tokio::fs::write(&list_path, list).await?;
        let status = tokio::process::Command::new("ffmpeg")
            .args(["-y", "-f", "concat", "-safe", "0", "-i", list_path.to_str().context("bad list path")?,
                   "-c:v", "libx264", "-preset", "fast", "-crf", "18", "-pix_fmt", "yuv420p",
                   joined.to_str().context("bad joined path")?])
            .status().await?;
        let _ = tokio::fs::remove_file(&list_path).await;
        if !status.success() { bail!("Keyframed concat failed"); }
    }
    for p in &parts { let _ = tokio::fs::remove_file(p).await; }
    Ok(joined)
}

/// One imported tracking entry (P10/P11): t = seconds from segment start,
/// rects = normalized (x,y,w,h) crop rects in the SOURCE frame — 1 rect for
/// single layout, 2 for split. `stacked` distinguishes top/bottom panes
/// (split_tb) from side-by-side panes (split).
#[derive(Debug, Clone)]
pub struct TrackEntry {
    pub t: f64,
    pub rects: Vec<(f64, f64, f64, f64)>,
    pub stacked: bool,
}

/// Interpolated entry at time t. Componentwise linear when neighbors have
/// the same rect count/kind; otherwise the nearer entry wins (layout cuts).
pub fn entry_at(entries: &[TrackEntry], t: f64) -> (Vec<(f64, f64, f64, f64)>, bool) {
    if entries.is_empty() {
        return (vec![(0.25, 0.0, 0.5, 1.0)], false);
    }
    let first = &entries[0];
    if t <= first.t {
        return (first.rects.clone(), first.stacked);
    }
    let last = &entries[entries.len() - 1];
    if t >= last.t {
        return (last.rects.clone(), last.stacked);
    }
    for w in entries.windows(2) {
        let (a, b) = (&w[0], &w[1]);
        if t >= a.t && t <= b.t {
            if a.rects.len() != b.rects.len() || a.stacked != b.stacked || (b.t - a.t).abs() < 1e-9 {
                return if t - a.t <= b.t - t { (a.rects.clone(), a.stacked) } else { (b.rects.clone(), b.stacked) };
            }
            let f = (t - a.t) / (b.t - a.t);
            let rects = a.rects.iter().zip(b.rects.iter()).map(|(ra, rb)| {
                let lerp = |u: f64, v: f64| u + (v - u) * f;
                (lerp(ra.0, rb.0), lerp(ra.1, rb.1), lerp(ra.2, rb.2), lerp(ra.3, rb.3))
            }).collect();
            return (rects, a.stacked);
        }
    }
    (last.rects.clone(), last.stacked)
}

/// Parse tracking entries from a novaclip_tracking JSON `frames` array
/// (single rects and/or split/split_tb pane rects). Invalid entries skipped.
pub fn parse_track_entries(frames: &[serde_json::Value]) -> Vec<TrackEntry> {
    frames.iter().filter_map(|f| {
        let t = f["t"].as_f64()?;
        for (key, stacked) in [("split_tb", true), ("split", false)] {
            if let Some(arr) = f.get(key).and_then(|v| v.as_array()) {
                let rects: Vec<(f64, f64, f64, f64)> = arr.iter().filter_map(|r| {
                    let a = r.as_array()?;
                    if a.len() < 4 { return None; }
                    Some((a[0].as_f64()?.clamp(0.0, 1.0), a[1].as_f64()?.clamp(0.0, 1.0), a[2].as_f64()?.clamp(0.01, 1.0), a[3].as_f64()?.clamp(0.01, 1.0)))
                }).take(2).collect();
                if rects.len() == 2 {
                    return Some(TrackEntry { t, rects, stacked });
                }
            }
        }
        Some(TrackEntry {
            t,
            stacked: false,
            rects: vec![(
                f["x"].as_f64()?.clamp(0.0, 1.0),
                f["y"].as_f64()?.clamp(0.0, 1.0),
                f["w"].as_f64()?.clamp(0.01, 1.0),
                f["h"].as_f64()?.clamp(0.01, 1.0),
            )],
        })
    }).collect()
}

fn rect_px(r: (f64, f64, f64, f64), src_w: u32, src_h: u32) -> (i64, i64, i64, i64) {
    let cw = ((r.2 * src_w as f64).round() as i64).clamp(16, src_w as i64);
    let ch = ((r.3 * src_h as f64).round() as i64).clamp(16, src_h as i64);
    let cx = ((r.0 * src_w as f64).round() as i64).clamp(0, (src_w as i64 - cw).max(0));
    let cy = ((r.1 * src_h as f64).round() as i64).clamp(0, (src_h as i64 - ch).max(0));
    (cw, ch, cx, cy)
}

/// Render [start_secs, end_secs] of `source` as silent video following
/// imported tracking entries (P10/P11 Colab workflow): 0.5s chunks, single
/// crop or two-pane (side/stacked) composition, concatenated. Caller muxes
/// audio. Returns joined silent file.
pub async fn render_tracked_video(
    source: &Path,
    output_dir: &Path,
    prefix: &str,
    start_secs: f64,
    end_secs: f64,
    aspect_ratio: &str,
    entries: &[TrackEntry],
    src_w: u32,
    src_h: u32,
) -> Result<PathBuf> {
    tokio::fs::create_dir_all(output_dir).await?;
    let (out_w, out_h) = crate::pipeline::crop::output_dimensions(aspect_ratio);
    let dur = (end_secs - start_secs).max(0.1);
    let mut parts: Vec<PathBuf> = Vec::new();
    let mut t = 0.0f64;
    let mut idx = 0usize;
    while t < dur {
        let chunk = 0.5f64.min(dur - t);
        let (rects, stacked) = entry_at(entries, t + chunk / 2.0);
        let part = output_dir.join(format!("{}-tk{:03}.mp4", prefix, idx));
        let src_s = source.to_str().context("bad source path")?;
        let part_s = part.to_str().context("bad part path")?;
        let status = if rects.len() >= 2 {
            let (pw, ph) = if stacked { (out_w, out_h / 2) } else { (out_w / 2, out_h) };
            let (w1, h1, x1, y1) = rect_px(rects[0], src_w, src_h);
            let (w2, h2, x2, y2) = rect_px(rects[1], src_w, src_h);
            let stack = if stacked { "vstack" } else { "hstack" };
            let graph = format!(
                "[0:v]split=2[a][b];[a]crop={}:{}:{}:{},scale={}:{}:flags=lanczos[a2];[b]crop={}:{}:{}:{},scale={}:{}:flags=lanczos[b2];[a2][b2]{}=inputs=2,setsar=1[v]",
                w1, h1, x1, y1, pw, ph, w2, h2, x2, y2, pw, ph, stack
            );
            tokio::process::Command::new("ffmpeg")
                .args(["-y", "-ss", &format!("{:.3}", start_secs + t), "-i", src_s,
                       "-t", &format!("{:.3}", chunk), "-filter_complex", &graph, "-map", "[v]", "-an",
                       "-c:v", "libx264", "-preset", "fast", "-crf", "18", "-pix_fmt", "yuv420p", part_s])
                .status().await?
        } else {
            let (cw, ch, cx, cy) = rect_px(rects[0], src_w, src_h);
            let vf = format!("crop={}:{}:{}:{},scale={}:{}:flags=lanczos,setsar=1", cw, ch, cx, cy, out_w, out_h);
            tokio::process::Command::new("ffmpeg")
                .args(["-y", "-ss", &format!("{:.3}", start_secs + t), "-i", src_s,
                       "-t", &format!("{:.3}", chunk), "-vf", &vf, "-an",
                       "-c:v", "libx264", "-preset", "fast", "-crf", "18", "-pix_fmt", "yuv420p", part_s])
                .status().await?
        };
        if !status.success() { bail!("Tracked chunk {} encode failed", idx); }
        parts.push(part);
        t += chunk;
        idx += 1;
    }
    let joined = output_dir.join(format!("{}-tkjoined.mp4", prefix));
    if parts.len() == 1 {
        tokio::fs::copy(&parts[0], &joined).await?;
    } else {
        let list_path = output_dir.join(format!("{}-tklist.txt", prefix));
        let mut list = String::new();
        for p in &parts { list.push_str(&format!("file '{}'\n", p.to_str().unwrap_or_default().replace('\'', "'\\''"))); }
        tokio::fs::write(&list_path, list).await?;
        let status = tokio::process::Command::new("ffmpeg")
            .args(["-y", "-f", "concat", "-safe", "0", "-i", list_path.to_str().context("bad list path")?,
                   "-c:v", "libx264", "-preset", "fast", "-crf", "18", "-pix_fmt", "yuv420p",
                   joined.to_str().context("bad joined path")?])
            .status().await?;
        if !status.success() { bail!("Tracked concat failed"); }
    }
    for p in &parts { let _ = tokio::fs::remove_file(&p).await; }
    Ok(joined)
}

/// Extract a clip from the source video using FFmpeg
/// If `skip_crop` is true, extracts at original aspect ratio (no crop filter).
pub async fn extract_clip(
    source: &Path,
    output_dir: &Path,
    clip_index: i32,
    start_time: &str,
    end_time: &str,
    aspect_ratio: &str,
    task_id: &str,
    skip_crop: bool,
    title_slug: &str,
    crop_position: &str,
) -> Result<PathBuf> {
    tokio::fs::create_dir_all(output_dir).await?;

    let start_secs = timestamp_to_seconds(start_time);
    let end_secs = timestamp_to_seconds(end_time);
    let duration = end_secs - start_secs;

    if duration <= 0.0 {
        anyhow::bail!("Clip duration <= 0: {} - {}", start_time, end_time);
    }

    let slug = if title_slug.trim().is_empty() {
        format!("video-{}", &task_id[..8.min(task_id.len())])
    } else {
        title_slug.to_string()
    };
    let filename = format!("{}-clip{:02}.mp4", slug, clip_index + 1);
    let output_path = output_dir.join(&filename);

    info!("Extracting clip {} [{} - {}] ({:.1}s)", clip_index + 1, start_time, end_time, duration);

    let mut args: Vec<String> = vec![
        "-y".into(),
        "-ss".into(), start_secs.to_string(),
        "-i".into(), source.to_str().unwrap().to_string(),
        "-t".into(), duration.to_string(),
    ];

    if !skip_crop {
        let crop_filter = build_crop_filter(aspect_ratio, crop_position);
        if !crop_filter.is_empty() {
            args.extend(["-vf".into(), crop_filter]);
        }
    }

    args.extend([
        "-c:v".into(), "libx264".into(),
        "-preset".into(), "fast".into(),
        "-crf".into(), "18".into(),
        "-pix_fmt".into(), "yuv420p".into(),
        "-profile:v".into(), "high".into(),
        "-c:a".into(), "aac".into(),
        "-b:a".into(), "192k".into(),
        "-movflags".into(), "+faststart".into(),
        output_path.to_str().unwrap().to_string(),
    ]);

    let status = tokio::process::Command::new("ffmpeg")
        .args(&args)
        .status()
        .await?;

    if !status.success() {
        anyhow::bail!("FFmpeg clip extraction failed for clip {}", clip_index + 1);
    }

    info!("Clip {} extracted: {}", clip_index + 1, output_path.display());
    Ok(output_path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn x_frac_at_interpolates_between_keyframes() {
        let kf = vec![(0.0, 0.0), (10.0, 1.0)];
        assert!((x_frac_at(&kf, -5.0) - 0.0).abs() < 1e-9);
        assert!((x_frac_at(&kf, 5.0) - 0.5).abs() < 1e-9);
        assert!((x_frac_at(&kf, 99.0) - 1.0).abs() < 1e-9);
        assert!((x_frac_at(&[], 3.0) - 0.5).abs() < 1e-9);
        assert!(build_crop_filter_frac("9:16", 0.25).contains("crop=1080:1920:(iw-1080)*0.2500:0"));
    }

    #[test]
    fn slug_with_id_appends_and_caps() {
        assert_eq!(slugify_title_with_id("Me at the zoo", Some("jNQXAC9IVRw")), "me-at-the-zoo-jNQXAC9IVRw");
        assert_eq!(slugify_title_with_id("Me at the zoo", None), "me-at-the-zoo");
        assert_eq!(slugify_title_with_id("Me at the zoo", Some("bad id!")), "me-at-the-zoo");
        assert_eq!(slugify_title_with_id("me-at-the-zoo-jNQXAC9IVRw", Some("jNQXAC9IVRw")), "me-at-the-zoo-jnqxac9ivrw");
        let long = slugify_title_with_id("He went from selling SIM cards to Making Millions Monthly", Some("RuU6Y7SS3B0"));
        assert_eq!(long, "he-went-from-selling-sim-cards-to-making-million-RuU6Y7SS3B0");
        assert!(long.len() <= 60);
    }

    #[test]
    fn entry_at_interpolates_components() {
        let es = vec![
            TrackEntry { t: 0.0, rects: vec![(0.0, 0.1, 0.4, 0.8)], stacked: false },
            TrackEntry { t: 4.0, rects: vec![(0.5, 0.3, 0.2, 0.4)], stacked: false },
        ];
        assert_eq!(entry_at(&es, -1.0).0, vec![(0.0, 0.1, 0.4, 0.8)]);
        let mid = entry_at(&es, 2.0);
        assert!((mid.0[0].0 - 0.25).abs() < 1e-9 && (mid.0[0].1 - 0.2).abs() < 1e-9 && (mid.0[0].2 - 0.3).abs() < 1e-9 && (mid.0[0].3 - 0.6).abs() < 1e-9);
        assert_eq!(entry_at(&es, 99.0).0, vec![(0.5, 0.3, 0.2, 0.4)]);
        // layout-length change: nearer entry wins, no crossfade
        let mix = vec![
            TrackEntry { t: 0.0, rects: vec![(0.0, 0.0, 0.5, 1.0)], stacked: false },
            TrackEntry { t: 2.0, rects: vec![(0.0, 0.0, 0.5, 0.9), (0.5, 0.0, 0.5, 0.9)], stacked: true },
        ];
        assert_eq!(entry_at(&mix, 0.4).0.len(), 1);
        let near = entry_at(&mix, 1.8);
        assert_eq!(near.0.len(), 2);
        assert!(near.1);
    }
}
