# NovaClip Diet — Build Plan, Phases & Quality Gates

Status: **PLAN ONLY — nothing in this document is implemented yet.**
Site: https://456.licofy.com (Basic-Auth gated, diet images from GHCR, built off-box by GitHub Actions)

## 0. Environment constraints (apply to every phase)

| Constraint | Value / rule |
|---|---|
| VPS RAM | 2GB total, ~0.3–0.9GB available — **never compile Rust on the VPS** |
| VPS disk | 40GB, ~5GB free — abort any test that would leave <3GB free |
| Build path | Edit → commit → push `diet` branch → GitHub Actions builds → `docker compose pull` on VPS |
| Image budget | API image ≤1.0GB, frontend ≤130MB (current: 868MB / 105MB). **No torch / mediapipe / ultralytics / opencv / vosk / whisper ever** |
| Runtime | `MAX_CONCURRENT_JOBS=1`, ports loopback-only, public access only via Apache Basic-Auth vhost |
| AI keys | Deepgram (STT/TTS, $200 credit), Gemini P15 project `yusufdydx01` free tier `gemini-3.1-flash-lite`, YouTube cookies file in data volume |
| Test protocol | **Fail-stop:** one bounded job per verification, poll ≤10×, stop at first terminal state, never retry-loop a failing pipeline |

### Pre-push quality gate (every phase — run locally before `git push`)
The failure we had (15-min wait → build error) is prevented by failing in seconds:
1. `grep -rn "torch\|ultralytics\|mediapipe\|opencv" backend/Dockerfile backend/.dockerignore docker-compose.pull.yml` → only comments allowed
2. YAML-parse all workflows/compose files (`python3 -c yaml.safe_load`)
3. TypeScript: ensure no obvious syntax errors in edited `.tsx` (balanced braces in added blocks)
4. `git diff --stat` reviewed; **no `.env`, `.htpasswd-novaclip`, or cookie files staged** (`git status` clean of secrets)
5. Workflow runs API + frontend as **parallel jobs** so a frontend error surfaces in ~1 min instead of after the Rust compile

### Post-deploy verification script (after every pull)
```bash
curl -s http://127.0.0.1:8000/health          # {"database":"connected","status":"healthy"}
curl -s http://127.0.0.1:3000/health           # same, via frontend proxy
curl -s http://127.0.0.1:8000/youtube/cookies  # {"exists":true,...}
docker compose -f docker-compose.pull.yml ps  # both Up
df -h / | tail -1                              # free ≥3GB or STOP
```

---

## Phase 1 — File lifecycle rules (delete means delete)

**Problem found in code:** `delete_task` (tasks.rs:902) deletes the DB row + outputs dir, but **leaks the source file** in `/app/temp` (your 885MB RuU6Y7SS3B0.mp4). `delete_clip` (tasks.rs:1335) deletes only the DB row — the clip's mp4 files stay on disk forever.

**Design decisions:**
- Source file is **retained while its task exists** (needed for crop re-renders in Phase 3, and Repurpose's "Completed Task" mode re-reads the original source — repurpose.rs `resolve_source`).
- Deleting a **clip** in UI → delete DB row + its `file_path` + its `clean_path` (raw pre-caption version) from disk.
- Deleting a **task** in UI → delete DB row + outputs dir (existing) **+ source temp file** (`/app/temp/<video_id>.mp4` for downloads, `/app/temp/uploads/<file>` for uploads) **+** extracted audio mp3 sidecars.
- Failed/cancelled jobs: source may be cleaned immediately (no clips worth keeping); completed jobs: retain per above. Optional later: 48h TTL janitor for orphaned temp files.

**Acceptance metrics:** after UI-deleting a test task, `find /app/temp /app/outputs -name "*<task-prefix>*"` returns nothing; disk free returns to pre-job baseline ±50MB; `/health` still 200.

## Phase 2 — Title-based output filenames

**Problem:** outputs are `clip_01_<taskid8>.mp4` and `captioned_<uuid>.mp4` (clip.rs:48, caption.rs:213); uploads lose their original name entirely (media.rs renames to UUID).

**Naming scheme:** `<slug>-clip01.mp4`, `<slug>-clip01-captioned.mp4`, `<slug>-merged.mp4`
- Slug: lowercase, ASCII, non-alphanumerics → `-`, max 60 chars. Source for slug, in priority order: (1) yt-dlp title fetched after download (one `--print title` metadata call, cookies-aware) + saved to `tasks.source_title`, (2) original upload filename (patch media.rs to preserve a sanitized stem), (3) fallback `novaclip-<taskid8>`.
- Apply at: `extract_clip`, `burn_captions` output, `edit::sibling` helper (trim/merge), originality-boost output. Internal temp files (trimmed_, placeholder_, *.ass) may keep current names.
- Existing clips are **not** renamed retroactively (DB paths stay valid).

**Acceptance metrics:** new job's outputs match `^[a-z0-9-]+-clip[0-9]{2}(-captioned)?\.mp4$`; zero UUIDs in `/app/outputs/<task>/` final filenames; downloads from UI carry the same names.

## Phase 3 — Crop position L / C / R

**Problem:** vertical crop is always center (clip.rs `build_crop_filter`), so off-center speakers get cut.

**Design:**
- Job-level default at creation (Left/Center/Right dropdown next to aspect ratio).
- Per-clip override on the Task page: **L | C | R** buttons per clip → re-render that clip from the retained source with the chosen crop offset (new endpoint `POST /tasks/{id}/clips/{clip_id}/recrop`), reusing extract+captions path with the segment's existing timestamps/words.
- Auto (`Auto L/R`) is Phase 7 only.

**Acceptance metrics:** re-cropped clip is 1080×1920 (ffprobe), differs from center version (frame diff), original clip row/file replaced atomically (no orphan files), job with default Center unchanged from today.

## Phase 4 — Library picker (existing videos, search, multi-select)

**Problem:** NovaEdit only accepts fresh uploads (`resolve_upload_path` → `/app/temp/uploads`); Repurpose's "Completed Task" is a plain single `<select>` with no search (Repurpose.tsx:111).

**Design:**
- New read API: `GET /library/clips?q=&limit=` — flat list across undeleted tasks: `{clip_id, task_id, title (source_title), hook_title, duration, source_type}`; case-insensitive substring search on title + hook_title. (list_tasks only returns clip counts; get_task is per-task — picker needs this flat endpoint.)
- **NovaEdit:** footage area gains "Use existing clips" — live-search input, checkbox multi-select (thumbnail strip from existing clip file previews), chosen clips added as refs `clip://<clip_id>`. Backend `preprocess_footage` resolves `clip://` via DB `generated_clips.file_path` lookup (never from user-supplied paths — no traversal).
- **Repurpose:** replace plain `<select>` with the same search-filtered dropdown (single-select remains — one campaign has one source; its backend already resolves the original source + cached transcript).

**Acceptance metrics:** search filters titles as-you-type (no page reload); selecting clips in NovaEdit produces a job whose footage index lists those clips; Repurpose task-mode job completes from picker selection; deleted tasks/clips never appear in results.

## Phase 5 — Download cap ≤1080p (disk protection)

**Problem:** `bestvideo*+bestaudio/best` grabs 4K AV1 (885MB for 38 min).

**Change:** format selector → `bestvideo*[height<=1080]+bestaudio/best[height<=1080]/best`, keep mp4 merge + cookies/deno as-is.

**Acceptance metrics:** ffprobe source height ≤1080; 38-min-class source ≤350MB; short-video jobs unchanged in quality (1080 output canvas is already our max).

## Phase 6 — Narrate workspace (new tab, Clipper untouched)

**Placement:** new `/narrate` page + Nav tab. Clipper UI is not modified. Backend: `/narrate/*` endpoints reusing TTS (`tts.rs` Deepgram Aura/ElevenLabs paths), transcript, caption-burn, and edit-merge code.

**Flow:**
1. **Import:** picker (Phase 4) multi-select clips from any jobs (or a fresh URL/upload job created by Clipper first). Order = timeline order, drag-reorder.
2. **Script rows:** Intro / bridge-before-each-clip / Outro. Sources: typed by user, or Gemini-drafted from clip transcripts (editable, approval required — backend rewrites only on explicit toggle).
3. **Voice per row (UI choice):** Deepgram Aura TTS from row text, **or** uploaded own VO audio. **No duration limit** on either; upload cap 1GB (irrelevant for audio).
4. **AI fit-to-duration (optional toggle, TTS rows only):** given max-seconds-per-visual (default 10s, slider 5–20s ≈2.5 words/sec), Gemini rewrites rows to fit, preserving names/numbers/CTA verbatim. User edits before synthesis.
5. **Visuals:** frozen frame from the *next* clip with slow zoompan, **rotating to a new scene frame every ~7s** (scene frames via existing ffmpeg scene detection) so long narration never freezes on one image. No external B-roll, no vision calls.
6. **Assembly (ffmpeg):** `[VO over stills] → [clip, original audio] → [VO bridge] → … → [outro over CTA card]`; hard cuts + 200ms audio crossfades; narration segments muted-under nothing (no music bed); captions burned on narration rows from word timestamps (TTS) or Deepgram transcript of uploaded VO.
7. **CTA card:** generated 1080×1920 card (ffmpeg drawtext over last clip frame): channel line + source URL text + user website/CTA text.
8. **Output:** title-slugged filename (Phase 2), preview + download on the Narrate page; job survives browser close (server-side worker + History listing).

**Acceptance metrics:** each narration row's visual duration == its audio duration ±0.5s (ffprobe); frame changes ≥1 per 10s during any >10s narration; clip audio present only in clip rows (loudness check); captions visible on narration rows (ASS exists + final frame differs from clean render); total duration = sum of rows ±1s; one bounded test job, fail-stop.

## Phase 7 — Optional: automatic L/R via lightweight face detection

YuNet ONNX (~350KB model) via `opencv-python-headless` (~90MB wheel, no torch): sample 1fps, median face-center → pick L/C/R window per clip automatically. Gate: image size delta ≤150MB, per-clip detect time ≤2s on 2 cores, spot-check 5 clips vs manual L/C/R agreement ≥80%. Skip entirely if Phase 3 manual override proves enough.

---

## Build order & rollback

`1 (lifecycle) → 2 (naming) → 5 (1080p cap) → 3 (crop) → 4 (picker) → 6 (Narrate) → 7 (optional YuNet)`

Each phase = one commit on `diet` → one Actions build → pull → post-deploy verification → one bounded test. Rollback = pull previous image tag `ghcr.io/yusufdydx/novaclip-api:sha-<prev>` (both tags are published per build); DB migrations are additive-only, so old images run against new schema.

## Standing risks

| Risk | Mitigation |
|---|---|
| Rust compile error wastes a cycle | Pre-push gate (§0); split Actions jobs so frontend fails in ~1 min |
| Disk fills mid-job (source + outputs + temp) | 1080p cap (Ph.5); lifecycle cleanup (Ph.1); abort tests if free <3GB |
| Gemini segment <8s rejected | Already patched (Ph. dedup 8s); prompt asks 15–60s |
| YouTube bot-check returns | Cookies in data volume + deno in image; checker endpoint tests before real jobs |
| Free-tier quota (Gemini P15 / Deepgram credit) | One bounded job per verification; monitor usage, rotate to P16–P18 if a project gets restricted |

---

## Phase 8 — Caption wrap + aspect-aware drag positioning (added after user QA)

**Root cause of overflow:** every caption Dialogue uses an absolute `\pos(width/2, y)` tag, which defeats libass smart wrapping — lines of up to `max_words_per_line` (3–6) at large fonts bleed off both edges on 1080-wide output.

**Fixes (implement locally with the batch, one GitHub build at the end):**
1. **Wrap:** break caption lines by estimated character width — `max_chars ≈ width / (font_size × 0.62)` (with safe margins), balanced sub-lines; keep karaoke word timing per sub-line. No `\pos` for normal lines (use bottom-center alignment + margins) *or* keep `\pos` only with pre-wrapped `\N` sub-lines whose width is provably in-frame.
2. **Position slider:** job-level "caption height" (bottom → top fraction) in Clipper settings, wired to `position_y_frac` (backend CaptionOptions already supports Y; add `position_x_frac`).
3. **Drag illustrator (fullscreen):** stage sized to the *selected output aspect* (9:16 tall phone frame, 16:9 wide, 1:1 square, 4:3) — the stage literally reshapes when the user changes aspect. A sample caption chip is draggable within the frame bounds; **✕ cancel discards**, Save stores `x_frac`/`y_frac` (resolution-independent fractions). Backend burns captions at `pos(x_frac*W, y_frac*H)`.

**Acceptance metrics:** no caption line exceeds frame width at any supported font size (frame-grab spot checks at 3 timestamps/clip); drag UI stage aspect matches selected output (screenshot/DOM ratio check); saved position reproduces within ±2% on re-render; cancel leaves previous position unchanged.

---

## Pending fixes

_(P1 below was implemented 2026-12-28 — kept here as the record of what was fixed.)_

### P1 — History page: show error state + Retry outside the Narrate workspace — DONE 2026-12-28
- **Problem:** On History, a failed/error task is indistinguishable from a still-processing one: the status badge (History.tsx card) uses the same amber styling for every non-completed status, and neither the card nor the preview modal shows progress %, `progress_message`, or any error text — the modal only says "No clips available". There is also no Retry action anywhere except the Narrate workspace's Direct section, so a failed Direct job's error/retry is invisible from History and from the Task page.
- **Fix when started:** (1) distinct red badge + error/progress text (status, %, message, provider error summary) on the History card and preview modal for `error`/`failed` tasks; (2) a Retry button reachable from History (and Task page): `POST /narrate-direct/jobs/{id}/plan` for `narrate-direct`, normal requeue/replan for other types; (3) keep completed-task UI unchanged.
- **Acceptance:** a failed Direct job shows a red error badge + the verbatim provider error on its History card/modal, and Retry from History resumes planning (checkpointed) with spinner/progress feedback; processing and completed cards unchanged.

### P2 — Per-bracket correction prompt on match errors — IMPLEMENTED 2026-12-28 (fuzzy STT-tolerant validation, AI best-candidate suggestion capped for mandatory review, per-bracket correction endpoint + UI box with spinner/error handling, quoted-phrase caption correction; timestamps untouched)
- **Problem (verified on live job ec87a63a):** instructions #3 and #10 returned `MATCH_NOT_FOUND` because Deepgram misheard the *source* transcript inside the quoted phrases — "GR Academy" was transcribed as "grown academy" (source sentence 283), and "let the skill pay for the rent" region was garbled ("lend the skill…", sentence 80). The user's pasted script correctly fixes the *VO-side* text (script alignment, D7) but never corrects the *source-side* transcript the AI matches against, and `matched_text` validation is exact-substring, so a correct quote in the user's wording is rejected.
- **Design (the "will the engine work by Deepgram updating?" answer: no re-transcription needed):**
  1. **Text layer only, timestamps untouched.** Deepgram word timestamps/indices stay the timing master (same D7 principle as script alignment). A correction replaces *words/text* in the stored source sentences/words — engine cuts, boundaries, and caption timing are identical; no Deepgram re-run, no re-billing, no timestamp drift.
  2. **Correction box per failed bracket** in the review UI: user pastes correct wording and/or free-form guidance ("he says GR Academy — transcript wrote 'grown academy'"). Stored per instruction_index with the plan.
  3. **Retry only corrected brackets:** Call B prompt gains the correction as authoritative context; `matched_text` validation becomes fuzzy (normalized token similarity) instead of exact substring, while the engine still resolves ss/es → timestamps itself.
  4. **AI suggestion:** Call B also returns its best candidate span + verbatim source text even when `found=false`, pre-filled into the row so the user confirms/edits instead of typing from scratch. Unmatched brackets become editable EDL rows (sentence range + crop + ack) like matched ones.
  5. **Persist confirmed corrections** into the stored source sentence/word text (1:1 token substitutions; multi-word corrections fall back to sentence-text correction for AI+captions display) so burned captions also read "GR Academy", and re-renders/retries keep the correction.
- **Acceptance:** on job ec87a63a, entering the correction for #10 matches sentence 283 and #3 matches sentences ~79–80 without re-transcribing anything; ffprobe evidence ranges unchanged from engine resolution; burned captions show the corrected wording; other brackets/matches untouched (checkpoint reuse intact).

### P3 — Refresh button on the History detail / Task page (queued 2026-12-28, do not start until told; retargeted same day per user correction)
- **Problem (user-corrected location):** the stale ~85% is seen on the **History detail / Task page** — the slug-titled page opened via History's "Open Task Page" (`/task/{id}`) — after the job has actually completed. It is **not** the Narrate Direct job view: that page's Recent Direct jobs list already auto-refreshes every 10s and shows the true status correctly, so no change is wanted there. (History cards/modal already poll every 3s since P1; the gap is the Task/detail page not reflecting completion without a manual reload.)
- **Fix when started:** add a manual **Refresh** button on the Task page (near the status/progress header) that re-fetches the task (`GET /tasks/{id}`) on click — brief spinner, verbatim error toast/banner on failure, previous state left intact; investigate why the page's SSE/polling missed the terminal transition at the same time (fix the root cause if it's a simple missed-terminal-status bug, button is the guaranteed fallback). Button only where stated; History list/modal behaviour unchanged.
- **Acceptance:** on the Task page of a completed job still showing e.g. 85%, click Refresh → immediately shows completed/100% with clips/preview/download, no full page reload; during processing it shows the latest progress/progress_message; on fetch failure it shows the verbatim error.

### P4 — Direct download + copy-link in History detail (queued 2026-12-28, do not start until told)
- **Problem/request:** The History preview modal (opened from a History card) shows each clip's video player but offers no way to download the file or copy its URL — unlike the Task page, which already has per-clip Download buttons (Task.tsx:270, :906, `api.clipFileUrl` → `/tasks/{taskId}/clips/{clipId}/file`, api.ts:113-114). The user wants the direct file URL from History to feed an external online compressor (no-quality-loss tool of their choice).
- **Fix when started:** in the History preview modal, per clip add (1) a **Download** button (`<a href={fileUrl} download={filename}>`, same pattern as Task page) and (2) a **Copy direct link** button copying an absolute URL that **must end in the real `.mp4` filename** (external compressor tools reject/ignore extensionless URLs). That requires one small backend addition: an alias route `GET /tasks/{id}/clips/{clipId}/file/{filename}` in `routes/clips.rs` (next to the existing `/file` serve_clip route) that serves the same clip file when `{filename}` ends in `.mp4` (keep the existing extensionless `/file` route untouched for video players/thumbnails; Content-Disposition/other headers stay keyed to the DB `clip.filename`). Copied URL shape: `https://456.licofy.com/tasks/{taskId}/clips/{clipId}/file/<slug>-clip01-captioned.mp4`. Optionally mirror on the History card for completed tasks' first clip.
- **No-login requirement (user-confirmed 2026-12-28):** the copied link must work with **no login at all** — external compressor tools fetch it anonymously, so credentials-in-URL is unacceptable. Design: the task/clip UUIDs in the path are the capability (128-bit, unguessable; anyone holding the link can download that one clip — acceptable to the user for this use, links are per-clip). Implementation: (1) backend alias route as above; (2) a narrow Apache vhost exclusion on 456.licofy.com — mirroring the existing `/narrate-direct-instructions.md` exclusion pattern — that proxies **only** `GET /tasks/<uuid>/clips/<uuid>/file/<name>.mp4` without Basic-Auth; every other path (including the extensionless `/file`, task lists, and all other pages) keeps requiring login exactly as today. No expiry/revocation in v1 (signed-token variant only if the user later asks).
- **Acceptance:** from History detail, Download saves the exact clip file (byte-identical, no re-encode); Copy puts an absolute URL **ending in `.mp4`** (the clip's real filename) on the clipboard; that URL fetched **with no credentials** (external curl) returns 200 and byte-identical content to `/file`, while unauthenticated requests to `/`, the task list, and non-`.mp4` `/file` URLs still return 401 and the existing `.md` exclusion still works; works for completed Clipper/Narrate/Studio task clips shown in the modal; existing `/file` players/thumbnails unchanged.

### P6 — Finer progress during final assembly (queued 2026-12-28, do not start until told; user chose segment-count granularity)
- **Problem:** render's final assembly stage sits at a static 85% for many minutes (single filter_complex encode of all segments), looking frozen even though work is progressing.
- **Fix when started:** during final assembly, normalize/encode per segment sequentially (or otherwise emit per-segment progress) with messages like `Assembling final video… segment 7 of 21` and progress mapped into the 85–95 band; final concat + caption burn after. Keep output identical (same codec/settings); failure mid-assembly surfaces the segment index like other stage errors.
- **Acceptance:** a long render's assembly phase shows monotonically increasing segment counts/percentages (no 10-minute static 85%); final file unchanged in duration/codec vs before.

### P7 — Run Rust unit tests in CI (queued 2026-12-28, do not start until told; user approved)
- **Problem:** unit tests exist in the worker crate (narrate_direct fuzzy/salvage/planner/boundary tests, etc.) but Actions only runs `cargo check`/build — tests never execute, so regressions would pass silently.
- **Fix when started:** add a `cargo test -p novaclip-worker` step to `.github/workflows/build-diet-images.yml` after the cargo-check step (GitHub-hosted runner; zero VPS load; keep the existing published `CARGO_ERRORS.txt` behaviour for compile failures). If any pre-existing test fails on first run, fix the test/code in the same change and note it.
- **Acceptance:** Actions run shows the test step executing and passing (test count visible in log); a deliberately broken assertion would fail the run (spot-checked by reading logs, not by breaking mainline).
