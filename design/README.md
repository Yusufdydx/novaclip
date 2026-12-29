# novaclip-diet — design (Remotion render service)

Programmatic-only Remotion v4 render service. One generic composition
(`DesignVideo`, 720×1280 @ 30fps by default) driven entirely by a props JSON
supplied by the backend. Runs in its own Docker container (handled by parent);
this directory is app code only.

## Run locally

```bash
npm install
npm start            # node server.mjs on PORT (default 8080)
npm run dev-studio   # Remotion Studio (requires @remotion/cli installed ad-hoc: npx remotion studio src/index.ts)
```

## Env vars

| Var | Default | Purpose |
|-----|---------|---------|
| `PORT` | `8080` | HTTP listen port |
| `OUT_DIR` | `/app/design-data/outputs` | Where stills/renders are written (`stills/`, `renders/`) |
| `SRC_DIRS` | `/app/design-data/inputs:/app/design/public` | Colon-separated dirs searched for source media by filename |
| `REMOTION_PUBLIC_KEY` | unset | Remotion license key; if set, passed as `licenseKey` to `renderMedia`/`renderStill` |

Chromium: `@remotion/renderer` downloads its headless shell on first render
(`ensureBrowser()` is called; no system Chrome required).

## Endpoints (plain `node:http`, no express)

- `GET /health` → `{ok:true}`
- `POST /still` body `{jobId, timeSec, props, sourceFileRel?}` →
  `{path, file}` — renders one PNG at frame `round(timeSec*30)` into
  `<OUT_DIR>/stills/<jobId>-<frame>.png`.
- `POST /render` body `{jobId, props, sourceFileRel?}` → `202 {renderId}` —
  async MP4 render to `<OUT_DIR>/renders/<jobId>.mp4`. **Concurrency = 1**:
  jobs queue behind a semaphore; only one render runs at a time (still renders
  share the same lock) to bound CPU/RAM.
- `GET /render/:id` → `{pct, stage, done, error, output}` (404 if unknown).

## Props (`DesignVideo`)

```json
{
  "sourceSrc": "inputs/clip.mp4 | null (server-resolved filename)",
  "width": 720, "height": 1280, "durationInSeconds": 10,
  "hookTitle": "...", "hookUntilSec": 3,
  "accentColor": "#FFD400", "titleColor": "#FFFFFF",
  "captionStyle": "pop | karaoke | beast | minimal",
  "captions": [{"text":"Hello","start":0.2,"end":0.8}],
  "lowerThird": {"name":"...","role":"...","fromSec":2,"toSec":6} ,
  "zoomSegments": [{"fromSec":1,"toSec":3,"scale":1.15}],
  "backgroundColor": "#000000"
}
```

Width/height/duration are props-driven via `calculateMetadata` in
`src/Root.tsx`; the server also overrides them from props.

## How the backend calls it

1. Drop (or reference) the source video in a `SRC_DIRS` directory.
2. `POST /render {jobId, props: {..., sourceSrc: "<filename only>"}}`
   (or `sourceFileRel`). Server copies/symlinks it into `public/inputs/` and
   sets `props.sourceSrc = inputs/<basename>` before bundling/rendering.
   `null` → describe-only (colored background, no video).
3. Poll `GET /render/:id` until `done`; fetch the MP4 from
   `<OUT_DIR>/renders/<jobId>.mp4` (shared volume / path returned in `output`).
4. Use `POST /still` for cheap preview frames at any `timeSec`.

## Resource notes

- Bundle is built once and cached (in-process promise).
- Concurrency is hard-capped at 1 render; queueing is unbounded (in-memory).
- Renders are CPU-heavy: size the container (≥2 CPU, ≥4 GB RAM recommended)
  and expect the Chromium headless shell download on first use.
- `public/inputs/*` and `outputs/` are gitignored.

## Layout

- `src/index.ts` — `registerRoot`
- `src/Root.tsx` — `DesignVideo` composition + `calculateMetadata`
- `src/DesignVideo.tsx` — the generic props-driven composition
- `server.mjs` — `node:http` service (health / still / render)
- `vendor/` — reference template sources (see parent notes; not imported by the app)
