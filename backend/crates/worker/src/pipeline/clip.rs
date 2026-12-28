use anyhow::Result;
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
