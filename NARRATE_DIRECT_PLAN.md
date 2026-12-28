# NovaClip — Narrate Direct ("clip clip clip") Plan

**Status: PLAN ONLY — nothing in this document is implemented yet. No code changes until approved.**
Supersedes, for the Narrate page only, the picker-based flow in `BUILD_PLAN.md` Phase 6 (existing mode stays untouched, see §11).
Environment constraints of `BUILD_PLAN.md` §0 apply (never compile Rust on VPS; ≤1 bounded test job per verification, fail-stop), **except the fixed 3GB disk rule, replaced by the dynamic disk gate (D18)** — 3GB was a conservative self-imposed rule, not a system limit; existing jobs run fine with 2.2GB free.

---

## 1. Goal

A single new Narrate mode:

1. User pastes a **YouTube URL directly in Narrate** — no Clipper step, no pre-cut clips. The **full source video** is the only input.
2. User uploads **one continuous voice recording** (their own voice, read from a prepared script) plus an **optional pasted script** (text correction only, §5.3).
3. Inside the recording, the spoken phrase **`clip clip clip`** opens and closes an *instruction interval*. Everything the user says **instruction** is removed from the final audio and used to tell the AI what to find in the source. Everything **outside** intervals is the real narration and plays in the final video.
4. For each instruction interval, the AI (Gemini) semantically locates the exact source sentences answering it and returns JSON. The engine cuts at word/sentence boundaries — evidence segments are **capped at 20 seconds, hard cut at a word boundary, never mid-word** (§8).
5. During narration, the picture is **muted, semantically-unrelated 3-second slices of the full source**, evenly distributed by a deterministic engine planner (§9). No B-roll, no external footage, no sequential looping from 0:00.
6. During evidence, the picture is the matched source segment **with its original audio**.
7. **Subtitles are never from a single source.** The final caption track merges (a) the user's kept narration words and (b) source words inside evidence ranges, offset onto one final timeline, and is **burned once** at the end (§10).
8. User reviews an Edit Decision List (EDL) table — instruction → matched quote → timestamps → duration → confidence → crop — edits it, then renders. Re-renders reuse the stored JSON; the AI is **not** re-called.

### Non-goals (v1)

- No TTS changes; TTS stays only in the existing Narrate mode.
- No visual/content matching from pixels (the AI reads transcripts only — a purely silent on-screen action with no dialogue cannot be located; accepted limitation).
- No multi-source videos (one URL per job).
- **No ChatGPT/OpenAI transcription** (decided): Deepgram word timestamps are the timing master; ChatGPT-style text cleanliness is achieved via the pasted-script alignment (§5.3), not a second transcription service. ChatGPT remains only an upstream, out-of-app scripting aid.
- No automatic re-recording; incomplete markers produce defects the user fixes by re-uploading (§7).

---

## 2. Locked decisions

| # | Decision |
|---|---|
| D1 | Marker = spoken **`clip clip clip`** (three consecutive "clip"), toggle open/close. Chosen because a natural triple repetition is ~impossible in normal narration and a single letter/word is STT-unreliable. |
| D2 | **Hybrid marker handling:** engine finds marker timestamps (exact normalized word search over STT words); AI JSON classifies intervals and decides completeness, meaning, and matches; server validates the AI plan against the word list before any cut (§6, §7). |
| D3 | **AI JSON decides completeness of `clip clip clip` pairs.** Unclosed/nested/empty intervals, missing closer, or a script-vs-audio marker-count mismatch produce `defects[]` in the plan JSON — including the exact place (sentence index + surrounding text) where the user must say `clip clip clip`. A plan with blocking defects **does not validate and cannot render** (§7). |
| D4 | 3-second narration slicing is **engine arithmetic**, not AI. Always **muted**. Zones Beginning → End → Middle, End-zone pointer walks backwards from the tail; on exhaustion a zone **wraps to its start and reuses** slices. First/last 2:00 of source excluded. Evidence ranges excluded from the slice pool (§9). |
| D5 | Evidence cap: **20s max**, whole sentences until the cap; if the next sentence would exceed 20s the segment stops at the previous sentence end — **except** a single sentence that alone exceeds the remaining budget is **hard-cut at the last word boundary ≤ 20.0s** (8ms audio fade to avoid clicks) and flagged `hard_cut_at_20s` in review (§8). |
| D6 | Per-evidence **L/C/R crop switches in the review table** (§12), default from a job-level crop setting (reuses Clipper's setting/filter). Narration slices use the job-level crop only (per-slice switching would look jumpy). |
| D7 | Optional script paste: **proofreading layer only.** Audio word timestamps are the sole timing source; script text corrects STT spelling/names/numbers for (a) what the AI reads and (b) burned captions. Script never moves a cut, never replaces audio. Misaligned stretches fall back to raw transcript (§5.3). |
| D8 | Subtitles: **merged multi-source caption track, burned once** on the final render (§10). Instruction-interval words never appear in captions. |
| D9 | Existing picker/TTS Narrate mode is **not modified** (§11). Pre-push quality gate and rollout rules of `BUILD_PLAN.md` §0 apply. |
| D10 | Middle-zone slice pointer starts at the **middle-zone start** and walks forward (symmetric with Beginning zone; §9). |
| D11 | Evidence starts at the **matched sentence start** (≤0.25s word-gap snap only) — **no pre-roll sentence** (§8). |
| D12 | Outro CTA/branding card **included in v1 but OFF by default**, opt-in per job (§13.6). |
| D13 | **Low confidence (< 0.65) BLOCKS render** until the user reviews and acknowledges (or fixes) that row in the table. Confidence is a smoke signal only — never proof either way (§18 Q2). |
| D14 | **Transcription stays Deepgram Nova-3** (`language=en`) for both source and VO — no ChatGPT/OpenAI. Enabled upgrades vs. today: `utterances=true` for sentence grouping (word timestamps retained as master), and **keyterm/keyword boosting** for the marker phrase + proper names taken from the pasted script (§5.3, §6.1). |
| D15 | **Output duration is computed, never fixed:** `final = Σ kept VO narration (instructions + marker words removed) + Σ evidence durations`. Expected VO ≤ ~30 min (won't approach 1h); no hard 30-min failure — only the existing generous upload/technical caps. The **estimated final duration is shown in the review UI before render** (§12) and must match the render ±0.5s (§16). Example: 20:00 VO with 10 instructions removed and 10 evidence spans × ~10s ⇒ ≈ 21 min out. |
| D16 | **AI context is per-job, per-call, stateless.** Every Gemini call is built fresh from that task's DB rows only (Call A: that job's VO; Call B: one instruction + source windows). No conversation/session state is ever carried across jobs or brackets, so context/tokens cannot accumulate between projects. Long sources are windowed (§8) instead of growing one giant prompt. |
| D17 | **AI/provider errors are surfaced verbatim in the UI** — full, untruncated error code + message (scrollable/copyable, never cropped), with the stage and call that failed, and a retry-that-stage action. Classified codes (`AI_CONTEXT_LIMIT`, `AI_QUOTA`, `AI_MODEL_UNAVAILABLE`, `AI_INVALID_JSON`) are shown **alongside** the raw provider text, never instead of it (§15). |
| D18 | **Dynamic disk gate (replaces fixed 3GB rule):** before download and before render, estimate the stage working set — download: expected source size class (1080p ≈ 350MB/40min; Best/4K ≈ 900MB/40min class) + margin; render: source + accumulated segment encodes + final output estimate + 500MB margin — and refuse only if the estimate exceeds actual free space. **Absolute floor: never start a stage with < 1GB free** (protects SQLite from zero-disk writes). The refusal error names the numbers (needed vs. free), so the user can free space or lower source quality and retry. |

---

## 3. Terminology

| Term | Meaning |
|---|---|
| **Source** | The full downloaded YouTube video for this job. |
| **VO** | The user's single uploaded voice recording. |
| **Interval / bracket** | The span of VO speech between an opening and closing `clip clip clip`. "Bracket" is only a name for that time span — nothing physical is added to the audio. |
| **Narration segment** | VO audio outside intervals. Plays in the final video, over muted slices. |
| **Instruction** | The words inside an interval (directions to the AI + optionally the quoted line to find). Cut out of the final audio entirely. |
| **Evidence segment** | Source audio/video span the AI matched to an instruction. Plays with original source audio. |
| **EDL** | Edit Decision List — the versioned JSON timeline (§13.5) the server stores and renders from. |
| **Defect** | A blocking problem in the VO plan (incomplete markers etc., §7). Job status becomes `needs_rerecord`; render is refused. |

---

## 4. Architecture

```
┌──────────────────────────── UI (frontend/src/pages/Narrate.tsx, new mode tab) ───────────────────────────┐
│  URL import form · VO upload · optional script paste · crop default │ Defects panel │ EDL review table  │
└───────────────────────────────────────────────┬─────────────────────────────────────────────────────────┘
                                                │ HTTPS (existing API server)
┌───────────────────────────────────────────────▼─────────────────────────────────────────────────────────┐
│  API  backend/crates/api/src/routes/narrate_direct.rs  (new; existing narrate.rs untouched)              │
│   POST /narrate-direct/jobs            create: URL (+ crop default) → task row (source_type)              │
│   POST /narrate-direct/jobs/{id}/vo    upload VO audio (+ optional script text)                           │
│   POST /narrate-direct/jobs/{id}/plan  transcribe + build plans (async worker)                            │
│   GET  /narrate-direct/jobs/{id}/plan  plan JSON incl. defects + EDL                                     │
│   PATCH /narrate-direct/jobs/{id}/edl  user edits (sentence range, crop, confidence ack) → new EDL ver.  │
│   POST /narrate-direct/jobs/{id}/render ffmpeg render from EDL (no AI call)                               │
└───────────────────────────────────────────────┬─────────────────────────────────────────────────────────┘
                                                │
┌───────────────────────────────────────────────▼─────────────────────────────────────────────────────────┐
│  WORKER  backend/crates/worker/src/pipeline/narrate_direct.rs  (new module)                              │
│   download (reuse pipeline/download.rs) ─► transcribe source (reuse transcribe_audio: DeepgramWord[])    │
│        │                                                                                                   │
│        ├─► build_sentence_index()      words → numbered sentences w/ timestamps (§5.2)                     │
│        ├─► transcribe VO → vo_words[]                                                                  │
│        ├─► detect_markers()            engine: exact "clip clip clip" word triples + timestamps (§6)      │
│        ├─► align_script()              optional script↔transcript alignment, audio stays master (§5.3)   │
│        ├─► ai_vo_segment_plan()        Gemini Call A: classify VO + completeness defects (§6, §7)        │
│        ├─► validate_plan()             §7 rules — blocking defects refuse render                           │
│        ├─► ai_match_source()           Gemini Call B per instruction: sentence-range JSON (§8)           │
│        ├─► resolve_boundaries()        sentence snap, 20s hard-cut, word-gap snapping (§8)               │
│        ├─► plan_narration_slices()     deterministic 3s zone planner (§9)                                  │
│        ├─► build_timeline_edl()        assemble + offset everything (§13.5)                                │
│        ├─► build_merged_captions()     VO words + source words → one offset word list (§10)                │
│        └─► render()                    ffmpeg per-segment encode → concat → single caption burn (§13.6)     │
│  DB: tasks row (reuse progress/cancel/history/download) + narrate_direct_plans side table (migration 018) │
└──────────────────────────────────────────────────────────────────────────────────────────────────────────┘
        External: Deepgram (STT ×2: source + VO) · Gemini (Call A ×1, Call B ×1 per instruction)
        Existing reused code: download.rs, transcribe.rs, clip.rs build_crop_filter/slugify_title,
        caption.rs burn_captions/get_caption_style, crop.rs output_dimensions, libx264 concat pattern.
```

**Layering rule (applies everywhere):** *AI decides meaning; engine executes at timestamps; server validates AI output before trusting it.* The AI never receives file paths, never returns raw seconds as truth — it returns **indices** (VO sentence/word indices, source sentence indices); the server converts indices → timestamps from its own word lists and rejects anything inconsistent (§7.3).

---

## 5. Stage 1–3: Import, source index, VO + script

### 5.1 Source import
- Reuse the existing download path (yt-dlp, cookies, deno, per-job source-quality setting, ≤1080p default cap from Phase 5) triggered as a `narrate-direct` task so progress/cancel/`/health` behave identically.
- **Disk gate (D18, dynamic):** before download, estimate the source size class (1080p ≈ 300–350MB/40min; Best/4K ≈ 900MB/40min class) + margin and compare with actual free space; absolute floor 1GB free. Refusals name needed-vs-free numbers. (Context: the VPS currently runs fine at 2.2GB free — small/1080p jobs fit comfortably; the gate exists to stop only the specific heavy cases, chiefly 4K sources and long renders whose peak working set — source + segment encodes + final copy coexisting — could reach zero free mid-write.)
- Output: one full source mp4 in the job temp dir + `source_title` slug (existing logic).

### 5.2 Source sentence index
Input: `transcribe_audio` source words (`DeepgramWord{word,start,end}` — already returned today, `transcribe.rs:7`), requested with **Nova-3 + `utterances=true`** (D14). Utterance boundaries are the first grouping signal; word timestamps remain the master for all cutting/caption math.
Grouping into sentences, in order:
1. Use Deepgram utterance boundaries where present.
2. Break after a word ending `.` `?` `!` when STT punctuation is present.
3. Else break at silence gaps ≥ 0.8s between consecutive words.
4. Force-break any run > 30s at its largest internal gap.
Each sentence: `{index, start, end, text, word_start_idx, word_end_idx, segmentation: "punct"|"gap"|"forced"}` (§13.1). Stored verbatim in the plan row — re-renders and re-matches never re-transcribe the source.

### 5.3 VO upload + optional script (audio is master)
- Transcribe VO → `vo_words[]` with timestamps (single source of timing truth for everything VO-related), Nova-3 + `utterances=true` + **keyterms** (D14): always boost `clip clip clip`; if a script was pasted, also boost its capitalized/proper-name tokens — this is the in-app replacement for any external "cleaner" transcription service.
- If script text was pasted: **sequence-align** script sentences ↔ transcript sentences (normalized token similarity, monotonic alignment, no reordering). Where similarity ≥ 0.55, replace the sentence *text* with the script version but keep audio timestamps/word indices untouched. Below threshold → keep raw transcript text and record `alignment: "fallback"` for that sentence.
- Script is also cross-checked for markers: count `clip clip clip` triples in script vs. engine-detected triples in audio. Mismatch → defect `SCRIPT_AUDIO_MARKER_MISMATCH` (§7) showing both counts (warning if script missing; blocking only if script was provided *and* pairs are incomplete in audio).
- Displayed narration/instruction text and burned VO captions use the aligned text; cuts always use audio timestamps.

---

## 6. Stage 4: Marker detection + AI VO segment plan

### 6.1 Engine detection (deterministic)
Normalize each STT word (lowercase, strip punctuation). Find every run of **exactly three consecutive normalized words == "clip"** with inter-word gaps < 1.5s. Record `{word_index, start, end}` per marker. Runs of 1, 2, or ≥4 "clip"s are **not** markers — they are recorded as candidate defects for the AI/server to report (§7), never silently accepted.
Recording guidance (also shown in the UI upload help): say the marker as three separated words — *"clip… clip… clip…"* with tiny pauses. Rapid repetition is what STT most often collapses into a single "clip"; the small gaps keep three words in the transcript and are exactly what the run-detection above expects. Keyterm boosting (D14) further protects the phrase.

### 6.2 Gemini Call A — VO classification + completeness (JSON only)
Input: VO sentences (numbered, script-aligned text where available) + engine marker positions as hints.
Output (§13.2): ordered segments `narration | instruction` by sentence indices, plus `defects[]`.
The AI is explicitly asked to (a) verify every opening `clip clip clip` has a closing one, (b) reject empty instructions, and (c) for any defect state **where** the missing marker belongs.

### 6.3 Server validation (before anything is trusted)
See §7 — the plan is accepted only if every blocking rule passes. This is what makes the AI's "is it complete?" answer trustworthy: two independent detectors (engine word search + AI classification) must agree.

---

## 7. Completeness & validation rules (the "no mistakes" gate)

### 7.1 Blocking defects (`status = needs_rerecord`, render refused)

| Code | Condition | Defect payload tells the user |
|---|---|---|
| `UNCLOSED_INTERVAL` | Odd marker count, or AI plan ends inside an interval | Last narration/instruction sentence index + its text; instruction: *"Say `clip clip clip` after this sentence and re-upload"* — i.e. the JSON fills in the exact place the marker must be spoken. |
| `EMPTY_INSTRUCTION` | Two markers with < 3 spoken words between them | The sentence range to fill with the instruction. |
| `NESTED_OR_ORPHAN_MARKER` | AI classification disagrees with engine marker positions, or a stray 1–2×"clip" run appears where a marker was intended | Sentence index of the offending words + transcript snippet. |
| `MARKER_NOT_FOUND` | Zero markers in the whole VO | *"No `clip clip clip` detected — re-record using the marker phrase."* |
| `SCRIPT_AUDIO_MARKER_MISMATCH` | Script (if pasted) marker count ≠ audio marker count | Both counts and the first divergent sentence. |
| `INVALID_AI_PLAN` | AI JSON fails schema/range checks (§7.3) | Raw excerpt stored for debugging; job retryable, never partially rendered. |

Defect JSON (§13.3) always contains `insert_after_sentence_index` and `say_exactly: "clip clip clip"` when applicable, so the UI can show: *"…end the recording's sentence N with: clip clip clip."* After re-upload the user re-runs planning (new `vo_version`); everything downstream is regenerated — stale EDLs are versioned, never silently reused across VO versions.

### 7.2 Review-required (render allowed only after user acknowledges in the table)

| Code | Condition |
|---|---|
| `LOW_CONFIDENCE_MATCH` | Match confidence < 0.65 (§8) |
| `HARD_CUT_AT_20S` | Evidence truncated by the 20s rule |
| `OVERLAPPING_EVIDENCE` | Two instructions matched overlapping source ranges (allowed after ack; ranges flagged) |
| `SEGMENTATION_FORCED` | A matched sentence came from a forced >30s split (§5.2) |

### 7.3 Anti-hallucination / schema validation (every AI reply, no exceptions)
1. JSON parses and matches the schema (§13); unknown fields ignored, missing required fields → `INVALID_AI_PLAN`.
2. Every index within bounds; instruction sentences disjoint, ordered, non-overlapping; narration = exact complement of instructions + markers.
3. Boundaries claimed as markers must actually be engine-detected `clip clip clip` triples at those word indices.
4. For matches: `matched_text` normalized must be a substring of the concatenated cited source sentences; otherwise reject, **one** corrective retry, then defect `INVALID_AI_PLAN` for that bracket (other brackets unaffected, job state `needs_review`).

---

## 8. Stage 5: Instruction → evidence matching (Gemini Call B, per instruction)

**Inputs:** the instruction text (script-aligned), numbered source sentences.
**Long-source handling (deterministic, engine-side):** if the sentence list exceeds ~1,500 sentences, split into overlapping windows (600s of audio, 60s overlap, global indices preserved); collect candidate matches per window; if top candidates disagree, one adjudication call receives only the candidate spans. Short sources (the normal case, incl. 40-min videos ≈ 600–900 sentences) go in a single call.

**Output** (§13.4): `{start_sentence, end_sentence, confidence, matched_text, reasoning}`.

**Boundary resolution (engine, after validation):**
1. `start = sentences[start].start`, `end = sentences[end].end`.
2. Snap outward ≤0.25s to the nearest word gap (start to previous word's end + 0.05; end to next word's start − 0.05), never crossing into a neighbouring sentence's words.
3. Expand sentence-by-sentence only while total ≤ 20.0s (the AI range may be widened by the user in review, §12, subject to the same cap).
4. **Hard cut:** if the range still exceeds 20.0s (single long sentence), cut at the last word boundary ≤ start+20.0, add 80ms audio fade-out, flag `HARD_CUT_AT_20S`.
5. Minimum sane evidence duration 1.5s; below → `LOW_CONFIDENCE_MATCH`-style review flag (likely wrong match).
6. Overlap with another evidence range → `OVERLAPPING_EVIDENCE` flag (§7.2), ranges are *not* auto-trimmed.

Instruction audio itself is spliced out at the marker word timestamps (open marker start → close marker end removed), with 30ms fades at the splice to avoid clicks.

---

## 9. Stage 6: Narration visual planner (deterministic, engine)

Purpose: fill every narration segment with muted 3.0s slices so the picture during VO is varied, evenly distributed, and never sequential playback from 0:00.

```
usable   = [120s .. duration-120s]                 # head/tail exclusion (D4)
zones    = thirds(usable)                           # Beg | Mid | End
pointers = { Beg: zones.Beg.start  (forward, +3s per slice),
             Mid: zones.Mid.start  (forward, +3s per slice),
             End: zones.End.end    (backward, −3s per slice) }
rotation = [Beg, End, Mid]                          # repeating
pool rule: a slice is skipped (pointer advances) if it intersects ANY evidence range
           or an already-used slice in this job's current sweep.
wrap rule: pointer past zone end → reset to zone start (reuse after full sweep, D4).
slice    = exactly 3.0s (final slice of a narration segment may be < 3.0s, trimmed by segment length)
encode   = muted (-an), job-level crop filter, 1080-canvas per aspect, fps=30 (same filters as today)
```

Edge cases: source shorter than ~4:30 makes first/last-2:00 exclusion degenerate → if usable < 300s, fall back to excluding only 10% head/tail and flag `SEGMENTATION_FORCED`-style warning `SHORT_SOURCE_ZONES` in the plan; if still < 60s usable, single-zone sequential muted slices (flagged). The planner always emits an exact partition of each narration segment's duration (sum of slices == segment duration ±0.05s) and stores every slice `{source_start, source_end, zone, sweep}` in the EDL for audit/replay.

Note the deliberate difference from today: current narration visuals loop one pre-cut clip from offset 0 in 3.5s chunks (`narrate.rs:117`). Here slices come from the full source, rotate across zones, and avoid evidence ranges.

---

## 10. Captions: merged multi-source track, burned once

**Current behavior (for contrast):** narration captions are burned per segment before concat (`narrate.rs:428`); clip entries arrive pre-captioned, forcing the `clean_path` workaround to avoid double captions (`narrate.rs:97`).

**New behavior:**
1. Build the final timeline offsets from the EDL (§13.5): each segment gets `final_start`.
2. Caption words =
   - **VO words** whose timestamps fall inside *kept* narration ranges (markers and instructions excluded by construction), text = script-aligned where available (§5.3), shifted by `final_start − segment_start`.
   - **Source words** inside each evidence range, shifted the same way.
3. Merge, sort by start, drop overlaps (VO wins on tie — they cannot overlap by construction), producing **one word list for the whole video from two independent sources**.
4. Burn **once** on the assembled final file with the existing caption style/position settings and `add_subtitles` gate. If subtitles are off, no burn step at all.
5. Because evidence comes from the raw full source (no baked captions exist), double-captioning is impossible by construction.

---

## 11. Existing mode untouched

`Narrate.tsx` existing picker/TTS flow, `routes/narrate.rs` (`/narrate/draft`, `/narrate/shorten`), and `pipeline/narrate.rs` are **not modified**. Direct mode is added beside them (new tab/section in the same page, new router file, new worker module). Rollback = hide the Direct tab; DB migration is additive-only so old code runs against the new schema.

## 12. Review UI (before render)

Table, one row per instruction/evidence pair plus defects panel:

| Col | Content / action |
|---|---|
| # | Bracket order |
| Your instruction | Aligned text (read-only) |
| Matched quote | Source sentences text (from `matched_text`, server-verified) |
| Source range | start/end sentence dropdowns (editable; re-snap + re-cap per §8 on save) |
| Duration | computed, red if > 20s pre-hard-cut |
| Confidence | badge; `< 0.65` highlighted (`LOW_CONFIDENCE_MATCH`) |
| Flags | `HARD_CUT_AT_20S`, `OVERLAPPING_EVIDENCE`, … with ack checkbox |
| Crop | **L / C / R dropdown per row** (D6) |
| Preview | 2 thumbnails (first/last frame of segment) — frame grabs by ffmpeg, cheap |

Top: defects panel (§7.1) with exact re-record instructions; **estimated final duration** (`Σ kept VO + Σ evidence`, D15) shown prominently before render; provider/AI error banner area showing **full untruncated error text** when a stage failed (D17). Render button **disabled** while blocking defects exist or flags unacknowledged. Any edit creates EDL v+1 (stored JSON diff-able, old versions kept); render always uses the latest validated EDL and **never calls the AI**.

## 13. JSON schemas (contract)

### 13.1 Source sentence
```json
{"index":141,"start":612.4,"end":618.9,"text":"He found the safe behind the painting.","word_start_idx":2103,"word_end_idx":2111,"segmentation":"punct"}
```
### 13.2 VO segment plan (Gemini Call A out; server-validated §7.3)
```json
{"complete":true,
 "segments":[{"type":"narration","sentence_start":0,"sentence_end":5},
             {"type":"instruction","sentence_start":6,"sentence_end":8,"marker_word_start":412,"marker_word_end":414}],
 "defects":[]}
```
### 13.3 Defect
```json
{"code":"UNCLOSED_INTERVAL","blocking":true,"after_sentence_index":8,
 "context_text":"…imagine this happens.","say_exactly":"clip clip clip",
 "message":"Say 'clip clip clip' after this sentence, then re-upload."}
```
### 13.4 Match result (Gemini Call B out; validated §7.3/§8)
```json
{"instruction_index":0,"start_sentence":141,"end_sentence":143,"confidence":0.91,
 "matched_text":"He found the safe behind the painting. It held forty years of letters.",
 "reasoning":"Instruction paraphrases this moment."}
```
### 13.5 Timeline EDL (server-generated, versioned, stored; the render input)
```json
{"version":3,"vo_version":2,"source_duration":2423.0,"segments":[
  {"type":"narration","vo_start":0.0,"vo_end":18.2,"final_start":0.0,"slices":[{"source_start":120.0,"source_end":123.0,"zone":"beg","sweep":0}]},
  {"type":"evidence","source_start":612.4,"source_end":625.0,"final_start":18.2,"crop":"C","confidence":0.91,"flags":[]},
  {"type":"narration","vo_start":41.5,"vo_end":66.0,"final_start":30.8,"slices":[…]}],
 "caption_words":[{"word":"Imagine","start":0.0,"end":0.4,"origin":"vo"}, …]}
```
### 13.6 Render
Per segment: narration → concat its 3s slices (muted, cropped) trimmed to `vo_end−vo_start`, mux kept VO audio; evidence → cut source range, apply row crop, source audio (80ms edge fades; VO splices 30ms). All segments → existing normalize-scale/pad/fps30 + concat filter → merged-caption burn once if enabled → optional existing watermark reused unchanged; **outro CTA/branding card included but OFF by default** (opt-in per job, D12) → final file row + task complete. Progress/cancel semantics identical to existing worker tasks.

## 14. Storage (migration 018, additive only)

New side table `narrate_direct_plans(task_id PK → tasks.id, source_path, vo_path, vo_version, source_words_json, vo_words_json, source_sentences_json, script_text, script_alignment_json, segment_plan_json, defects_json, matches_json, edl_json, edl_version, provider_error_json, status, created_at, updated_at)`. Task row reuses `tasks` (`source_type='narrate-direct'`) for SSE progress, cancel, history, download. No existing table altered.

## 15. Failure handling summary

| Failure | Behavior |
|---|---|
| Dynamic disk estimate exceeds free space, or free < 1GB floor (D18) | Named error showing needed-vs-free numbers; job stops before download/render; user lowers source quality or frees space and retries |
| Deepgram/Gemini down, quota, model unavailable, or context/token limit | Job `failed` at the named stage; **raw provider error (code + full message) stored untruncated and shown verbatim in the UI** with a classified badge (`AI_CONTEXT_LIMIT` / `AI_QUOTA` / `AI_MODEL_UNAVAILABLE`) and a retry-that-stage button; nothing partially rendered. Context isolation (D16) + source windowing (§8) make context-limit failures unlikely by construction; if one still occurs it is surfaced, never swallowed or cropped |
| AI plan invalid (§7.3) | One corrective retry → `INVALID_AI_PLAN` defect; other brackets unaffected |
| Blocking defects (§7.1) | `needs_rerecord`, render refused, exact fix text shown |
| Cancel requested | Existing `check_cancelled` polling in worker loop |
| ffmpeg segment failure | Job fails naming segment index; completed segments kept for debug in job temp dir |

## 16. Verification & acceptance metrics (per `BUILD_PLAN.md` fail-stop protocol)

1. Marker test (Todo 0 below) passes before build starts.
2. Unit-ish checks (local, off-VPS compile only via CI): planner partitions exact durations, wrap works, evidence ranges excluded; boundary snap + 20s hard-cut at word edges; caption offset math on synthetic timelines; validation rejects planted defects of every §7.1 code.
3. One bounded end-to-end job: markers detected 100% on the test VO; every evidence segment ≤ 20.0s (`ffprobe`), no mid-word cuts (spot-check 3 segments), matched quotes actually audible (`loudness`/frame checks), VO instructions absent from final audio, captions present in both VO and evidence spans with no doubles, narration slices muted and non-sequential (log slice starts), final duration == EDL total ±0.5s.
4. Rollback rehearsal: hide Direct tab → existing Narrate still completes a job.

---

## 17. Todo

### Gate 0 — before any code
- [ ] **T0.1 Marker recording test (Deepgram only, D14):** user records 30–60s of real VO containing 4–6 `clip clip clip` pairs, marker spoken spaced (*"clip… clip… clip…"*); compare Deepgram **Nova-3 + keyterms** vs. plain Nova-3 vs. Nova-2 on the *same file*; confirm triples survive as three consecutive "clip" words (≥ 9/10 trials on the chosen config). Fallback if all fail: Deepgram-hosted Whisper model (still timestamped) — **not** ChatGPT/OpenAI. If STT mangles them across the board, revisit the marker phrase *before* building.
- [ ] **T0.2 Script sample:** user pastes the sample script used in T0.1 for alignment tuning.

### Backend
- [ ] **T1.1** Migration `018_narrate_direct.sql` — `narrate_direct_plans` table (§14), additive only.
- [ ] **T1.2** API routes per §4 (`narrate_direct.rs`): create job, VO/script upload, plan trigger, plan GET, EDL PATCH, render POST; register in `routes/mod.rs` + `main.rs`.
- [ ] **T1.3** Worker module `narrate_direct.rs`: source download reuse + disk gate; source transcription + sentence index (§5.2).
- [ ] **T1.4** VO transcription (Nova-3 + utterances + keyterms incl. script proper names, D14) + `detect_markers()` (§6.1) + script alignment (§5.3). Source transcription in T1.3 uses the same Nova-3 + utterances options.
- [ ] **T1.5** Gemini Call A (VO plan + defects, §6.2) with env/config key plumbing identical to `routes/narrate.rs::gemini_json`.
- [ ] **T1.6** `validate_plan()` implementing §7.1/§7.3 + defect JSON (§13.3); status transitions (`planning → needs_rerecord / needs_review / ready`).
- [ ] **T1.7** Gemini Call B per instruction (§8) incl. long-source windowing + anti-hallucination check + one corrective retry.
- [ ] **T1.8** `resolve_boundaries()`: sentence snap, word-gap snap, 20s cap + hard-cut + flags (§8).
- [ ] **T1.9** `plan_narration_slices()` deterministic planner (§9) with evidence exclusion + wrap.
- [ ] **T1.10** `build_timeline_edl()` + `build_merged_captions()` (§10, §13.5).
- [ ] **T1.11** `render()`: per-segment encode, concat, single caption burn, final `generated_clips` row, watermark/CTA reuse (§13.6).
- [ ] **T1.12** Progress messages + cancel polling at each stage; structured `tracing` logs keyed by task id + stage. Provider/AI failures captured **verbatim** (code + full message, stage, attempt) into the plan row (`provider_error` field, §14) for UI display (D17); retry re-runs only the failed stage from stored intermediates.
- [ ] **T1.13** Enforce per-job AI context isolation (D16): every Gemini call built fresh from that task's DB rows; no cross-job/bracket session state; source windowing per §8.

### Frontend
- [ ] **T2.1** Direct-mode section in `Narrate.tsx`: URL field, quality/crop defaults, VO upload, optional script paste, plan/render actions. Existing mode untouched.
- [ ] **T2.2** Defects panel (§7.1) rendering `say_exactly` guidance; render button disabled on blocking defects.
- [ ] **T2.3** EDL review table (§12): sentence-range edits, per-row L/C/R, flag acknowledgements, thumbnails; PATCH creates new EDL version.
- [ ] **T2.4** Post-render preview/download parity with existing Narrate page.
- [ ] **T2.5** Estimated final duration display (D15) + verbatim provider-error banner with classified badge and copyable full text (D17); retry-stage button wired to T1.12.

### Quality gates (per `BUILD_PLAN.md` §0, every push)
- [ ] **T3.1** Pre-push gate: no-ML-stack grep, YAML parse, TS sanity, `git diff --stat` review, no secrets staged.
- [ ] **T3.2** Deterministic unit checks for planner/caption-offset/boundary code (run in CI, not on VPS).
- [ ] **T3.3** Push `diet` → Actions build (api + frontend parallel) → record/attach error file on failure as today.
- [ ] **T3.4** Post-deploy: `docker compose pull`, `/health` both services, free space recorded (dynamic gate D18 uses actual free space — pull only if the image transient fits), existing Narrate smoke job still passes.
- [ ] **T3.5** One bounded Direct-mode end-to-end job; verify §16.3 metrics; stop at first terminal state.

### Follow-ups (only if requested later)
- [ ] **T4.1** Optional polish: VO loudness normalization across splices, 100ms audio crossfades at narration↔evidence joins.
- [ ] **T4.2** Optional: visual (frame-description) matching for silent source moments — explicitly out of v1 (§1).

### 17.1 Phased execution + validation metrics (added at build start)

Rule: **GitHub is touched only after all phases below are complete and locally validated as far as possible** (Rust compile is CI-only per §0 — the VPS must never compile Rust; local validation = rustfmt parse, TS check if RAM allows, static greps, synthetic-logic tests where runnable, diff review). Each phase must pass its metrics before the next phase starts.

#### Phase 0 — Marker gate (T0.1/T0.2, user recording)
- [ ] T0.1/T0.2 done. **Metrics:** ≥9/10 marker triples survive as 3 consecutive "clip" words on chosen Deepgram config; script sample aligns ≥90% sentences at similarity ≥0.55. *Fail → revisit marker phrase/config before any code.*

#### Phase 1 — Foundations (no behavior change)
Tasks: T1.1 migration 018; `transcribe_with_deepgram_ex` (utterances + keyterms, old fn = wrapper, zero caller changes); worker types (§13) + pure logic: `build_sentence_index`, `detect_markers`, `plan_narration_slices`, `resolve_boundaries`, caption-offset merge, `validate_plan` defect rules — as pure functions with `#[cfg(test)]` unit tests.
**Metrics:** migration is additive-only (`git diff` shows no ALTER/DROP on existing tables; `SELECT *` Task queries untouched); unit tests (run in CI, listed here as required cases): planner partitions durations exactly (±0.05s) incl. wrap + evidence exclusion; hard-cut lands on word boundary ≤20.0s; caption offsets monotonic, no overlaps; every §7.1 defect code reproduced by a planted case; existing callers of `transcribe_with_deepgram` unchanged (grep diff). Local: `rustfmt --check` parses all touched files clean.

#### Phase 2 — Worker pipeline (T1.3–T1.13)
Tasks: `narrate_direct.rs` full stage flow (disk gate D18 → download → transcribe both → align script → Call A → validate → Call B per instruction → boundaries → EDL → status transitions), Gemini helper in worker (key/model from `PipelineConfig`, tokens raised vs API helper's fixed 4096 where Call B needs it), verbatim provider-error capture (D17/T1.12), context isolation (D16/T1.13), dispatch branch `source_type == "narrate-direct"` in `lib.rs` beside line 199 (module owns its final status write; plan-only runs end `needs_rerecord`/`needs_review`/`ready`, render ends `completed`).
**Metrics:** dispatch precedes the generated-clips DELETE (early return, like narrate); every stage polls `check_cancelled`; every AI reply passes §7.3 schema/index/substring checks (planted-invalid fixtures rejected); defects JSON matches §13.3 incl. `say_exactly`; EDL duration formula (D15) unit-verified on synthetic timelines; no `chatgpt/openai` references (grep); existing narrate path untouched (`git diff pipeline/narrate.rs` empty).

#### Phase 3 — API (T1.2)
Tasks: `routes/narrate_direct.rs` + registration in `routes/mod.rs`/`main.rs` (own create handler with minimal INSERT relying on DB defaults — avoids touching `create_task`'s 43-column insert and the taken `narrate://` prefix; side-table row created atomically with task); VO upload mirrors `media.rs` (`{temp_dir}/uploads/{uuid}.{ext}`, `upload://` ref, body-limit layer); plan GET scrubs key-like fields (copy `public_payload` pattern); EDL PATCH validates ranges/cap before storing new version; render POST requeues via `job_tx`.
**Metrics:** routes return documented shapes (`{task_id,message}` / §13 JSON); missing task → 404, blocking defects → render refused 409; upload rejects > limit 413 and traversal names; `source_type='narrate-direct'` rows never collide with picker mode (`narrate://` unchanged — grep diff on tasks.rs derivation empty or purely additive branch); OpenAPI-less curl smoke (Phase 5) covers each endpoint once.

#### Phase 4 — Frontend (T2.1–T2.5)
Tasks: Direct section in `Narrate.tsx` (mode state at component top; existing mode JSX/logic untouched — additive branch only); new `api.ts` helpers or `API_BASE` fetches for narrate-direct; **proxy fixes**: add `/narrate-direct/` (and missing `/narrate/`) to `vite.config.ts` dev proxy and `narrate-direct` to `nginx.conf` regex alternation; defects panel, EDL div-rows (no table precedent — match existing tokens), per-row L/C/R, duration estimate, verbatim error banner with copy button.
**Metrics:** `tsc -b` passes (strict mode; follow codebase `any` conventions); existing-mode render payload byte-identical shape (diff review of submit path); Direct tab unreachable-by-default regressions = none (existing page sections render unchanged when mode="existing"); nginx regex matches `/narrate-direct/jobs/...` (regex unit-checked by grep/test string); no new npm dependencies.

#### Phase 5 — Local validation sweep (pre-GitHub, T3.1/T3.2 local part)
- [ ] `rustfmt --check` on all touched `.rs`; `tsc -b` (and `vite build` only if RAM headroom allows — check `free` first, abort if < 800MB available).
- [ ] Static greps: no torch/mediapipe/opencv/ultralytics strings in Docker/CI files; no `.env`/cookies/htpasswd in `git status`; `git diff --stat` reviewed line-by-line for both crates + frontend; YAML parse of any touched workflow/compose (none planned).
- [ ] Synthetic logic tests that can run without full compile: re-verify planner/validation cases by reading + any runnable harness; record explicitly which checks are deferred to CI (cargo test/build) — **"validated here as possible" list written into the commit message**.
- **Metrics:** zero parse errors; zero unintended files in diff; deferred-to-CI list is explicit and short (compile + unit tests only).

#### Phase 6 — GitHub build + deploy (only after Phases 0–5 pass)
Tasks: T3.3–T3.5. Push `diet` → Actions (api+frontend parallel) → `docker compose pull` → `/health` both → existing-mode smoke job → **one** bounded Direct job (fail-stop, poll ≤10×) verifying §16.3: markers 100%, evidence ≤20.0s ffprobe, no mid-word cuts (3 spot-checks), instructions absent from final audio, merged captions present in VO+evidence spans with no doubles, slices muted/non-sequential/zone-rotating per EDL log, final duration == EDL ±0.5s, rollback rehearsal (hide Direct tab → picker mode still completes).
**Metrics:** all §16.3 numbers recorded in the job log/commit note; any failure stops the rollout (no retry-loop) and rolls back by image tag per `BUILD_PLAN.md`.

## 18. Open questions

1. **VO file constraints (DECIDED):** VO expected ≤ ~30 min, never approaching 1h; no hard duration failure — existing generous upload caps apply. Output duration is always computed (D15 formula) and previewed before render.
2. **Low-confidence policy (DECIDED, D13):** matches < 0.65 block rendering until acknowledged/fixed in review. Why confidence can be low, and the catch:
   - *Why it can be low:* (a) instruction is vague ("show where that happens") with no quoted line to anchor on; (b) the topic occurs **multiple times** in the source (recap/intro/outro repeats), so several spans are plausible; (c) your instruction paraphrases heavily vs. the source wording; (d) source transcript noise (names/numbers misheard by STT) weakens the match; (e) the moment described may occur only **visually**, with little dialogue — transcript has nothing solid to match.
   - *The catch:* LLM confidence is a **self-reported, uncalibrated** number — a match can be 0.9 and still wrong, or 0.5 and exactly right. It is a useful smoke signal, never proof. That is why the plan does not trust it alone: `matched_text` must be a verbatim substring of the cited sentences (§7.3), candidates can be adjudicated (§8), and you see the quote + range in review (§12) before rendering. The threshold (0.65) only decides which rows get a warning badge — it never auto-accepts or auto-rejects a match.
   - *Mitigations built into the plan:* quoting the source line inside the instruction (your planned habit) raises match quality more than any threshold; pasted script (§5.3) removes STT-noise mismatches; review-table sentence dropdowns fix a wrong pick in seconds without re-calling the AI.
