import { useEffect, useMemo, useState, type CSSProperties } from "react";
import { Clapperboard, Sparkles, Image as ImageIcon, Check, Download, Link2, RefreshCw, Trash2, Plus, MessageSquare, Send } from "lucide-react";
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

function emptyEditor(): any {
  return {
    hookTitle: "", hookUntilSec: "", captionStyle: "pop",
    accentColor: "#ffffff", titleColor: "#ffffff", backgroundColor: "#000000",
    lowerThirdEnabled: false, lowerThirdName: "", lowerThirdRole: "", lowerThirdFromSec: "", lowerThirdToSec: "",
    captions: [] as any[], zoomSegments: [] as any[], callouts: [] as any[], shakeSegments: [] as any[],
    trimStartSec: "", trimEndSec: "",
  };
}
function validColor(v: any, fallback: string): string {
  return typeof v === "string" && /^#[0-9a-fA-F]{6}$/.test(v.trim()) ? v.trim() : fallback;
}
function numStr(v: any): string { return v === null || v === undefined || v === "" || Number.isNaN(Number(v)) ? "" : String(v); }
function specToEditor(s: any): any {
  const e = emptyEditor();
  if (!s || typeof s !== "object") return e;
  e.hookTitle = String(s.hookTitle ?? s.hook_title ?? s.title ?? s.hook ?? "");
  e.hookUntilSec = numStr(s.hookUntilSec ?? s.hook_until_sec);
  e.captionStyle = String(s.captionStyle ?? s.caption_style ?? "pop");
  e.accentColor = validColor(s.accentColor ?? s.accent_color ?? s.accent, "#ffffff");
  e.titleColor = validColor(s.titleColor ?? s.title_color, "#ffffff");
  e.backgroundColor = validColor(s.backgroundColor ?? s.background_color ?? s.background ?? s.bg_color, "#000000");
  const lt = s.lowerThird ?? s.lower_third ?? null;
  if (lt && typeof lt === "object") {
    e.lowerThirdEnabled = true;
    e.lowerThirdName = String(lt.name ?? "");
    e.lowerThirdRole = String(lt.role ?? "");
    e.lowerThirdFromSec = numStr(lt.fromSec ?? lt.from_sec);
    e.lowerThirdToSec = numStr(lt.toSec ?? lt.to_sec);
  }
  e.captions = Array.isArray(s.captions) ? s.captions.map((c: any) => ({ text: String(c?.text ?? ""), start: numStr(c?.start), end: numStr(c?.end) })) : [];
  e.zoomSegments = Array.isArray(s.zoomSegments ?? s.zoom_segments) ? (s.zoomSegments ?? s.zoom_segments).map((z: any) => ({ fromSec: numStr(z?.fromSec ?? z?.from_sec ?? z?.from), toSec: numStr(z?.toSec ?? z?.to_sec ?? z?.to), scale: numStr(z?.scale) })) : [];
  e.callouts = Array.isArray(s.callouts) ? s.callouts.map((c: any) => ({ text: String(c?.text ?? ""), fromSec: numStr(c?.fromSec ?? c?.from_sec ?? c?.from), toSec: numStr(c?.toSec ?? c?.to_sec ?? c?.to), xPct: numStr(typeof c?.x === "number" ? Math.round(c.x * 1000) / 10 : c?.x), yPct: numStr(typeof c?.y === "number" ? Math.round(c.y * 1000) / 10 : c?.y), color: c?.color ? String(c.color) : "" })) : [];
  e.shakeSegments = Array.isArray(s.shakeSegments ?? s.shake_segments) ? (s.shakeSegments ?? s.shake_segments).map((z: any) => ({ fromSec: numStr(z?.fromSec ?? z?.from_sec ?? z?.from), toSec: numStr(z?.toSec ?? z?.to_sec ?? z?.to) })) : [];
  e.trimStartSec = numStr(s.trimStartSec ?? s.trim_start_sec);
  e.trimEndSec = numStr(s.trimEndSec ?? s.trim_end_sec);
  return e;
}
function parseNum(v: any): number | undefined {
  if (v === "" || v === null || v === undefined) return undefined;
  const n = typeof v === "number" ? v : parseFloat(String(v));
  return Number.isFinite(n) ? n : undefined;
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
  // Create-form overrides (3 · Hook & framing)
  const [hookTitle, setHookTitle] = useState("");
  const [hookUntilSec, setHookUntilSec] = useState("");
  const [aspect, setAspect] = useState("9:16");
  const [durationSeconds, setDurationSeconds] = useState("");
  const [trimStart, setTrimStart] = useState("");
  const [trimEnd, setTrimEnd] = useState("");
  // Spec editor (synced from spec below)
  const [editor, setEditor] = useState<any>(() => emptyEditor());
  const [busy, setBusy] = useState("");
  const [copied, setCopied] = useState(false);
  const [chatDraft, setChatDraft] = useState("");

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

  // Auto-refresh jobs list while any job is rendering (badges update).
  useEffect(() => {
    if (!jobs.some((j: any) => j.status === "rendering")) return;
    const iv = setInterval(() => { refreshJobs(); }, 3000);
    return () => clearInterval(iv);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [jobs]);

  // Sync spec editor from spec when job/spec changes.
  useEffect(() => {
    if (spec) setEditor(specToEditor(spec));
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [job?.id, job?.spec_json]);

  const toastSpecSource = (sd: any, specJob: any, latest?: any) => {
    const parsedSpec = parseJSON(latest?.spec_json) || parseJSON(latest?.spec) || (latest?.spec && typeof latest.spec === "object" ? latest.spec : null);
    const src = sd?.spec_source || sd?.source || specJob?.spec_source || latest?.spec_source || parsedSpec?.spec_source;
    if (src === "gemini") toast.success("Design spec ready (Gemini)");
    else if (src === "fallback") toast.success("Design spec ready (fallback template — prompt applied loosely; set a Gemini key for full control)");
    else if (src === "edited") toast.success("Design spec saved");
    else toast.success("Design spec ready");
    return src;
  };

  const buildCreateOverrides = (): any => {
    const o: any = {};
    if (hookTitle.trim()) o.hookTitle = hookTitle.trim();
    const hu = parseNum(hookUntilSec);
    if (hu !== undefined) o.hookUntilSec = hu;
    if (aspect) o.aspect = aspect;
    if (sourceMode === "describe") {
      const d = parseNum(durationSeconds);
      if (d !== undefined) o.durationSeconds = d;
    } else {
      const ts = parseNum(trimStart);
      const te = parseNum(trimEnd);
      if (ts !== undefined || te !== undefined) { o.trimStartSec = ts ?? null; o.trimEndSec = te ?? null; }
    }
    return o;
  };

  const postSpec = async (id: string, body: any) => {
    const sr = await fetch(`${API_BASE}/design/jobs/${id}/spec`, { method: "POST", headers: { "Content-Type": "application/json" }, body: JSON.stringify(body) });
    const sd = await sr.json().catch(() => ({}));
    if (!sr.ok) throw new Error(errMsg(sd, "Failed to generate design spec", sr.status));
    return { sd, specJob: unwrapJob(sd) };
  };

  const applySpecJob = async (id: string, specJob: any) => {
    if (specJob && (specJob.spec_json || specJob.spec || specJob.id)) setJob(specJob);
    else await refreshJob(id).catch(() => {});
    const latest = specJob?.spec_json || specJob?.spec ? specJob : await refreshJob(id).catch(() => specJob);
    return latest;
  };

  const buildEditorOverrides = (): any => {
    const o: any = {};
    o.hookTitle = String(editor.hookTitle ?? "");
    const hu = parseNum(editor.hookUntilSec);
    if (hu !== undefined) o.hookUntilSec = hu;
    o.captionStyle = editor.captionStyle || "pop";
    if (/^#[0-9a-fA-F]{6}$/.test(String(editor.accentColor || ""))) o.accentColor = editor.accentColor;
    if (/^#[0-9a-fA-F]{6}$/.test(String(editor.titleColor || ""))) o.titleColor = editor.titleColor;
    if (/^#[0-9a-fA-F]{6}$/.test(String(editor.backgroundColor || ""))) o.backgroundColor = editor.backgroundColor;
    o.lowerThird = editor.lowerThirdEnabled
      ? { name: String(editor.lowerThirdName || ""), role: String(editor.lowerThirdRole || ""), fromSec: parseNum(editor.lowerThirdFromSec) ?? 0, toSec: parseNum(editor.lowerThirdToSec) ?? 0 }
      : null;
    o.captions = o.captionStyle === "none" ? [] : (Array.isArray(editor.captions) ? editor.captions : []).map((c: any) => ({ text: String(c.text ?? ""), start: parseNum(c.start) ?? 0, end: parseNum(c.end) ?? 0 }));
    o.zoomSegments = (Array.isArray(editor.zoomSegments) ? editor.zoomSegments : []).map((z: any) => ({ fromSec: parseNum(z.fromSec) ?? 0, toSec: parseNum(z.toSec) ?? 0, scale: parseNum(z.scale) ?? 1 })).filter((z: any) => z.scale !== undefined);
    o.callouts = (Array.isArray(editor.callouts) ? editor.callouts : []).map((c: any) => {
      const item: any = { text: String(c.text ?? ""), fromSec: parseNum(c.fromSec) ?? 0, toSec: parseNum(c.toSec) ?? 0, x: (parseNum(c.xPct) ?? 0) / 100, y: (parseNum(c.yPct) ?? 0) / 100 };
      if (c.color) item.color = c.color;
      return item;
    });
    o.shakeSegments = (Array.isArray(editor.shakeSegments) ? editor.shakeSegments : []).map((z: any) => ({ fromSec: parseNum(z.fromSec) ?? 0, toSec: parseNum(z.toSec) ?? 0 }));
    o.trimStartSec = parseNum(editor.trimStartSec) ?? null;
    o.trimEndSec = parseNum(editor.trimEndSec) ?? null;
    return o;
  };

  const saveEditorEdits = async () => {
    if (!job?.id) return;
    setBusy("Saving spec edits…");
    try {
      const { sd, specJob } = await postSpec(job.id, { overrides: buildEditorOverrides(), ...(geminiKey() ? { gemini_key: geminiKey() } : {}) });
      const latest = await applySpecJob(job.id, specJob);
      toastSpecSource(sd, specJob, latest);
      refreshJobs();
    } catch (e: any) { toast.error(e.message || "Failed to save spec edits"); }
    finally { setBusy(""); }
  };

  const sendPlanChat = async () => {
    const msg = chatDraft.trim();
    if (!job?.id || !msg) return;
    setBusy("AI is revising the plan…");
    setChatDraft("");
    try {
      const r = await fetch(`${API_BASE}/design/jobs/${job.id}/plan-chat`, {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({ message: msg, ...(geminiKey() ? { gemini_key: geminiKey() } : {}) }),
      });
      const d = await r.json().catch(() => ({}));
      if (!r.ok) throw new Error(errMsg(d, "AI revision failed", r.status));
      await applySpecJob(job.id, unwrapJob(d));
      toast.success("Plan revised — check the spec below, then approve via stills/render");
      refreshJobs();
    } catch (e: any) {
      toast.error(e.message || "AI revision failed");
      setChatDraft(msg);
    }
    finally { setBusy(""); }
  };

  const regenerateSpec = async () => {
    if (!job?.id) return;
    setBusy("Regenerating spec…");
    try {
      const { sd, specJob } = await postSpec(job.id, { regenerate: true, ...(geminiKey() ? { gemini_key: geminiKey() } : {}) });
      const latest = await applySpecJob(job.id, specJob);
      toastSpecSource(sd, specJob, latest);
      refreshJobs();
    } catch (e: any) { toast.error(e.message || "Failed to regenerate spec"); }
    finally { setBusy(""); }
  };

  const generateDraftSpec = async () => {
    if (!job?.id) return;
    setBusy("Generating design spec…");
    try {
      const overrides = buildCreateOverrides();
      const body: any = { ...(geminiKey() ? { gemini_key: geminiKey() } : {}), ...(Object.keys(overrides).length ? { overrides } : {}) };
      const { sd, specJob } = await postSpec(job.id, body);
      const latest = await applySpecJob(job.id, specJob);
      toastSpecSource(sd, specJob, latest);
      refreshJobs();
    } catch (e: any) { toast.error(e.message || "Failed to generate design spec"); }
    finally { setBusy(""); }
  };

  const setEditorRow = (key: string, idx: number, field: string, value: any) => {
    setEditor((prev: any) => {
      const rows = Array.isArray(prev[key]) ? prev[key].map((r: any, i: number) => (i === idx ? { ...r, [field]: value } : r)) : [];
      return { ...prev, [key]: rows };
    });
  };
  const removeEditorRow = (key: string, idx: number) => {
    setEditor((prev: any) => ({ ...prev, [key]: (Array.isArray(prev[key]) ? prev[key] : []).filter((_: any, i: number) => i !== idx) }));
  };
  const addEditorRow = (key: string, row: any) => {
    setEditor((prev: any) => ({ ...prev, [key]: [...(Array.isArray(prev[key]) ? prev[key] : []), row] }));
  };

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
      const overrides = buildCreateOverrides();
      const specBody: any = { ...(geminiKey() ? { gemini_key: geminiKey() } : {}), ...(Object.keys(overrides).length ? { overrides } : {}) };
      const { sd, specJob } = await postSpec(id, specBody);
      const latest = await applySpecJob(id, specJob);
      toastSpecSource(sd, specJob, latest);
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

  const specSource = job?.spec_source || spec?.spec_source || null;
  const planChat: any[] = Array.isArray(job?.plan_chat) ? job.plan_chat : (parseJSON(job?.plan_chat) || []);
  const specWarnings: string[] = Array.isArray(spec?.warnings) ? spec.warnings.filter((w: any) => typeof w === "string" && w) : [];
  const editorDisabled = !!busy || isRendering;
  const miniLabel: CSSProperties = { display: "block", fontSize: "0.68rem", color: "#888", fontWeight: 700, marginBottom: "0.2rem" };
  const miniInput: CSSProperties = { fontSize: "0.75rem", padding: "0.3rem 0.4rem", width: "100%" };
  const rowBtn: CSSProperties = { display: "inline-flex", alignItems: "center", gap: "0.3rem", background: "transparent", border: "1px solid rgba(255,255,255,0.15)", borderRadius: "6px", padding: "0.25rem 0.5rem", color: "#ccc", cursor: "pointer", fontSize: "0.72rem", fontWeight: 700 };
  const specHook = spec?.hookTitle || spec?.hook_title || spec?.title || spec?.hook || spec?.headline || "";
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

      <div className="design-layout" style={{ display: "grid", gridTemplateColumns: "minmax(300px, 380px) 1fr", gap: "1.25rem", alignItems: "start" }}>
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
                <select className="input" value={sourceTaskId} onChange={(e) => { setSourceTaskId(e.target.value); setSourceClipId(""); }} style={selectStyle}>
                  <option value="">{sources.length ? "Pick a task…" : "No workspace tasks found"}</option>
                  {sources.map((s) => <option key={s.task_id} value={s.task_id}>{s.title || s.task_id}{s.source_type ? ` (${s.source_type})` : ""}</option>)}
                </select>
                <select className="input" value={sourceClipId} onChange={(e) => setSourceClipId(e.target.value)} disabled={!selectedSource} style={{ ...selectStyle, opacity: selectedSource ? 1 : 0.6 }}>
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
                No footage — uses your content description below; length set by Duration.
              </div>
            )}

            <label style={{ ...labelStyle, marginTop: "1rem" }}>2 · Design direction — effects prompt (applies to any footage)</label>
            <div style={{ fontSize: "0.74rem", color: "#888", marginBottom: "0.4rem" }}>Describe the hook, colours, captions effect, zooms, callouts… This guides the generated design spec for every source type.</div>
            <textarea className="input" rows={4} value={brief} onChange={(e) => setBrief(e.target.value)}
              placeholder={"e.g. 'Bold yellow hook: 3 mistakes that cost creators money, fast cuts, big word-by-word captions, red arrow pointing at the price, zoom into the product at 5s, callout “–50% today” top-right…'"}
              style={{ width: "100%", fontSize: "0.85rem" }} />

            <label style={{ ...labelStyle, marginTop: "1rem" }}>Caption style</label>
            <select className="input" value={captionStyle} onChange={(e) => setCaptionStyle(e.target.value)} style={selectStyle}>
              <option value="none">None — no captions</option>
              <option value="pop">Pop — big bold words pop in word-by-word</option>
              <option value="karaoke">Karaoke — words highlight as they're spoken</option>
              <option value="beast">Beast — huge uppercase, heavy outline, punchy pop</option>
              <option value="minimal">Minimal — small clean pill captions, low-key</option>
            </select>

            <label style={{ ...labelStyle, marginTop: "1rem" }}>3 · Hook &amp; framing</label>
            <div style={{ display: "flex", flexDirection: "column", gap: "0.6rem" }}>
              <input className="input" placeholder="Optional hook text" value={hookTitle} onChange={(e) => setHookTitle(e.target.value)} style={{ fontSize: "0.85rem" }} />
              <div>
                <label style={labelStyle}>Hook shows for (sec)</label>
                <input className="input" type="number" step="0.1" min="0" placeholder="3" value={hookUntilSec} onChange={(e) => setHookUntilSec(e.target.value)} style={{ fontSize: "0.85rem" }} />
              </div>
              <div>
                <label style={labelStyle}>Aspect</label>
                <select className="input" value={aspect} onChange={(e) => setAspect(e.target.value)} style={selectStyle}>
                  <option value="9:16">9:16 portrait</option>
                  <option value="1:1">1:1 square</option>
                  <option value="16:9">16:9 landscape</option>
                </select>
              </div>
              {sourceMode === "describe" ? (
                <div>
                  <label style={labelStyle}>Duration (sec)</label>
                  <input className="input" type="number" step="0.1" min="0" placeholder="30" value={durationSeconds} onChange={(e) => setDurationSeconds(e.target.value)} style={{ fontSize: "0.85rem" }} />
                </div>
              ) : (
                <>
                  <div className="design-grid-2" style={{ display: "grid", gridTemplateColumns: "1fr 1fr", gap: "0.5rem" }}>
                    <div>
                      <label style={labelStyle}>Trim start (s)</label>
                      <input className="input" type="number" step="0.1" min="0" placeholder="0" value={trimStart} onChange={(e) => setTrimStart(e.target.value)} style={{ fontSize: "0.85rem" }} />
                    </div>
                    <div>
                      <label style={labelStyle}>Trim end (s)</label>
                      <input className="input" type="number" step="0.1" min="0" placeholder="" value={trimEnd} onChange={(e) => setTrimEnd(e.target.value)} style={{ fontSize: "0.85rem" }} />
                    </div>
                  </div>
                  <div style={{ fontSize: "0.74rem", color: "#888" }}>Optional — cut a range out of the source</div>
                </>
              )}
            </div>

            <label style={{ ...labelStyle, marginTop: "1rem" }}>Output quality</label>
            <select className="input" value={quality} onChange={(e) => setQuality(e.target.value)} style={selectStyle}>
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
                {job.brief && <div className="brief-box" title={job.brief} style={{ fontSize: "0.82rem", color: "#ccc", marginTop: "0.6rem", whiteSpace: "pre-wrap" }}>{job.brief}</div>}
                {(job.error || job.error_message) && (
                  <div style={{ marginTop: "0.75rem", fontSize: "0.82rem", color: "#fca5a5", background: "rgba(239,68,68,0.08)", border: "1px solid rgba(239,68,68,0.4)", borderRadius: "8px", padding: "0.6rem 0.7rem", wordBreak: "break-word" }}>{job.error || job.error_message}</div>
                )}
              </div>

              {spec && (
                <div style={card}>
                  <label style={labelStyle}><Sparkles size={15} color="#22d3ee" /> Design spec{specSource ? <span style={{ marginLeft: "0.5rem", fontSize: "0.68rem", fontWeight: 900, padding: "0.15rem 0.55rem", borderRadius: "999px", background: "rgba(34,211,238,0.12)", border: "1px solid rgba(34,211,238,0.35)", color: "#22d3ee", textTransform: "uppercase" }}>{specSource}</span> : null}</label>
                  {specWarnings.length > 0 && (
                    <div style={{ marginBottom: "0.75rem", fontSize: "0.78rem", color: "#fbbf24", background: "rgba(251,191,36,0.08)", border: "1px solid rgba(251,191,36,0.35)", borderRadius: "8px", padding: "0.5rem 0.65rem" }}>
                      Ignored from prompt: {specWarnings.join(" · ")}
                    </div>
                  )}
                  <div style={{ marginBottom: "1rem", background: "#0b0b10", border: "1px solid rgba(34,211,238,0.25)", borderRadius: "10px", padding: "0.85rem 0.95rem" }}>
                    <label style={labelStyle}><MessageSquare size={15} color="#22d3ee" /> Plan with AI — chat to revise this spec</label>
                    <div style={{ fontSize: "0.75rem", color: "#888", marginBottom: "0.6rem", lineHeight: 1.5 }}>
                      Tell the AI what to change in plain language. It replies with its plan and updates the spec below (check it, then approve via preview stills → render, or keep revising). Delete the job anytime to cancel.
                    </div>
                    {planChat.length > 0 && (
                      <div style={{ display: "flex", flexDirection: "column", gap: "0.45rem", marginBottom: "0.7rem", maxHeight: "280px", overflowY: "auto" }}>
                        {planChat.map((m: any, i: number) => (
                          <div key={i} style={{
                            alignSelf: m.role === "user" ? "flex-end" : "flex-start",
                            maxWidth: "92%", padding: "0.5rem 0.7rem", borderRadius: "10px",
                            background: m.role === "user" ? "rgba(167,139,250,0.16)" : "rgba(255,255,255,0.05)",
                            border: `1px solid ${m.role === "user" ? "rgba(167,139,250,0.35)" : "rgba(255,255,255,0.1)"}`,
                            fontSize: "0.8rem", color: "#ddd", whiteSpace: "pre-wrap", lineHeight: 1.5,
                          }}>
                            <div style={{ fontSize: "0.65rem", fontWeight: 800, color: m.role === "user" ? "#a78bfa" : "#22d3ee", marginBottom: "0.2rem", textTransform: "uppercase" }}>{m.role === "user" ? "You" : "AI plan"}</div>
                            {String(m.text || "")}
                          </div>
                        ))}
                      </div>
                    )}
                    <textarea
                      className="input" rows={2} value={chatDraft}
                      onChange={(e) => setChatDraft(e.target.value)}
                      onKeyDown={(e) => { if (e.key === "Enter" && (e.metaKey || e.ctrlKey)) { e.preventDefault(); sendPlanChat(); } }}
                      disabled={!!busy || isRendering}
                      placeholder={'e.g. "Shorten the hook to 2 seconds, remove captions after 0:20, zoom in where he shows the price"'}
                      style={{ fontSize: "0.82rem", resize: "vertical" }}
                    />
                    <div style={{ display: "flex", alignItems: "center", gap: "0.6rem", marginTop: "0.55rem" }}>
                      <button type="button" className="btn btn-secondary btn-sm" onClick={sendPlanChat} disabled={!!busy || isRendering || !chatDraft.trim()} style={{ display: "inline-flex", alignItems: "center", gap: "0.4rem" }}>
                        <Send size={14} /> {busy === "AI is revising the plan…" ? "AI is thinking…" : "Send revision"}
                      </button>
                      <span style={{ fontSize: "0.7rem", color: "#666" }}>Ctrl/Cmd+Enter to send</span>
                    </div>
                  </div>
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

                  <div style={{ marginTop: "1.25rem", borderTop: "1px solid rgba(255,255,255,0.08)", paddingTop: "1rem" }}>
                    <label style={labelStyle}>Edit spec</label>
                    <div style={{ display: "flex", flexDirection: "column", gap: "0.75rem" }}>
                      <div className="design-grid-21" style={{ display: "grid", gridTemplateColumns: "2fr 1fr", gap: "0.5rem" }}>
                        <div>
                          <span style={miniLabel}>Hook title</span>
                          <input className="input" value={editor.hookTitle} onChange={(e) => setEditor((p: any) => ({ ...p, hookTitle: e.target.value }))} disabled={editorDisabled} style={miniInput} placeholder="Hook text" />
                        </div>
                        <div>
                          <span style={miniLabel}>Hook until (sec)</span>
                          <input className="input" type="number" step="0.1" min="0" value={editor.hookUntilSec} onChange={(e) => setEditor((p: any) => ({ ...p, hookUntilSec: e.target.value }))} disabled={editorDisabled} style={miniInput} placeholder="3" />
                        </div>
                      </div>

                      <div className="design-grid-2" style={{ display: "grid", gridTemplateColumns: "1fr 1fr", gap: "0.5rem" }}>
                        <div>
                          <span style={miniLabel}>Caption style</span>
                          <select className="input" value={editor.captionStyle} onChange={(e) => setEditor((p: any) => ({ ...p, captionStyle: e.target.value }))} disabled={editorDisabled} style={{ ...selectStyle, fontSize: "0.75rem", padding: "0.3rem 0.4rem" }}>
                            <option value="none">None — no captions</option>
                            <option value="pop">Pop</option>
                            <option value="karaoke">Karaoke</option>
                            <option value="beast">Beast — huge uppercase, heavy outline, punchy pop</option>
                            <option value="minimal">Minimal</option>
                          </select>
                        </div>
                        <div>
                          <span style={miniLabel}>Trim start / end (sec, source)</span>
                          <div style={{ display: "flex", gap: "0.35rem" }}>
                            <input className="input" type="number" step="0.1" min="0" value={editor.trimStartSec} onChange={(e) => setEditor((p: any) => ({ ...p, trimStartSec: e.target.value }))} disabled={editorDisabled} style={miniInput} placeholder="Start" />
                            <input className="input" type="number" step="0.1" min="0" value={editor.trimEndSec} onChange={(e) => setEditor((p: any) => ({ ...p, trimEndSec: e.target.value }))} disabled={editorDisabled} style={miniInput} placeholder="End" />
                          </div>
                        </div>
                      </div>

                      <div style={{ display: "grid", gridTemplateColumns: "repeat(3, 1fr)", gap: "0.5rem" }}>
                        {([["accentColor", "Accent"], ["titleColor", "Title"], ["backgroundColor", "Background"]] as const).map(([key, lbl]) => (
                          <div key={key}>
                            <span style={miniLabel}>{lbl}</span>
                            <div style={{ display: "flex", gap: "0.35rem", alignItems: "center" }}>
                              <input type="color" value={validColor(editor[key], "#ffffff")} onChange={(e) => setEditor((p: any) => ({ ...p, [key]: e.target.value }))} disabled={editorDisabled} style={{ width: "34px", height: "30px", padding: 0, border: "1px solid rgba(255,255,255,0.2)", borderRadius: "6px", background: "#0c0c0f", cursor: "pointer", flexShrink: 0 }} />
                              <input className="input" value={editor[key] ?? ""} onChange={(e) => setEditor((p: any) => ({ ...p, [key]: e.target.value }))} disabled={editorDisabled} style={miniInput} placeholder="#RRGGBB" />
                            </div>
                          </div>
                        ))}
                      </div>

                      <div>
                        <label style={{ display: "flex", alignItems: "center", gap: "0.4rem", fontSize: "0.78rem", color: "#ccc", fontWeight: 700, marginBottom: "0.4rem" }}>
                          <input type="checkbox" checked={!!editor.lowerThirdEnabled} onChange={(e) => setEditor((p: any) => ({ ...p, lowerThirdEnabled: e.target.checked }))} disabled={editorDisabled} /> Lower third
                        </label>
                        {editor.lowerThirdEnabled && (
                          <div style={{ display: "grid", gridTemplateColumns: "1fr 1fr 0.7fr 0.7fr", gap: "0.4rem" }}>
                            <input className="input" value={editor.lowerThirdName} onChange={(e) => setEditor((p: any) => ({ ...p, lowerThirdName: e.target.value }))} disabled={editorDisabled} style={miniInput} placeholder="Name" />
                            <input className="input" value={editor.lowerThirdRole} onChange={(e) => setEditor((p: any) => ({ ...p, lowerThirdRole: e.target.value }))} disabled={editorDisabled} style={miniInput} placeholder="Role" />
                            <input className="input" type="number" step="0.1" min="0" value={editor.lowerThirdFromSec} onChange={(e) => setEditor((p: any) => ({ ...p, lowerThirdFromSec: e.target.value }))} disabled={editorDisabled} style={miniInput} placeholder="From" />
                            <input className="input" type="number" step="0.1" min="0" value={editor.lowerThirdToSec} onChange={(e) => setEditor((p: any) => ({ ...p, lowerThirdToSec: e.target.value }))} disabled={editorDisabled} style={miniInput} placeholder="To" />
                          </div>
                        )}
                      </div>

                      <div>
                        <div style={{ display: "flex", alignItems: "center", justifyContent: "space-between", marginBottom: "0.35rem" }}>
                          <span style={miniLabel}>Captions{editor.captionStyle === "none" ? " — none selected, captions disabled" : ""}</span>
                          <button type="button" style={rowBtn} disabled={editorDisabled || editor.captionStyle === "none"} onClick={() => addEditorRow("captions", { text: "", start: "", end: "" })}><Plus size={12} /> Add caption</button>
                        </div>
                        {(editor.captions || []).map((c: any, i: number) => (
                          <div key={i} style={{ display: "flex", gap: "0.35rem", marginBottom: "0.3rem" }}>
                            <input className="input" value={c.text} onChange={(e) => setEditorRow("captions", i, "text", e.target.value)} disabled={editorDisabled || editor.captionStyle === "none"} style={{ ...miniInput, flex: 2 }} placeholder="Caption text" />
                            <input className="input" type="number" step="0.1" min="0" value={c.start} onChange={(e) => setEditorRow("captions", i, "start", e.target.value)} disabled={editorDisabled || editor.captionStyle === "none"} style={{ ...miniInput, flex: 1 }} placeholder="Start" />
                            <input className="input" type="number" step="0.1" min="0" value={c.end} onChange={(e) => setEditorRow("captions", i, "end", e.target.value)} disabled={editorDisabled || editor.captionStyle === "none"} style={{ ...miniInput, flex: 1 }} placeholder="End" />
                            <button type="button" style={rowBtn} disabled={editorDisabled} onClick={() => removeEditorRow("captions", i)} title="Remove caption"><Trash2 size={12} /></button>
                          </div>
                        ))}
                      </div>

                      <div>
                        <div style={{ display: "flex", alignItems: "center", justifyContent: "space-between", marginBottom: "0.35rem" }}>
                          <span style={miniLabel}>Zoom segments</span>
                          <button type="button" style={rowBtn} disabled={editorDisabled} onClick={() => addEditorRow("zoomSegments", { fromSec: "", toSec: "", scale: "1.3" })}><Plus size={12} /> Add zoom</button>
                        </div>
                        {(editor.zoomSegments || []).map((z: any, i: number) => (
                          <div key={i} style={{ display: "flex", gap: "0.35rem", marginBottom: "0.3rem" }}>
                            <input className="input" type="number" step="0.1" min="0" value={z.fromSec} onChange={(e) => setEditorRow("zoomSegments", i, "fromSec", e.target.value)} disabled={editorDisabled} style={miniInput} placeholder="From" />
                            <input className="input" type="number" step="0.1" min="0" value={z.toSec} onChange={(e) => setEditorRow("zoomSegments", i, "toSec", e.target.value)} disabled={editorDisabled} style={miniInput} placeholder="To" />
                            <input className="input" type="number" step="0.1" min="0" value={z.scale} onChange={(e) => setEditorRow("zoomSegments", i, "scale", e.target.value)} disabled={editorDisabled} style={miniInput} placeholder="Scale" />
                            <button type="button" style={rowBtn} disabled={editorDisabled} onClick={() => removeEditorRow("zoomSegments", i)} title="Remove zoom"><Trash2 size={12} /></button>
                          </div>
                        ))}
                      </div>

                      <div>
                        <div style={{ display: "flex", alignItems: "center", justifyContent: "space-between", marginBottom: "0.35rem" }}>
                          <span style={miniLabel}>Callouts (x/y in %)</span>
                          <button type="button" style={rowBtn} disabled={editorDisabled} onClick={() => addEditorRow("callouts", { text: "", fromSec: "", toSec: "", xPct: "50", yPct: "20", color: "" })}><Plus size={12} /> Add callout</button>
                        </div>
                        {(editor.callouts || []).map((c: any, i: number) => (
                          <div key={i} style={{ display: "flex", gap: "0.35rem", marginBottom: "0.3rem", flexWrap: "wrap" }}>
                            <input className="input" value={c.text} onChange={(e) => setEditorRow("callouts", i, "text", e.target.value)} disabled={editorDisabled} style={{ ...miniInput, flex: "2 1 140px" }} placeholder="Callout text" />
                            <input className="input" type="number" step="0.1" min="0" value={c.fromSec} onChange={(e) => setEditorRow("callouts", i, "fromSec", e.target.value)} disabled={editorDisabled} style={{ ...miniInput, flex: "1 1 60px" }} placeholder="From" />
                            <input className="input" type="number" step="0.1" min="0" value={c.toSec} onChange={(e) => setEditorRow("callouts", i, "toSec", e.target.value)} disabled={editorDisabled} style={{ ...miniInput, flex: "1 1 60px" }} placeholder="To" />
                            <input className="input" type="number" step="1" min="0" max="100" value={c.xPct} onChange={(e) => setEditorRow("callouts", i, "xPct", e.target.value)} disabled={editorDisabled} style={{ ...miniInput, flex: "1 1 55px" }} placeholder="X %" />
                            <input className="input" type="number" step="1" min="0" max="100" value={c.yPct} onChange={(e) => setEditorRow("callouts", i, "yPct", e.target.value)} disabled={editorDisabled} style={{ ...miniInput, flex: "1 1 55px" }} placeholder="Y %" />
                            <button type="button" style={rowBtn} disabled={editorDisabled} onClick={() => removeEditorRow("callouts", i)} title="Remove callout"><Trash2 size={12} /></button>
                          </div>
                        ))}
                      </div>

                      <div>
                        <div style={{ display: "flex", alignItems: "center", justifyContent: "space-between", marginBottom: "0.35rem" }}>
                          <span style={miniLabel}>Shake segments</span>
                          <button type="button" style={rowBtn} disabled={editorDisabled} onClick={() => addEditorRow("shakeSegments", { fromSec: "", toSec: "" })}><Plus size={12} /> Add shake</button>
                        </div>
                        {(editor.shakeSegments || []).map((z: any, i: number) => (
                          <div key={i} style={{ display: "flex", gap: "0.35rem", marginBottom: "0.3rem" }}>
                            <input className="input" type="number" step="0.1" min="0" value={z.fromSec} onChange={(e) => setEditorRow("shakeSegments", i, "fromSec", e.target.value)} disabled={editorDisabled} style={miniInput} placeholder="From" />
                            <input className="input" type="number" step="0.1" min="0" value={z.toSec} onChange={(e) => setEditorRow("shakeSegments", i, "toSec", e.target.value)} disabled={editorDisabled} style={miniInput} placeholder="To" />
                            <button type="button" style={rowBtn} disabled={editorDisabled} onClick={() => removeEditorRow("shakeSegments", i)} title="Remove shake"><Trash2 size={12} /></button>
                          </div>
                        ))}
                      </div>

                      <div style={{ display: "flex", gap: "0.5rem", flexWrap: "wrap" }}>
                        <button type="button" className="btn btn-primary btn-sm" onClick={saveEditorEdits} disabled={editorDisabled} style={{ background: "var(--accent)", color: "#000", fontWeight: 800 }}>Save edits</button>
                        <button type="button" className="btn btn-secondary btn-sm" onClick={regenerateSpec} disabled={editorDisabled} style={{ display: "inline-flex", alignItems: "center", gap: "0.4rem" }}><RefreshCw size={13} /> Regenerate spec from prompt</button>
                      </div>
                    </div>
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
                  <div style={{ fontSize: "0.85rem", color: "#ccc", marginBottom: "0.75rem" }}>This job has no spec yet — generate one now (any Hook &amp; framing values set in the create form will be applied).</div>
                  <button type="button" className="btn btn-primary" onClick={generateDraftSpec} disabled={!!busy || isRendering} style={{ background: "var(--accent)", color: "#000", fontWeight: 800, display: "inline-flex", alignItems: "center", gap: "0.5rem" }}>
                    <Sparkles size={16} /> Generate design spec
                  </button>
                </div>
              )}
            </>
          )}
        </div>
      </div>
    </div>
  );
}
