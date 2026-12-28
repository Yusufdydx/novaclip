# NovaClip Diet — Manual "Custom" Crop (drag-the-frame, keyframed) Plan

**Status: PLAN ONLY — nothing implemented yet. Replaces the scrapped
Google Video Intelligence cloud-tracking idea** (skipped 2026-12-28:
GCP requires a billing card; the user's Verve card is not accepted.
No Google anything in this plan.)

Decisions locked 2026-12-28 (user answers):
- **Multiple screenshots per segment (start / mid / end), each with its
  own drag position — keyframed.** As playback reaches a saved frame's
  moment, the crop moves to that position (interpolated between frames).
- **Clipper first, then Narrate Direct** (separate phases, separate gates).
- **Save re-renders that clip immediately** (Clipper recrop behaviour;
  Direct rows save into the EDL for the Render button).
- **Existing-mode Narrate: skipped** (its visuals are finished clips;
  revisit only if asked).

## Goal (user's words, distilled)

After a job renders, on the page where clips/segments are listed with
**L | C | R** buttons, add a **Custom** button per clip/segment. Clicking
Custom shows **screenshots taken from the exact source video** at moments
within that segment (start/mid/end), inside a popup drag UI. For each
screenshot the user drags a **vertical 9:16 rectangle overlay** (the
"mobile view" shape) until it frames the person, then moves to the next
screenshot moment and places again. The saved per-moment positions become
**keyframes**: during export the crop sits at each keyframe's position
when playback reaches it, moving smoothly between them.

## Why this shape

- No ML, no face detection, no billing, no new dependencies — FFmpeg
  frame-grabs + a drag overlay reusing the existing
  `CaptionPositionDrag` fullscreen pattern
  (`frontend/src/components/CaptionPositionDrag.tsx`), plus the
  chunked-segment rendering pattern `narrate_direct.rs` already uses.
- The user *is* the subject tracker — accurate whether the speaker sits
  still, moves, or the camera cuts within the segment.
- Positions are **fractions** (`x_frac` 0–1 across the draggable range),
  so they reproduce at any resolution; keyframe times are segment-relative
  seconds, so they survive re-renders.

## Design

### 1. Screenshots (the critical correctness rule)

- Every frame MUST come from the **retained original source video** for
  that job — the same file `edit::recrop` already resolves
  (`backend/crates/worker/src/pipeline/edit.rs:178-203`: uploaded file or
  downloaded `<video_id>.mp4` in temp). **Never** from `clip.file_path`
  (the rendered cut — that would lock in the old crop).
- Moments per segment (v1 defaults, locked decision): **start, midpoint,
  end** of the segment (start/end inset slightly, e.g. +0.25s / −0.25s,
  to avoid black edge frames). The user steps between them in the popup
  (tabs or ‹ ›); each moment has its own overlay position.
- Generation: ffmpeg `-ss <t> -i <source> -frames:v 1` → JPEG
  (UI-width ~960px). On-demand, cached per job/segment/moment in the job
  output dir; deleted with the task like other outputs.
- Endpoints:
  - Clipper: `GET /tasks/{id}/clips/{clipId}/source-frame?t=<0..1>`
    (`t` = fraction through the segment, validated 0–1) → `image/jpeg`.
  - Narrate Direct (Phase 2): `GET /narrate-direct/jobs/{id}/frame?seg=<instruction_index>&t=<0..1>`
    using the plan row's stored `source_path` + evidence range.
- Source missing/deleted → clear error JSON *"Source video no longer on
  server — Custom placement unavailable; L/C/R still work"* — never a
  wrong frame. Paths resolved server-side only; no user-supplied paths.

### 2. Drag UI (keyframed)

- **Custom** button next to L/C/R (Clipper Task clip cards; Direct
  evidence rows in Phase 2). Click → **loading spinner** in a fullscreen
  modal while the first screenshot fetches; error state with the
  endpoint's message + Close if the source is gone.
- Stage: the **source screenshot** as background. Overlay: vertical
  rectangle at the **selected output aspect** (9:16 default; the user's
  "1080 ratio" = the 9:16 shape, not quality), full stage height,
  draggable **horizontally only**, clamped inside the image; outside the
  box dimmed/live-preview so the user sees exactly what the export contains.
- **Moment stepper** (Start ‹ 1/3 › Mid ‹ 2/3 › End): switching moments
  loads that screenshot, keeping each moment's own box position.
  Initial positions: all moments start at the clip's current crop
  (L/C/R/auto-resolved x) so untouched moments stay put.
- **Save** stores keyframes
  `[{t: <seconds from segment start>, x_frac: <0..1>}, …]` (x_frac =
  `overlay_left / (image_width − overlay_width)`) and re-renders the
  clip immediately (Clipper) / writes into the EDL row (Direct).
  **✕ Cancel discards everything** (existing caption-drag contract).
  Pointer drag; arrow-key nudge optional.

### 3. Rendering with keyframes

- Storage:
  - Clipper: migration `019_clip_crop_keyframes.sql` —
    `generated_clips.crop_keyframes_json TEXT` (nullable JSON array;
    NULL = today's L/C/R/auto behaviour, untouched).
  - Direct: EDL evidence segment gains optional
    `"crop_keyframes": [{"t":…, "x_frac":…}, …]` alongside `"crop"`
    (absent = ignored, fully backward compatible).
- Filter: generalize `crop_x` (`clip.rs:33-39`) with a custom variant
  computing `x = (iw − crop_w) × clamp(x_at(t), 0, 1)` for the existing
  scale-then-crop geometry per aspect. Time-varying x is rendered by
  **chunking**: split the segment into ~0.5s chunks, each chunk cropped
  statically at the interpolated x for its midpoint (linear interpolation
  between surrounding keyframes; clamped to first/last outside their
  range), then concat — reusing the segment-concat pattern already in
  `narrate_direct.rs` rendering. Chunk count is bounded (segment ≤ ~60s
  → ≤120 chunks, small files, deleted after concat like other segments).
- Editing semantics: any L/C/R or Auto-rotate recrop **clears**
  `crop_keyframes_json` (back to static); Custom save overwrites it.
  Initial job render unchanged (Custom is a post-render adjustment,
  exactly like recrop today). Direct narration slices keep job-level
  crop in v1.

### 4. Out of scope (explicitly)

Any automatic detection (face/YOLO/MediaPipe/cloud — scrapped);
existing-mode Narrate visuals (locked decision); vertical (y) placement;
per-frame tracking beyond the 3 keyframe moments in v1 (more moments =
Phase 3 only if asked); changing job-level defaults or initial render.

## Phases & acceptance metrics

**Phase 1 — Clipper Custom keyframes (Task page).**
Tasks: source-frame endpoint + cache; migration 019; generalized crop
filter + chunked keyframe renderer in `edit::recrop` path (accept
`{position:"custom", keyframes:[{t,x_frac}]}` — one request shape);
Task page Custom button + drag modal (spinner/error/stepper/cancel/save).
Metrics: each screenshot's timestamp = requested moment of the *source*
(frame content matches source at that moment, not the rendered clip);
saved keyframes reproduce — output frames at each keyframe time show the
subject inside the dragged box (±2% x), and a frame *between* keyframes
shows the interpolated position; Cancel leaves clip bytes unchanged
(checksum); deleted-source job shows the clear error state and L/C/R
still works; L/C/R/Auto clips byte-identical to before (regression job).

**Phase 2 — Narrate Direct evidence Custom keyframes.**
Tasks: frame endpoint from plan `source_path`; per-row Custom button +
same modal; EDL `crop_keyframes` + chunked evidence rendering in
`render_direct`; `saveDirectEdl` persistence.
Metrics: evidence renders keyframed (frame-grabs at keyframe times match
dragged boxes; between-keyframe frame interpolated); saved keyframes
survive reload via `?job=` reopen; narration slices/other rows unchanged
(EDL diff); audio unchanged (loudness/null-check vs static render).

**Phase 3 (only if asked)** — existing-mode Narrate visuals; arbitrary
extra keyframe moments beyond start/mid/end.

**Quality gates (existing rules):** pre-push greps + diff review locally;
Rust compile + frontend build only via GitHub Actions (never on the
2 GB VPS); deploy via `docker compose pull`; **one** bounded verification
job per phase, fail-stop.

## Risks / notes

- Retained-source dependency is the main failure mode (already true for
  recrop today) — handled as a clear error state, never a wrong frame.
- Chunked rendering multiplies encodes per custom clip (still one job at
  a time, MAX_CONCURRENT_JOBS=1; chunks are short and encodes run
  sequentially — expect custom recrops to take longer than L/C/R).
- Stepper screenshots at segment edges: inset avoids black first/last
  frames; if a moment's frame fails to grab, that moment errors
  individually without blocking the others.
- Wide sources on narrow screens: the 9:16 box is height-bound; desktop
  fullscreen modal is the primary target (existing drag-UI precedent).
