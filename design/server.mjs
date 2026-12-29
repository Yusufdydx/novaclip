import http from 'node:http';
import fs from 'node:fs/promises';
import fsSync from 'node:fs';
import path from 'node:path';
import {fileURLToPath} from 'node:url';
import crypto from 'node:crypto';

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const PORT = Number(process.env.PORT || 8080);
const OUT_DIR = process.env.OUT_DIR || '/app/design-data/outputs';
const SRC_DIRS = (process.env.SRC_DIRS || '/app/design-data/inputs:/app/design/public')
  .split(':').map((s) => s.trim()).filter(Boolean);
const PUBLIC_DIR = path.join(__dirname, 'public');
const ENTRY = path.join(__dirname, 'src/index.ts');
const LICENSE_KEY = process.env.REMOTION_PUBLIC_KEY || null;
const FPS = 30;

const stillsDir = () => path.join(OUT_DIR, 'stills');
const rendersDir = () => path.join(OUT_DIR, 'renders');
async function ensureDirs() {
  await fs.mkdir(stillsDir(), {recursive: true});
  await fs.mkdir(rendersDir(), {recursive: true});
  await fs.mkdir(path.join(PUBLIC_DIR, 'inputs'), {recursive: true});
}

// --- Concurrency semaphore = 1 (queue others) ---
let tail = Promise.resolve();
function withLock(fn) {
  const run = tail.then(fn, fn);
  // Keep chain alive regardless of outcome.
  tail = run.then(() => undefined, () => undefined);
  return run;
}

// Docker's default /dev/shm is 64MB; Chromium can die under load with it.
// Point Chromium at /tmp instead for both stills and video renders.
const CHROMIUM_OPTS = {flags: {'disable-dev-shm-usage': true}};

// --- Bundle cache (bundle once) ---
let bundlePromise = null;
async function cleanupStaleBundles(keepServeUrl) {
  // Each bundle() copies PUBLIC_DIR (incl. staged inputs, ~150MB+) into a
  // fresh /tmp/remotion-webpack-bundle-* dir and nothing ever removes the
  // old ones. Under the render lock no render is using a stale bundle when
  // a new one has just been built, so delete all but the current.
  try {
    let keepPath = null;
    try { keepPath = new URL(keepServeUrl).pathname; } catch { keepPath = String(keepServeUrl || ''); }
    for (const name of await fs.readdir('/tmp')) {
      if (!name.startsWith('remotion-webpack-bundle-')) continue;
      const p = path.join('/tmp', name);
      if (keepPath && (p === keepPath || keepPath.startsWith(p + '/'))) continue;
      await fs.rm(p, {recursive: true, force: true}).catch(() => {});
    }
  } catch {}
}
async function getBundle() {
  if (!bundlePromise) {
    bundlePromise = (async () => {
      const {bundle} = await import('@remotion/bundler');
      // Remotion 4.0.552: object form. Legacy positional form is
      // bundle(entry, onProgress, options) — passing options as arg 2 fails.
      const url = await bundle({entryPoint: ENTRY, publicDir: PUBLIC_DIR, onProgress: () => {}});
      await cleanupStaleBundles(url);
      return url;
    })();
    bundlePromise.catch(() => { bundlePromise = null; });
  }
  return bundlePromise;
}

function licenseOpts() {
  return LICENSE_KEY ? {licenseKey: LICENSE_KEY} : {};
}

function sanitizeId(id) {
  const s = String(id || '').replace(/[^a-zA-Z0-9._-]/g, '-');
  return s || crypto.randomUUID();
}

/**
 * Resolve source file: props.sourceSrc / sourceFileRel may be a filename or
 * relative path. Copy into public/inputs/<basename> and return the
 * staticFile path `inputs/<basename>` (DesignVideo wraps with staticFile()).
 * Returns null if no source requested. Throws if requested but not found.
 */
async function resolveSource(props, sourceFileRel) {
  const requested = sourceFileRel || props?.sourceSrc || null;
  if (!requested) return null;
  // Already a URL — pass through.
  if (/^https?:\/\//.test(requested)) return requested;
  const base = path.basename(requested);
  const rel = String(requested).replace(/^\/+/, '');
  const candidates = [];
  for (const dir of SRC_DIRS) {
    candidates.push(path.join(dir, rel));
    candidates.push(path.join(dir, base));
  }
  // Also allow an already-staged file in public/inputs.
  candidates.push(path.join(PUBLIC_DIR, 'inputs', base));

  let found = null;
  for (const c of candidates) {
    try { await fs.access(c); found = c; break; } catch {}
  }
  if (!found) {
    const err = new Error(`source file not found: ${requested} (searched ${SRC_DIRS.join(':')})`);
    err.status = 404;
    throw err;
  }
  const destDir = path.join(PUBLIC_DIR, 'inputs');
  await fs.mkdir(destDir, {recursive: true});
  const dest = path.join(destDir, base);
  if (path.resolve(found) !== path.resolve(dest)) {
    // Stage only if missing/broken. A file added to public/inputs AFTER
    // the cached bundle was built is absent from the bundle snapshot
    // (Remotion serves staticFile from the bundle temp dir and 404s),
    // so staging a new file must invalidate the bundle cache to force
    // a re-bundle that includes it.
    let destOk = false;
    try {
      await fs.access(dest);
      destOk = !(await fs.lstat(dest)).isSymbolicLink();
    } catch {}
    if (!destOk) {
      await fs.rm(dest, {force: true});
      // Real copy, not a symlink: the bundler preserves symlinks in the
      // bundle snapshot, and Remotion's static server rejects symlink
      // targets outside the bundle root (404 on staticFile).
      await fs.copyFile(found, dest);
      bundlePromise = null;
    }
  }
  return `inputs/${base}`;
}

function deriveDims(props) {
  const width = Number(props?.width) || 720;
  const height = Number(props?.height) || 1280;
  const durationInFrames = props?.durationInFrames
    ? Number(props.durationInFrames)
    : Math.max(1, Math.round((Number(props?.durationInSeconds) || 10) * FPS));
  return {width, height, durationInFrames};
}

async function selectDesignComposition(serveUrl, inputProps) {
  const {getCompositions, ensureBrowser} = await import('@remotion/renderer');
  try { await ensureBrowser(); } catch (e) { console.error('ensureBrowser warning:', e?.message); }
  const comps = await getCompositions(serveUrl, {inputProps});
  const comp = comps.find((c) => c.id === 'DesignVideo');
  if (!comp) throw new Error('DesignVideo composition not found');
  return comp;
}

async function renderStillJob({jobId, timeSec, props, sourceFileRel}) {
  await ensureDirs();
  const resolved = await resolveSource(props, sourceFileRel);
  const inputProps = {...props, sourceSrc: resolved};
  const {width, height, durationInFrames} = deriveDims(inputProps);
  const frame = Math.max(0, Math.min(durationInFrames - 1, Math.round((Number(timeSec) || 0) * FPS)));
  const serveUrl = await getBundle();
  const comp = await selectDesignComposition(serveUrl, inputProps);
  const {renderStill} = await import('@remotion/renderer');
  const file = `${sanitizeId(jobId)}-${frame}.png`;
  const output = path.join(stillsDir(), file);
  await renderStill({
    composition: {...comp, width, height, durationInFrames},
    serveUrl,
    output,
    frame,
    inputProps,
    chromiumOptions: CHROMIUM_OPTS,
    ...licenseOpts(),
  });
  return {path: output, file};
}

const renders = new Map(); // renderId -> {pct,stage,done,error,output}

async function renderVideoJob({renderId, jobId, props, sourceFileRel}) {
  const entry = renders.get(renderId);
  try {
    await ensureDirs();
    entry.stage = 'resolving-source';
    const resolved = await resolveSource(props, sourceFileRel);
    const inputProps = {...props, sourceSrc: resolved};
    const {width, height, durationInFrames} = deriveDims(inputProps);

    entry.stage = 'bundling';
    const serveUrl = await getBundle();
    entry.stage = 'selecting-composition';
    const comp = await selectDesignComposition(serveUrl, inputProps);

    const output = path.join(rendersDir(), `${sanitizeId(jobId)}.mp4`);
    entry.output = output;
    entry.stage = 'rendering';
    const {renderMedia} = await import('@remotion/renderer');
    const doRender = () => renderMedia({
      composition: {...comp, width, height, durationInFrames},
      serveUrl,
      codec: 'h264',
      // 2GB VPS / 1GiB cgroup: Remotion's default parallel frame rendering
      // OOM-kills the ffmpeg pipe (SIGKILL at frame 49). Serialize frames;
      // slower, but survives. Override with DESIGN_CONCURRENCY if desired.
      concurrency: Math.max(1, Number(process.env.DESIGN_CONCURRENCY || 1) || 1),
      // Single-threaded source extraction: parallel extractors race/OOM on
      // this box (transient "No frame found at position ..." failures).
      offthreadVideoThreads: 1,
      // A single frame (extract + screenshot + encode) can take far longer
      // than Remotion's default timeout on a loaded 2GB box.
      timeoutInMilliseconds: 240000,
      chromiumOptions: CHROMIUM_OPTS,
      outputLocation: output,
      inputProps,
      onProgress: ({progress}) => { entry.pct = progress; },
      ...licenseOpts(),
    });
    try {
      await doRender();
    } catch (e) {
      // Transient compositor frame-extraction failures are retryable; a
      // straight second attempt succeeded in smoke tests. Anything else
      // (codec/validation/OOM) fails immediately as before.
      if (!/No frame found|extract_frame|Compositor error/.test(String(e?.message || e))) throw e;
      entry.stage = 'rendering';
      await doRender();
    }
    entry.pct = 1;
    entry.stage = 'done';
    entry.done = true;
  } catch (e) {
    entry.stage = 'error';
    entry.done = true;
    entry.error = e?.stack || String(e?.message || e);
    console.error(`render ${renderId} failed:`, entry.error);
  }
}

// --- HTTP helpers ---
function sendJson(res, status, obj) {
  const body = JSON.stringify(obj);
  res.writeHead(status, {'Content-Type': 'application/json', 'Content-Length': Buffer.byteLength(body)});
  res.end(body);
}
function readJson(req) {
  return new Promise((resolve, reject) => {
    let data = '';
    req.on('data', (c) => { data += c; if (data.length > 10 * 1024 * 1024) req.destroy(); });
    req.on('end', () => {
      if (!data) return resolve({});
      try { resolve(JSON.parse(data)); } catch (e) { reject(e); }
    });
    req.on('error', reject);
  });
}

const server = http.createServer(async (req, res) => {
  try {
    const url = new URL(req.url, `http://localhost:${PORT}`);
    if (req.method === 'GET' && url.pathname === '/health') {
      return sendJson(res, 200, {ok: true});
    }
    if (req.method === 'POST' && url.pathname === '/still') {
      const body = await readJson(req);
      const result = await withLock(() => renderStillJob({
        jobId: body.jobId || crypto.randomUUID(),
        timeSec: body.timeSec ?? 0,
        props: body.props || {},
        sourceFileRel: body.sourceFileRel ?? null,
      }));
      return sendJson(res, 200, result);
    }
    if (req.method === 'POST' && url.pathname === '/render') {
      const body = await readJson(req);
      const renderId = crypto.randomUUID();
      renders.set(renderId, {pct: 0, stage: 'queued', done: false, error: null, output: null});
      const job = {
        renderId,
        jobId: body.jobId || renderId,
        props: body.props || {},
        sourceFileRel: body.sourceFileRel ?? null,
      };
      // Queue behind semaphore=1 lock; do not await.
      withLock(() => renderVideoJob(job)).catch(() => {});
      return sendJson(res, 202, {renderId});
    }
    const m = url.pathname.match(/^\/render\/([^/]+)$/);
    if (req.method === 'GET' && m) {
      const entry = renders.get(decodeURIComponent(m[1]));
      if (!entry) return sendJson(res, 404, {error: 'unknown render id'});
      return sendJson(res, 200, entry);
    }
    return sendJson(res, 404, {error: 'not found'});
  } catch (e) {
    console.error(e);
    return sendJson(res, e.status || 500, {error: e?.message || String(e)});
  }
});

ensureDirs().then(() => {
  server.listen(PORT, () => console.log(`design render server listening on :${PORT} OUT_DIR=${OUT_DIR}`));
});
