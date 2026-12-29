import { useEffect, useMemo, useState, type CSSProperties } from "react";
import { Clapperboard, Sparkles, Image as ImageIcon, Check, Download, Link2, RefreshCw, Trash2 } from "lucide-react";
import { toast } from "sonner";
import { API_BASE } from "../lib/api";
import ElapsedTimer from "../components/ElapsedTimer";

const card: CSSProperties = {
  background: "#131318", border: "1px solid rgba(255,255,255,0.08)",
  borderRadius: "16px", padding: "1.25rem", marginBottom: "1.25rem",
};
const labelStyle: CSSProperties = {
  display: "flex", alignItems: "center", gap: "0.4rem", fontSize: "0.82rem",
  color: "#aaa", fontWeight: 700, marginBottom: "0.4rem",
};
const selectStyle: CSSProperties = {
  width: "100%", background: "#0c0c0f", color: "#fff", border: "1px solid rgba(255,255,255,0.15)",
  borderRadius: "8px", padding: "0.45rem 0.5rem", fontSize: "0.82rem", fontWeight: 700,
};

type SourceMode = "workspace" | "url" | "describe";

interface DesignSource {
  task_id: string;
  title?: string;
  source_type?: string;
  clips?: { clip_id: string; filename?: string; duration?: number }[];
}

function parseJSON(v: any): any {
  if (v === null || v === undefined || v === "") return null;
  if (typeof v === "object") return v;
  if (typeof v === "string") { try { return JSON.parse(v); } catch { return null; } }
  return null;
}
function unwrapJob(d: any): any {
  if (!d || typeof d !== "object") return d;
  return d.job || d;
}
function errMsg(d: any, fallback: string, status?: number): string {
  return d?.error || (typeof d?.detail === "string" ? d.detail : "") || (status ? `${fallback} (HTTP ${status})` : fallback);
}
function parseDate(v?: string | number | null): Date | null {
  if (!v) return null;
  if (typeof v === "number") return new Date(v < 1e11 ? v * 1000 : v);
  const s = String(v).trim();
  const sqliteUtc = /^\d{4}-\d{2}-\d{2} \d{2}:\d{2}:\d{2}$/.test(s) ? `${s.replace(" ", "T")}Z` : s;
  const t = Date.parse(sqliteUtc);
  return Number.isNaN(t) ? null : new Date(t);
}
function timeAgo(v?: string | number | null): string {
  const d = parseDate(v);
  if (!d) return "";
  const diff = Date.now() - d.getTime();
  const mins = Math.floor(diff / 60000);
  if (mins < 1) return "just now";
  if (mins < 60) return `${mins}m ago`;
  const hours = Math.floor(mins / 60);
  if (hours < 24) return `${hours}h ago`;
  return `${Math.floor(hours / 24)}d ago`;
}
function jobTitle(j: any): string {
  return j?.title || j?.source_title || (j?.brief ? String(j.brief).slice(0, 60) : "") || j?.source_url || j?.id || "Design job";
}
function findVideoFile(job: any): string | null {
  if (!job) return null;
  const keys = ["output_file", "video_file", "render_file", "final_file", "output", "file", "video_url", "result_file"];
  for (const k of keys) { if (typeof job[k] === "string" && job[k]) return job[k]; }
  for (const v of Object.values(job)) { if (typeof v === "string" && /\.mp4(\?.*)?$/i.test(v)) return v; }
  const stills = parseJSON(job.stills_json) || job.stills;
  if (Array.isArray(stills)) {
    const mp4 = stills.find((s: any) => typeof s === "string" && /\.mp4(\?.*)?$/i.test(s));
    if (mp4) return mp4;
  }
  return null;
}
function fileUrl(job: any, filename: string): string {
  const clean = String(filename).replace(/^\/+/, "");
  // Absolute URLs pass through; bare filenames are served under the job.
  if (/^https?:\/\//i.test(clean)) return clean;
  const id = job?.id || job?.job_id;
  if (clean.includes("/design/")) return `${API_BASE}/${clean.replace(/^\//, "")}`;
  return `${API_BASE}/design/${id}/file/${clean.split("/").pop()}`;
}
function colorsOf(spec: any): string[] {
  const raw = spec?.colors || spec?.palette || spec?.color_palette || spec?.theme?.colors;
  if (Array.isArray(raw)) return raw.filter((c: any) => typeof c === "string").slice(0, 8);
  if (raw && typeof raw === "object") return Object.values(raw).filter((c: any) => typeof c === "string").slice(0, 8) as string[];
  const single = [spec?.background, spec?.bg_color, spec?.accent, spec?.accent_color, spec?.primary_color].filter(Boolean);
  return single as string[];
}

export default function Design() {
  const [sourceMode, setSourceMode] = useState<SourceMode>("workspace");
  const [sources, setSources] = useState<DesignSource[]>([]);
  const [sourceTaskId, setSourceTaskId] = useState("");
  const [sourceClipId, setSourceClipId] = useState("");
  const [sourceUrl, setSourceUrl] = useState("");
  const [brief, setBrief] = useState("");
  const [captionStyle, setCaptionStyle] = useState("pop");
  const [quality, setQuality] = useState("1080p");
  const [busy, setBusy] = useState("");
  const [copied, setCopied] = useState(false);

  const [jobs, setJobs] = useState<any[]>([]);
  const [job, setJob] = useState<any>(null);

  const geminiKey = () => localStorage.getItem("novaclip_gemini_key") || "";

  const selectedSource = useMemo(() => sources.find((s) => s.task_id === sourceTaskId) || null, [sources, sourceTaskId]);

  const spec = useMemo(() => parseJSON(job?.spec_json) || parseJSON(job?.spec) || null, [job]);
  const stillFiles = useMemo(() => {
    const parsed = parseJSON(job?.stills_json) || job?.stills || parseJSON(spec?.stills);
    if (!Array.isArray(parsed)) return [] as string[];
    return parsed.map((s: any) => (typeof s === "string" ? s : s?.filename || s?.file || s?.path || "")).filter(Boolean).filter((f: string) => !/\.mp4(\?.*)?$/i.test(f));
  }, [job, spec]);
  const videoFile = useMemo(() => findVideoFile(job), [job]);
  const progressPct = useMemo(() => {
    const p = Number(job?.progress ?? 0);
    if (!p) return 0;
    return Math.max(0, Math.min(100, p <= 1 ? p * 100 : p));
  }, [job]);
  const isRendering = job?.status === "rendering";
  const isDone = ["completed", "done", "finished"].includes(job?.status || "");

  const refreshJobs = async () => {
    try {
      const r = await fetch(`${API_BASE}/design/jobs`);
      const d = await r.json().catch(() => ({}));
      if (!r.ok) throw new Error(errMsg(d, "Failed to load design jobs", r.status));
      const list = Array.isArray(d) ? d : (d.jobs || d.items || []);
      setJobs(Array.isArray(list) ? list : []);
    } catch (e: any) { toast.error(e.message || "Failed to load design jobs"); }
  };

  const refreshJob = async (id: string) => {
    const r = await fetch(`${API_BASE}/design/jobs/${id}`);
    const d = await r.json().catch(() => ({}));
    if (!r.ok) throw new Error(errMsg(d, "Failed to load design job", r.status));
    const j = unwrapJob(d);
    setJob(j);
    return j;
  };

  useEffect(() => {
    (async () => {
      try {
        const r = await fetch(`${API_BASE}/design/sources`);
        const d = await r.json().catch(() => ({}));
        if (!r.ok) throw new Error(errMsg(d, "Failed to load workspace sources", r.status));
        const list = Array.isArray(d) ? d : (d.sources || []);
        setSources(Array.isArray(list) ? list : []);
      } catch (e: any) { toast.error(e.message || "Failed to load workspace sources"); }
    })();
    refreshJobs();
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  // Poll while rendering (manual approve flow).
  useEffect(() => {
    if (!job?.id || job.status !== "rendering") return;
    let stop = false;
    const tick = async () => {
      try {
        const j = await refreshJob(job.id);
        if (j?.status !== "rendering") {
          stop = true;
          if (j?.status === "completed" || j?.status === "done") toast.success("Design video rendered!");
          else if (j?.error) toast.error(j.error);
          refreshJobs();
        }
      } catch {}
    };
    const iv = setInterval(() => { if (!stop) tick(); else clearInterval(iv); }, 3000);
    return () => { stop = true; clearInterval(iv); };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [job?.id, job?.status === "rendering"]);

  const createJob = async () => {
    if (!brief.trim()) { toast.error("Describe your design first"); return; }
    if (sourceMode === "workspace" && (!sourceTaskId || !sourceClipId)) { toast.error("Pick a task and a clip first"); return; }
    if (sourceMode === "url" && !sourceUrl.trim()) { toast.error("Paste a YouTube link first"); return; }
    setBusy("Creating job…");
    try {
      const payload: any = {
        source_mode: sourceMode,
        brief: brief.trim(),
        caption_style: captionStyle,
        quality,
        ...(sourceMode === "workspace" ? { source_task_id: sourceTaskId, source_clip_id: sourceClipId } : {}),
        ...(sourceMode === "url" ? { source_url: sourceUrl.trim(), url: sourceUrl.trim() } : {}),
        ...(geminiKey() ? { gemini_key: geminiKey() } : {}),
      };
      const r = await fetch(`${API_BASE}/design/jobs`, { method: "POST", headers: { "Content-Type": "application/json" }, body: JSON.stringify(payload) });
      const d = await r.json().catch(() => ({}));
      if (!r.ok) throw new Error(errMsg(d, "Failed to create design job", r.status));
      const created = unwrapJob(d);
      const id = created?.id || created?.job_id || d?.id;
      if (!id) throw new Error("Server did not return a job id");
      setJob(created);

      setBusy("Generating design spec…");
      const sr = await fetch(`${API_BASE}/design/jobs/${id}/spec`, { method: "POST", headers: { "Content-Type": "application/json" }, body: JSON.stringify(geminiKey() ? { gemini_key: geminiKey() } : {}) });
      const sd = await sr.json().catch(() => ({}));
      if (!sr.ok) throw new Error(errMsg(sd, "Failed to generate design spec", sr.status));
      const specJob = unwrapJob(sd);
      if (specJob && (specJob.spec_json || specJob.spec || specJob.id)) setJob(specJob);
      else await refreshJob(id).catch(() => {});
      // If the job was only created (no spec fields), refetch for spec_json.
      const latest = specJob?.spec_json || specJob?.spec ? specJob : await refreshJob(id).catch(() => specJob);
      const src = sd.spec_source || sd.source || specJob?.spec_source || parseJSON(latest?.spec_json)?.spec_source || parseJSON(latest?.spec)?.spec_source;
      toast.success(src === "gemini" ? "Design spec ready (Gemini)" : src === "fallback" ? "Design spec ready (fallback template)" : "Design spec ready");
      refreshJobs();
    } catch (e: any) {
      toast.error(e.message || "Failed to create design job");
    } finally { setBusy(""); }
  };

  const renderStills = async () => {
    if (!job?.id) return;
    setBusy("Rendering preview stills…");
    try {
      const r = await fetch(`${API_BASE}/design/jobs/${job.id}/stills`, { method: "POST", headers: { "Content-Type": "application/json" }, body: JSON.stringify({}) });
      const d = await r.json().catch(() => ({}));
      if (!r.ok) throw new Error(errMsg(d, "Failed to render preview stills", r.status));
      const updated = unwrapJob(d);
      if (updated && (updated.stills_json || updated.stills || updated.id)) setJob(updated);
      await refreshJob(job.id).catch(() => {});
      toast.success("Preview stills ready");
      refreshJobs();
    } catch (e: any) { toast.error(e.message || "Failed to render preview stills"); }
    finally { setBusy(""); }
  };

  const approveRender = async () => {
    if (!job?.id) return;
    setBusy("Starting render…");
    try {
      const r = await fetch(`${API_BASE}/design/jobs/${job.id}/render`, { method: "POST", headers: { "Content-Type": "application/json" }, body: JSON.stringify({}) });
      const d = await r.json().catch(() => ({}));
      if (!r.ok) throw new Error(errMsg(d, "Render refused", r.status));
      const updated = unwrapJob(d);
      if (updated?.id) setJob(updated);
      else await refreshJob(job.id).catch(() => {});
      toast.success("Rendering your design video…");
      refreshJobs();
    } catch (e: any) { toast.error(e.message || "Render refused"); }
    finally { setBusy(""); }
  };

  const openJob = async (id: string) => {
    try { await refreshJob(id); } catch (e: any) { toast.error(e.message || "Failed to load design job"); }
  };

  const deleteJob = async (id: string, title?: string, status?: string) => {
    if (status === "rendering") { toast.error("Render in progress — wait for it to finish, then delete"); return; }
    if (!window.confirm(`Delete design job${title ? ` "${title}"` : ""}?\n\nThis removes the job, its preview stills and its rendered video from the server. This cannot be undone.`)) return;
    try {
      const r = await fetch(`${API_BASE}/design/jobs/${id}`, { method: "DELETE" });
      const d = await r.json().catch(() => ({}));
      if (!r.ok) throw new Error(errMsg(d, "Failed to delete design job", r.status));
      toast.success("Design job deleted");
      if (job?.id === id) setJob(null);
      refreshJobs();
    } catch (e: any) { toast.error(e.message || "Failed to delete design job"); }
  };

  const copyVideoLink = async () => {
    if (!videoFile || !job) return;
    const url = fileUrl(job, videoFile);
    try {
      await navigator.clipboard.writeText(url);
      setCopied(true);
      setTimeout(() => setCopied(false), 2500);
      toast.success("Link copied");
    } catch { toast.error("Copy failed — select the link manually"); }
  };

  const tabBtn = (active: boolean): CSSProperties => ({
    padding: "0.4rem 0.7rem", borderRadius: "8px", cursor: "pointer", fontSize: "0.78rem", fontWeight: 700,
    border: `1px solid ${active ? "#22d3ee" : "rgba(255,255,255,0.15)"}`,
    background: active ? "rgba(34,211,238,0.12)" : "#131318",
    color: active ? "#22d3ee" : "#aaa", flex: 1,
  });

  const specHook = spec?.hook_title || spec?.title || spec?.hook || spec?.headline || "";
  const specDuration = spec?.duration ?? spec?.duration_seconds;
  const specStyle = spec?.style || spec?.caption_style || job?.caption_style || captionStyle;
  const swatches = colorsOf(spec);

  return (
    <div style={{ maxWidth: "1240px", margin: "0 auto", padding: "1.5rem 1rem 3rem" }}>
      <div style={{ textAlign: "center", marginBottom: "2rem" }}>
        <div style={{ display: "inline-flex", alignItems: "center", gap: "0.5rem", background: "rgba(34,211,238,0.1)", border: "1px solid rgba(34,211,238,0.3)", padding: "0.4rem 1rem", borderRadius: "20px", color: "#22d3ee", fontSize: "0.78rem", fontWeight: 800, textTransform: "uppercase", letterSpacing: "0.08em", marginBottom: "1.2rem" }}>
          <Clapperboard size={14} /> Design
        </div>
        <h1 style={{ fontSize: "clamp(1.8rem, 3.8vw, 3rem)", fontWeight: 900, lineHeight: 1.1, color: "#fff", marginBottom: "0.75rem" }}>
          Describe it. <span style={{ color: "#22d3ee" }}>Design it. Ship it.</span>
        </h1>
        <p style={{ fontSize: "1rem", color: "#a1a1aa", maxWidth: "700px", margin: "0 auto" }}>
          Turn a clip or a brief into a styled vertical video — approve the look from stills before it renders.
        </p>
      </div>

      <div style={{ display: "grid", gridTemplateColumns: "minmax(300px, 380px) 1fr", gap: "1.25rem", alignItems: "start" }}>
        <div>
          <div style={card}>
            <label style={labelStyle}><Clapperboard size={15} color="#22d3ee" /> 1 · Source</label>
            <div style={{ display: "flex", gap: "0.4rem", marginBottom: "0.75rem" }}>
              <button type="button" onClick={() => setSourceMode("workspace")} style={tabBtn(sourceMode === "workspace")}>From workspace</button>
              <button type="button" onClick={() => setSourceMode("url")} style={tabBtn(sourceMode === "url")}>Paste URL</button>
              <button type="button" onClick={() => setSourceMode("describe")} style={tabBtn(sourceMode === "describe")}>Describe only</button>
            </div>

            {sourceMode === "workspace" && (
              <div style={{ display: "flex", flexDirection: "column", gap: "0.6rem" }}>
                <select value={sourceTaskId} onChange={(e) => { setSourceTaskId(e.target.value); setSourceClipId(""); }} style={selectStyle}>
                  <option value="">{sources.length ? "Pick a task…" : "No workspace tasks found"}</option>
                  {sources.map((s) => <option key={s.task_id} value={s.task_id}>{s.title || s.task_id}{s.source_type ? ` (${s.source_type})` : ""}</option>)}
                </select>
                <select value={sourceClipId} onChange={(e) => setSourceClipId(e.target.value)} disabled={!selectedSource} style={{ ...selectStyle, opacity: selectedSource ? 1 : 0.6 }}>
                  <option value="">{selectedSource ? "Pick a clip…" : "Pick a task first"}</option>
                  {(selectedSource?.clips || []).map((c) => (
                    <option key={c.clip_id} value={c.clip_id}>{c.filename || c.clip_id}{typeof c.duration === "number" ? ` · ${Math.round(c.duration)}s` : ""}</option>
                  ))}
                </select>
              </div>
            )}

            {sourceMode === "url" && (
              <input className="input" placeholder="YouTube link — https://www.youtube.com/watch?v=…" value={sourceUrl} onChange={(e) => setSourceUrl(e.target.value)} style={{ fontSize: "0.85rem" }} />
            )}

            {sourceMode === "describe" && (
              <div style={{ fontSize: "0.78rem", color: "#888", background: "#0c0c0f", border: "1px solid rgba(255,255,255,0.08)", borderRadius: "8px", padding: "0.6rem 0.7rem" }}>
                No footage needed — the design is generated from your brief alone (text, shapes and captions).
              </div>
            )}

            <label style={{ ...labelStyle, marginTop: "1rem" }}>2 · Brief</label>
            <textarea className="input" rows={4} value={brief} onChange={(e) => setBrief(e.target.value)}
              placeholder={"e.g. 'Bold yellow hook: 3 mistakes that cost creators money, fast cuts, big word-by-word captions, red arrow pointing at the price…'"}
              style={{ width: "100%", fontSize: "0.85rem" }} />

            <label style={{ ...labelStyle, marginTop: "1rem" }}>Caption style</label>
            <select value={captionStyle} onChange={(e) => setCaptionStyle(e.target.value)} style={selectStyle}>
              <option value="pop">Pop — big bold words pop in word-by-word</option>
              <option value="karaoke">Karaoke — words highlight as they're spoken</option>
              <option value="beast">Beast — loud, event-style emphasis with emojis/shake</option>
              <option value="minimal">Minimal — small clean pill captions, low-key</option>
            </select>

            <label style={{ ...labelStyle, marginTop: "1rem" }}>Output quality</label>
            <select value={quality} onChange={(e) => setQuality(e.target.value)} style={selectStyle}>
              <option value="720p">720p (720×1280, fastest)</option>
              <option value="1080p">1080p (1080×1920)</option>
              <option value="4k">4K (2160×3840, slow on this VPS)</option>
            </select>

            <button type="button" onClick={createJob} disabled={!!busy} className="btn btn-primary"
              style={{ marginTop: "1.25rem", width: "100%", background: "var(--accent)", color: "#000", fontWeight: 800, display: "inline-flex", alignItems: "center", justifyContent: "center", gap: "0.5rem" }}>
              <Sparkles size={16} /> {busy || "Create & generate design spec"}
            </button>
          </div>

          <div style={card}>
            <div style={{ display: "flex", alignItems: "center", justifyContent: "space-between", marginBottom: "0.6rem" }}>
              <label style={{ ...labelStyle, marginBottom: 0 }}>Design jobs</label>
              <button type="button" className="btn btn-ghost btn-sm" onClick={refreshJobs} style={{ display: "inline-flex", alignItems: "center", gap: "0.35rem" }}><RefreshCw size={13} /> Refresh</button>
            </div>
            {jobs.length === 0 ? (
              <div style={{ fontSize: "0.82rem", color: "#888" }}>No design jobs yet — create one above.</div>
            ) : (
              <div style={{ display: "flex", flexDirection: "column", gap: "0.4rem" }}>
                {jobs.map((j: any) => {
                  const failed = j.status === "error" || j.status === "failed";
                  const badgeBg = ["completed", "done"].includes(j.status) ? "#047857" : failed ? "#7f1d1d" : "#854d0e";
                  const id = j.id || j.job_id;
                  return (
                    <div key={id} onClick={() => openJob(id)} style={{ display: "flex", alignItems: "center", gap: "0.6rem", textAlign: "left", width: "100%", background: job?.id === id ? "rgba(34,211,238,0.08)" : "#0c0c0f", border: `1px solid ${job?.id === id ? "rgba(34,211,238,0.4)" : "rgba(255,255,255,0.08)"}`, borderRadius: "8px", padding: "0.5rem 0.7rem", cursor: "pointer" }}>
                      <span style={{ flex: 1, minWidth: 0 }}>
                        <span style={{ display: "block", fontSize: "0.82rem", color: "#fff", fontWeight: 700, overflow: "hidden", textOverflow: "ellipsis", whiteSpace: "nowrap" }}>{jobTitle(j)}</span>
                        <span style={{ display: "block", fontSize: "0.72rem", color: "#888" }}>{j.status}{timeAgo(j.created_at) ? ` · ${timeAgo(j.created_at)}` : ""}</span>
                      </span>
                      <span style={{ fontSize: "0.68rem", fontWeight: 900, padding: "0.15rem 0.55rem", borderRadius: "999px", background: badgeBg, color: "#fff", textTransform: "uppercase", flexShrink: 0 }}>{j.status}</span>
                      <button type="button" title="Delete job, stills and rendered video" onClick={(e) => { e.stopPropagation(); deleteJob(id, jobTitle(j), j.status); }} style={{ display: "inline-flex", alignItems: "center", background: "transparent", border: "1px solid rgba(255,255,255,0.12)", borderRadius: "6px", padding: "0.3rem", color: "#fca5a5", cursor: "pointer", flexShrink: 0 }}>
                        <Trash2 size={13} />
                      </button>
                    </div>
                  );
                })}
              </div>
            )}
          </div>
        </div>

        <div>
          {!job && (
            <div style={card}>
              <div style={{ fontSize: "0.85rem", color: "#ccc" }}>No job selected yet. Create one from the form, or pick a job from the list.</div>
            </div>
          )}

          {job && (
            <>
              <div style={card}>
                <div style={{ display: "flex", alignItems: "flex-start", justifyContent: "space-between", gap: "0.75rem", flexWrap: "wrap" }}>
                  <div style={{ minWidth: 0 }}>
                    <div style={{ fontSize: "0.95rem", color: "#fff", fontWeight: 800 }}>{jobTitle(job)}</div>
                    <div style={{ fontSize: "0.75rem", color: "#888", marginTop: "0.2rem" }}>
                      {job.status}{job.created_at ? ` · created ${timeAgo(job.created_at)}` : ""}{" "}
                      <ElapsedTimer from={job.created_at} frozenAt={isDone || job.status === "error" || job.status === "failed" ? (job.completed_at || job.updated_at || null) : null} style={{ marginLeft: "0.3rem" }} />
                    </div>
                  </div>
                  <span style={{ display: "inline-flex", alignItems: "center", gap: "0.5rem" }}>
                    <span style={{ fontSize: "0.68rem", fontWeight: 900, padding: "0.2rem 0.6rem", borderRadius: "999px", background: ["completed", "done"].includes(job.status) ? "#047857" : job.status === "error" || job.status === "failed" ? "#7f1d1d" : "#854d0e", color: "#fff", textTransform: "uppercase" }}>{job.status}</span>
                    <button type="button" title="Delete job, stills and rendered video" onClick={() => deleteJob(job.id, jobTitle(job), job.status)} style={{ display: "inline-flex", alignItems: "center", gap: "0.35rem", background: "rgba(239,68,68,0.1)", border: "1px solid rgba(239,68,68,0.35)", borderRadius: "6px", padding: "0.3rem 0.55rem", color: "#fca5a5", cursor: "pointer", fontSize: "0.72rem", fontWeight: 700 }}>
                      <Trash2 size={13} /> Delete
                    </button>
                  </span>
                </div>
                {job.brief && <div style={{ fontSize: "0.82rem", color: "#ccc", marginTop: "0.6rem", whiteSpace: "pre-wrap" }}>{job.brief}</div>}
                {(job.error || job.error_message) && (
                  <div style={{ marginTop: "0.75rem", fontSize: "0.82rem", color: "#fca5a5", background: "rgba(239,68,68,0.08)", border: "1px solid rgba(239,68,68,0.4)", borderRadius: "8px", padding: "0.6rem 0.7rem", wordBreak: "break-word" }}>{job.error || job.error_message}</div>
                )}
              </div>

              {spec && (
                <div style={card}>
                  <label style={labelStyle}><Sparkles size={15} color="#22d3ee" /> Design spec</label>
                  <div style={{ display: "flex", flexDirection: "column", gap: "0.35rem", fontSize: "0.85rem", color: "#ccc" }}>
                    {specHook && <div><span style={{ color: "#888" }}>Hook:</span> <b style={{ color: "#fff" }}>{specHook}</b></div>}
                    {specDuration !== undefined && specDuration !== null && <div><span style={{ color: "#888" }}>Duration:</span> {Math.round(Number(specDuration))}s</div>}
                    {specStyle && <div><span style={{ color: "#888" }}>Style:</span> {specStyle}</div>}
                    {swatches.length > 0 && (
                      <div style={{ display: "flex", alignItems: "center", gap: "0.4rem", flexWrap: "wrap" }}>
                        <span style={{ color: "#888" }}>Colors:</span>
                        {swatches.map((c, i) => (
                          <span key={i} title={c} style={{ width: "22px", height: "22px", borderRadius: "6px", background: c, border: "1px solid rgba(255,255,255,0.25)" }} />
                        ))}
                        <span style={{ fontSize: "0.72rem", color: "#888" }}>{swatches.join(" · ")}</span>
                      </div>
                    )}
                  </div>
                  <div style={{ display: "flex", gap: "0.5rem", flexWrap: "wrap", marginTop: "1rem" }}>
                    <button type="button" className="btn btn-secondary btn-sm" onClick={renderStills} disabled={!!busy || isRendering} style={{ display: "inline-flex", alignItems: "center", gap: "0.4rem" }}>
                      <ImageIcon size={14} /> Render preview stills
                    </button>
                    <button type="button" className="btn btn-primary" onClick={approveRender} disabled={!!busy || isRendering} style={{ background: "var(--accent)", color: "#000", fontWeight: 800, display: "inline-flex", alignItems: "center", gap: "0.5rem" }}>
                      <Check size={16} /> {isRendering ? "Rendering…" : "Approve & render video"}
                    </button>
                  </div>
                </div>
              )}

              {isRendering && (
                <div style={card}>
                  <div style={{ display: "flex", alignItems: "center", gap: "0.75rem" }}>
                    <span className="spinner" style={{ width: 20, height: 20, borderWidth: 3, flexShrink: 0 }} />
                    <div style={{ flex: 1, fontSize: "0.85rem", color: "#ccc" }}>
                      <b style={{ color: "#fff" }}>Rendering…</b> {job.progress_message || job.status}{progressPct > 0 ? ` (${Math.round(progressPct)}%)` : ""}{" "}
                      <ElapsedTimer from={job.created_at} />
                    </div>
                  </div>
                  <div style={{ height: "8px", borderRadius: "999px", background: "rgba(255,255,255,0.08)", marginTop: "0.75rem", overflow: "hidden" }}>
                    <div style={{ height: "100%", width: `${progressPct || 8}%`, background: "#22d3ee", borderRadius: "999px", transition: "width 0.4s" }} />
                  </div>
                </div>
              )}

              {stillFiles.length > 0 && (
                <div style={card}>
                  <label style={labelStyle}><ImageIcon size={15} color="#22d3ee" /> Preview stills</label>
                  <div style={{ display: "grid", gridTemplateColumns: "repeat(auto-fill, minmax(140px, 1fr))", gap: "0.6rem" }}>
                    {stillFiles.map((f: string, i: number) => (
                      <img key={i} src={fileUrl(job, f)} alt={`Preview still ${i + 1}`} style={{ width: "100%", borderRadius: "10px", border: "1px solid rgba(255,255,255,0.12)", display: "block" }} />
                    ))}
                  </div>
                </div>
              )}

              {videoFile && !isRendering && (
                <div style={card}>
                  <label style={labelStyle}><Check size={15} color="#22d3ee" /> Final video</label>
                  <video controls src={fileUrl(job, videoFile)} style={{ width: "100%", maxHeight: "560px", borderRadius: "12px", border: "1px solid rgba(255,255,255,0.12)", background: "#000" }} />
                  <div style={{ display: "flex", gap: "0.5rem", flexWrap: "wrap", marginTop: "1rem" }}>
                    <a href={fileUrl(job, videoFile)} download className="btn btn-primary" style={{ background: "var(--accent)", color: "#000", fontWeight: 800, display: "inline-flex", alignItems: "center", gap: "0.5rem", textDecoration: "none" }}>
                      <Download size={16} /> Download MP4
                    </a>
                    <button type="button" className="btn btn-secondary btn-sm" onClick={copyVideoLink} style={{ display: "inline-flex", alignItems: "center", gap: "0.4rem" }}>
                      <Link2 size={14} /> {copied ? "Copied ✓" : "Copy link"}
                    </button>
                  </div>
                </div>
              )}

              {!spec && !isRendering && !videoFile && (
                <div style={card}>
                  <div style={{ fontSize: "0.85rem", color: "#ccc" }}>This job has no spec yet — use “Create &amp; generate design spec” to generate one.</div>
                </div>
              )}
            </>
          )}
        </div>
      </div>
    </div>
  );
}
