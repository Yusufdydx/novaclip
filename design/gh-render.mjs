// GitHub Actions render worker for Design jobs.
//
// Runs on a GitHub-hosted runner (16GB RAM) instead of the 2GB VPS, where
// full-video Remotion renders OOM-kill. Flow:
//   1. Mint a GitHub OIDC token (audience "novaclip-design") -- no secrets
//      are stored in the repo or passed as workflow inputs (the repo is
//      public, run pages are visible to everyone).
//   2. Download spec.json + source video from the VPS dispatch endpoints
//      (VPS verifies the OIDC JWT: repo + run_id binding).
//   3. Render with Remotion (same composition/props as the local service).
//   4. Upload the finished MP4 back to the VPS with a fresh OIDC token.
//
// Local test mode (no OIDC/network):
//   node gh-render.mjs --local-spec spec.json --local-source clip.mp4 --out out.mp4
import fs from 'node:fs/promises';
import fsSync from 'node:fs';
import {createReadStream} from 'node:fs';
import path from 'node:path';
import {fileURLToPath} from 'node:url';

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const PUBLIC_DIR = path.join(__dirname, 'public');
const ENTRY = path.join(__dirname, 'src/index.ts');
const LICENSE_KEY = process.env.REMOTION_PUBLIC_KEY || null;
const FPS = 30;
const AUDIENCE = 'novaclip-design';
const CHROMIUM_OPTS = {flags: {'disable-dev-shm-usage': true}};

function arg(name, fallback = null) {
  const i = process.argv.indexOf(name);
  return i >= 0 && process.argv[i + 1] ? process.argv[i + 1] : fallback;
}

async function mintOidcToken() {
  const url = process.env.ACTIONS_ID_TOKEN_REQUEST_URL;
  const requestToken = process.env.ACTIONS_ID_TOKEN_REQUEST_TOKEN;
  if (!url || !requestToken) {
    throw new Error('OIDC env vars not present (not running on a GitHub runner?)');
  }
  const sep = url.includes('?') ? '&' : '?';
  const res = await fetch(`${url}${sep}format=json&audience=${encodeURIComponent(AUDIENCE)}`, {
    headers: {Authorization: `Bearer ${requestToken}`},
  });
  if (!res.ok) throw new Error(`OIDC token request failed: ${res.status} ${await res.text()}`);
  const body = await res.json();
  if (!body.value) throw new Error('OIDC token response missing value');
  return body.value;
}

async function downloadAuthed(url, token, destPath) {
  const res = await fetch(url, {headers: {Authorization: `Bearer ${token}`}});
  if (!res.ok) throw new Error(`GET ${url} failed: ${res.status} ${await res.text()}`);
  const buf = Buffer.from(await res.arrayBuffer());
  await fs.mkdir(path.dirname(destPath), {recursive: true});
  await fs.writeFile(destPath, buf);
  return res;
}

function deriveDims(props) {
  const width = Number(props?.width) || 720;
  const height = Number(props?.height) || 1280;
  const durationInFrames = props?.durationInFrames
    ? Number(props.durationInFrames)
    : Math.max(1, Math.round((Number(props?.durationInSeconds) || 10) * FPS));
  return {width, height, durationInFrames};
}

async function render(props, sourcePath, output, concurrency) {
  const base = path.basename(sourcePath);
  const destDir = path.join(PUBLIC_DIR, 'inputs');
  await fs.mkdir(destDir, {recursive: true});
  const dest = path.join(destDir, base);
  if (path.resolve(sourcePath) !== path.resolve(dest)) {
    await fs.copyFile(sourcePath, dest);
  }
  const inputProps = {...props, sourceSrc: `inputs/${base}`};
  const {width, height, durationInFrames} = deriveDims(inputProps);
  console.log(`render: ${width}x${height} frames=${durationInFrames} concurrency=${concurrency}`);

  const {bundle} = await import('@remotion/bundler');
  const serveUrl = await bundle({entryPoint: ENTRY, publicDir: PUBLIC_DIR, onProgress: () => {}});
  const {getCompositions, ensureBrowser, renderMedia} = await import('@remotion/renderer');
  try { await ensureBrowser(); } catch (e) { console.error('ensureBrowser warning:', e?.message); }
  const comps = await getCompositions(serveUrl, {inputProps});
  const comp = comps.find((c) => c.id === 'DesignVideo');
  if (!comp) throw new Error('DesignVideo composition not found');

  let lastPct = -1;
  const doRender = () => renderMedia({
    composition: {...comp, width, height, durationInFrames},
    serveUrl,
    codec: 'h264',
    concurrency,
    offthreadVideoThreads: Math.min(Math.max(1, concurrency), 2),
    timeoutInMilliseconds: 240000,
    chromiumOptions: CHROMIUM_OPTS,
    outputLocation: output,
    inputProps,
    onProgress: ({progress}) => {
      const pct = Math.floor(progress * 100);
      if (pct !== lastPct && pct % 5 === 0) { lastPct = pct; console.log(`progress: ${pct}%`); }
    },
    ...(LICENSE_KEY ? {licenseKey: LICENSE_KEY} : {}),
  });
  try {
    await doRender();
  } catch (e) {
    if (!/No frame found|extract_frame|Compositor error/.test(String(e?.message || e))) throw e;
    console.error('transient compositor error, retrying once:', e?.message);
    await doRender();
  }
}

async function main() {
  const out = arg('--out', path.join(process.cwd(), 'output.mp4'));
  const concurrency = Math.max(1, Number(arg('--concurrency', '4')) || 4);
  const apiBase = (arg('--api-base') || '').replace(/\/+$/, '');
  const jobId = arg('--job-id');
  const localSpec = arg('--local-spec');
  const localSource = arg('--local-source');

  let props;
  let sourcePath;
  if (localSpec && localSource) {
    props = JSON.parse(await fs.readFile(localSpec, 'utf8'));
    sourcePath = localSource;
    console.log('local mode: no download/upload');
  } else {
    if (!apiBase || !jobId) throw new Error('--api-base and --job-id are required (or use --local-spec/--local-source)');
    const work = path.join(process.cwd(), 'gh-bundle');
    await fs.mkdir(work, {recursive: true});
    const token = await mintOidcToken();
    const specPath = path.join(work, 'spec.json');
    await downloadAuthed(`${apiBase}/design/dispatch/${jobId}/spec`, token, specPath);
    props = JSON.parse(await fs.readFile(specPath, 'utf8'));
    // Re-mint: the first token may expire during a long download/render.
    const token2 = await mintOidcToken().catch(() => token);
    const res = await downloadAuthed(`${apiBase}/design/dispatch/${jobId}/source`, token2, path.join(work, 'source.mp4'));
    const disposition = res.headers.get('content-disposition') || '';
    const m = disposition.match(/filename="?([^"]+)"?/);
    sourcePath = path.join(work, 'source.mp4');
    if (m) {
      const renamed = path.join(work, path.basename(m[1]));
      if (renamed !== sourcePath) await fs.rename(sourcePath, renamed);
      sourcePath = renamed;
    }
  }

  await render(props, sourcePath, out, concurrency);
  const stat = fsSync.statSync(out);
  console.log(`rendered: ${out} (${stat.size} bytes)`);
  if (stat.size === 0) throw new Error('rendered output is empty');

  if (!localSpec) {
    const token = await mintOidcToken();
    const res = await fetch(`${apiBase}/design/dispatch/${jobId}/output`, {
      method: 'POST',
      headers: {Authorization: `Bearer ${token}`, 'Content-Type': 'video/mp4'},
      body: createReadStream(out),
      duplex: 'half',
    });
    if (!res.ok) throw new Error(`output upload failed: ${res.status} ${await res.text()}`);
    console.log('uploaded output to VPS:', await res.text());
  }
}

main().catch((e) => {
  console.error('gh-render failed:', e?.stack || e);
  process.exit(1);
});
