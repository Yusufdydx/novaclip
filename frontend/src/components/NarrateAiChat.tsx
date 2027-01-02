import { useEffect, useRef, useState, type CSSProperties } from "react";
import { useNavigate } from "react-router-dom";
import { Sparkles, Upload, Send, Check, RefreshCw, Play, Zap, MessageSquareText } from "lucide-react";
import { toast } from "sonner";
import { api, API_BASE } from "../lib/api";

// Narrate AI — chat-first companion to the classic Direct tab (Direct UI is
// untouched). The wizard collects the same inputs as Direct (URL → sizes →
// layout/tracking → audio → script), creates the SAME Direct job, then the
// AI explains progress/errors in plain language and every fix waits for the
// user's tap. Works for brand-new jobs and for opening older Direct jobs.

type Msg = { role: "ai" | "you"; text: string };
type Fix = { title: string; detail: string; kind: string; instruction_index?: number | null };

const LAYOUTS: Array<[string, string]> = [
  ["single", "Single view"],
  ["auto_tb", "Auto Stacked (switches as needed)"],
  ["split_tb", "Stacked Top/Bottom"],
  ["split", "Split Screen"],
  ["auto", "Auto layout"],
];
const TRACKING: Array<[string, string, string]> = [
  ["colab", "Kaggle face tracking", "AI follows faces on Kaggle's GPU (key in Settings → Kaggle)"],
  ["ai", "AI Screenshot placement", "Gemini looks at frames and places the crop"],
  ["auto", "Auto (rotate L/C/R)", "Simple automatic left/center/right rotation"],
  ["center", "Center crop", "Always center"],
  ["left", "Left crop", "Bias left"],
  ["right", "Right crop", "Bias right"],
];
const ASPECTS = ["9:16", "1:1", "16:9", "4:3"];

function fmtSize(bytes?: number | null): string {
  if (!bytes || bytes <= 0) return "—";
  const u = ["B", "KB", "MB", "GB"];
  let i = 0; let n = bytes;
  while (n >= 1024 && i < u.length - 1) { n /= 1024; i++; }
  return `${n.toFixed(i === 0 ? 0 : 1)} ${u[i]}`;
}
function mmss(secs?: number): string {
  const s = Math.max(0, Math.round(secs || 0));
  return `${Math.floor(s / 60)}:${String(s % 60).padStart(2, "0")}`;
}
async function jfetch(url: string, init?: RequestInit): Promise<any> {
  const r = await fetch(url, init);
  const d = await r.json().catch(() => ({}));
  if (!r.ok) throw new Error(d.error || (typeof d.detail === "string" ? d.detail : "") || `Request failed (HTTP ${r.status})`);
  return d;
}

export default function NarrateAiChat({ jobId, onJobCreated }: { jobId: string | null; onJobCreated: (id: string) => void }) {
  const navigate = useNavigate();
  const [msgs, setMsgs] = useState<Msg[]>([
    { role: "ai", text: "Hi! I'm Narrate AI. Paste a YouTube link and I'll walk you through it step by step — or open any recent Direct job below/in the Direct tab and I'll explain its errors in plain language." },
  ]);
  const [draft, setDraft] = useState("");
  const [url, setUrl] = useState("");
  const [rows, setRows] = useState<any[] | null>(null);
  const [checking, setChecking] = useState(false);
  const [quality, setQuality] = useState("1080");
  const [layout, setLayout] = useState("single");
  const [tracking, setTracking] = useState("colab");
  const [aspect, setAspect] = useState("9:16");
  const [subtitles, setSubtitles] = useState(true);
  const [voRef, setVoRef] = useState("");
  const [voName, setVoName] = useState("");
  const [voBusy, setVoBusy] = useState(false);
  const [script, setScript] = useState("");
  const [starting, setStarting] = useState(false);

  const [plan, setPlan] = useState<any>(null);
  const [planErr, setPlanErr] = useState("");
  const [explaining, setExplaining] = useState(false);
  const [explanation, setExplanation] = useState("");
  const [fixes, setFixes] = useState<Fix[]>([]);
  const [kaggleBusy, setKaggleBusy] = useState(false);
  const [kaggleMsg, setKaggleMsg] = useState("");
  const [kaggleTracking, setKaggleTracking] = useState<any>(null);
  const [rendering, setRendering] = useState(false);
  const kaggleTimer = useRef<number | null>(null);
  const scrollRef = useRef<HTMLDivElement>(null);

  const say = (role: Msg["role"], text: string) => setMsgs((m) => [...m, { role, text }]);
  useEffect(() => { scrollRef.current?.scrollTo({ top: scrollRef.current.scrollHeight, behavior: "smooth" }); }, [msgs, explanation, kaggleMsg]);

  // ---- job plan polling (also loads OLD jobs when opened from Direct) ----
  useEffect(() => {
    if (!jobId) { setPlan(null); return; }
    let alive = true;
    setExplanation(""); setFixes([]); setKaggleMsg(""); setKaggleTracking(null);
    const load = async () => {
      try {
        const d = await jfetch(`${API_BASE}/narrate-direct/jobs/${jobId}/plan`);
        if (!alive) return;
        setPlan(d); setPlanErr("");
        if (!["ready", "needs_review", "needs_rerecord", "completed", "error", "failed"].includes(d.status) && !["completed", "error", "failed"].includes(d.task_status)) {
          timer = window.setTimeout(load, 3000);
        }
      } catch (e: any) {
        if (alive) { setPlanErr(e.message || "Couldn't load this job"); timer = window.setTimeout(load, 8000); }
      }
    };
    let timer = window.setTimeout(load, 0);
    return () => { alive = false; window.clearTimeout(timer); };
  }, [jobId]);

  // ---- wizard steps ----
  const checkSizes = async (link: string) => {
    setChecking(true);
    try {
      const d = await jfetch(`${API_BASE}/source/check`, { method: "POST", headers: { "Content-Type": "application/json" }, body: JSON.stringify({ url: link }) });
      setRows(d.rows || []);
      say("ai", `Found “${d.title || "your video"}” (${mmss(d.duration)}). Tap a size, or Skip and I'll use 1080p.`);
    } catch (e: any) {
      say("ai", `I couldn't check that link: ${e.message}. Double-check the URL and send it again.`);
    } finally { setChecking(false); }
  };

  const sendDraft = () => {
    const text = draft.trim();
    if (!text) return;
    setDraft("");
    say("you", text);
    if (!jobId && !url) {
      setUrl(text);
      checkSizes(text);
    } else if (!jobId) {
      say("ai", "I've got your link. Pick a size above (or Skip), choose the layout, then upload your narration recording.");
    } else {
      explain(text);
    }
  };

  const pickQuality = (h: number | null) => {
    const q = h ? String(h) : "1080";
    setQuality(q);
    say("ai", h ? `Locked in ${h}p. Now choose how the video should stack when someone is on screen.` : "No problem — I'll use 1080p. Now choose how the video should stack when someone is on screen.");
  };

  const onVoFile = async (file: File | null) => {
    if (!file) return;
    setVoBusy(true);
    try {
      const res = await api.uploadVideo(file);
      setVoRef(res.video_path); setVoName(file.name);
      say("ai", `Got your recording “${file.name}”. You can also paste the exact script you recorded from (optional — it only cleans up names/numbers in captions; your audio timing stays in charge). Then tap Start analysis.`);
      toast.success("Narration audio uploaded");
    } catch {
      say("ai", "That audio upload failed — please try uploading it again.");
    } finally { setVoBusy(false); }
  };

  const startJob = async () => {
    if (!url.trim()) { say("ai", "First paste a YouTube link above so I know which video to narrate."); return; }
    if (!voRef) { say("ai", "I still need your narration recording — upload it above first."); return; }
    setStarting(true);
    try {
      const d = await jfetch(`${API_BASE}/narrate-direct/jobs`, {
        method: "POST", headers: { "Content-Type": "application/json" },
        body: JSON.stringify({
          url: url.trim(), vo_ref: voRef, script_text: script || undefined,
          source_quality: quality, aspect_ratio: aspect, crop_position: tracking,
          layout, add_subtitles: subtitles, caption_template: "default",
          caption_pos_x: 0.5, caption_pos_y: 0.82,
          gemini_key: localStorage.getItem("novaclip_gemini_key") || "",
          deepgram_key: localStorage.getItem("novaclip_deepgram_key") || "",
          branding: { enabled: false },
        }),
      });
      say("ai", "Analysis started. I'll show the transcripts and explain anything that needs fixing — in plain language, and I'll always ask before applying fixes or rendering.");
      onJobCreated(d.task_id);
    } catch (e: any) {
      say("ai", `Starting failed: ${e.message}`);
    } finally { setStarting(false); }
  };

  // ---- plain-language error explanation (all errors, old jobs included) ----
  const explain = async (question?: string) => {
    if (!jobId) return;
    setExplaining(true);
    try {
      const d = await jfetch(`${API_BASE}/narrate-direct/jobs/${jobId}/agent/explain`, {
        method: "POST", headers: { "Content-Type": "application/json" },
        body: JSON.stringify({ question: question || undefined }),
      });
      setExplanation(d.explanation || "");
      setFixes(Array.isArray(d.fixes) ? d.fixes : []);
      if (d.explanation) say("ai", d.explanation);
    } catch (e: any) {
      say("ai", `I tried to look into this job's errors but hit a problem: ${e.message}. The raw error is still shown in the Direct tab.`);
    } finally { setExplaining(false); }
  };

  const applyFix = async (f: Fix) => {
    if (!jobId) return;
    try {
      if (f.kind === "retry_plan") {
        await jfetch(`${API_BASE}/narrate-direct/jobs/${jobId}/plan`, { method: "POST" });
        say("ai", "Re-running the analysis now. I'll update you here as it goes.");
      } else if (f.kind === "kaggle_track") {
        startKaggle();
      } else if (f.kind === "render") {
        doRender();
      } else {
        say("ai", f.detail);
      }
    } catch (e: any) {
      say("ai", `That fix didn't go through: ${e.message}`);
    }
  };

  // ---- Kaggle face tracking ----
  const startKaggle = async () => {
    if (!jobId || kaggleBusy) return;
    setKaggleBusy(true); setKaggleTracking(null);
    setKaggleMsg("Sending the job to Kaggle…");
    try {
      const d = await jfetch(`${API_BASE}/narrate-direct/jobs/${jobId}/kaggle-track`, {
        method: "POST", headers: { "Content-Type": "application/json" },
        body: JSON.stringify({ layout }),
      });
      setKaggleMsg(d.message || "Kaggle is on it.");
      pollKaggle();
    } catch (e: any) {
      setKaggleMsg(e.message);
      setKaggleBusy(false);
    }
  };
  const pollKaggle = () => {
    if (!jobId) return;
    if (kaggleTimer.current) window.clearTimeout(kaggleTimer.current);
    const tick = async () => {
      try {
        const d = await jfetch(`${API_BASE}/narrate-direct/jobs/${jobId}/kaggle-track/status`);
        setKaggleMsg(d.message || "");
        if (d.state === "complete") {
          setKaggleTracking(d.tracking || null);
          setKaggleBusy(false);
          return;
        }
        if (d.state === "error" || d.state === "none") { setKaggleBusy(false); return; }
        kaggleTimer.current = window.setTimeout(tick, 12000);
      } catch (e: any) {
        setKaggleMsg(`Still waiting on Kaggle… (${e.message})`);
        kaggleTimer.current = window.setTimeout(tick, 15000);
      }
    };
    kaggleTimer.current = window.setTimeout(tick, 5000);
  };
  useEffect(() => () => { if (kaggleTimer.current) window.clearTimeout(kaggleTimer.current); }, []);

  const applyKaggleTracking = async () => {
    if (!jobId || !plan?.edl || !kaggleTracking) return;
    const segs = kaggleTracking.segments || {};
    const edl = JSON.parse(JSON.stringify(plan.edl));
    let narrOrd = 0;
    for (const x of edl.segments || []) {
      if (x.type === "evidence") {
        const t = segs[`evidence-${x.instruction_index + 1}`];
        if (t?.frames) { x.tracking_rects = t.frames; x.tracking_pending = false; x.crop_source = "kaggle"; }
      } else if (x.type === "narration") {
        narrOrd += 1;
        const t = segs[`narration-${narrOrd}`];
        if (t?.frames) { x.tracking_rects = t.frames; x.tracking_pending = false; x.crop_source = "kaggle"; }
      }
    }
    try {
      await jfetch(`${API_BASE}/narrate-direct/jobs/${jobId}/edl`, {
        method: "PATCH", headers: { "Content-Type": "application/json" }, body: JSON.stringify({ edl }),
      });
      toast.success("Kaggle tracking attached to this job");
      say("ai", "Kaggle's face tracking is attached. You can review the edit plan in the Direct tab, or render right from here when you're happy.");
      setKaggleTracking(null); setKaggleMsg("");
    } catch (e: any) {
      toast.error(e.message || "Couldn't save tracking");
    }
  };

  const doRender = async () => {
    if (!jobId || rendering) return;
    setRendering(true);
    try {
      if (plan?.edl) {
        await jfetch(`${API_BASE}/narrate-direct/jobs/${jobId}/edl`, {
          method: "PATCH", headers: { "Content-Type": "application/json" }, body: JSON.stringify({ edl: plan.edl }),
        });
      }
      await jfetch(`${API_BASE}/narrate-direct/jobs/${jobId}/render`, { method: "POST" });
      toast.success("Rendering your Direct video!");
      navigate(`/task/${jobId}`);
    } catch (e: any) {
      say("ai", `Rendering was refused: ${e.message}. Tap “Explain what's wrong” and I'll walk you through the exact fix.`);
    } finally { setRendering(false); }
  };

  const retryPlan = async () => {
    if (!jobId) return;
    try {
      await jfetch(`${API_BASE}/narrate-direct/jobs/${jobId}/plan`, { method: "POST" });
      say("ai", "Re-running the analysis now.");
    } catch (e: any) { say("ai", `Retry failed: ${e.message}`); }
  };

  const voSentences: any[] = Array.isArray(plan?.vo_sentences) ? plan.vo_sentences : [];
  const srcSentences: any[] = Array.isArray(plan?.source_sentences) ? plan.source_sentences : [];
  const defects: any[] = Array.isArray(plan?.defects) ? plan.defects : [];
  const hasErrors = defects.length > 0 || !!plan?.provider_error || plan?.task_status === "error" || plan?.task_status === "failed";
  const canRender = jobId && plan && ["ready", "needs_review", "completed"].includes(plan.status);

  const chip = (active: boolean): CSSProperties => ({
    padding: "0.35rem 0.7rem", borderRadius: "999px", fontSize: "0.75rem", fontWeight: 700, cursor: "pointer",
    border: "1px solid rgba(255,255,255,0.15)", background: active ? "#22d3ee" : "#131318", color: active ? "#000" : "#ccc",
  });
  const transcriptCol = (title: string, rowsArr: any[], empty: string) => (
    <div style={{ flex: 1, minWidth: 0 }}>
      <div style={{ fontSize: "0.72rem", fontWeight: 700, color: "#22d3ee", marginBottom: "0.35rem" }}>{title}</div>
      <div style={{ maxHeight: 260, overflowY: "auto", background: "#0c0c10", border: "1px solid rgba(255,255,255,0.08)", borderRadius: "10px", padding: "0.6rem", fontSize: "0.75rem", color: "#bbb", lineHeight: 1.55 }}>
        {rowsArr.length ? rowsArr.map((s: any, i: number) => (
          <div key={i}><span style={{ color: "#666", marginRight: "0.4rem" }}>{mmss(s.start)}</span>{s.text}</div>
        )) : <div style={{ color: "#777" }}>{empty}</div>}
      </div>
    </div>
  );

  return (
    <div style={{ maxWidth: 980, margin: "0 auto" }}>
      <div ref={scrollRef} style={{ background: "#131318", border: "1px solid rgba(255,255,255,0.09)", borderRadius: "14px", padding: "1rem", maxHeight: 420, overflowY: "auto", display: "flex", flexDirection: "column", gap: "0.55rem" }}>
        {msgs.map((m, i) => (
          <div key={i} style={{ alignSelf: m.role === "you" ? "flex-end" : "flex-start", maxWidth: "82%", background: m.role === "you" ? "#164e63" : "#1c1c22", color: "#eee", borderRadius: m.role === "you" ? "14px 14px 4px 14px" : "14px 14px 14px 4px", padding: "0.55rem 0.8rem", fontSize: "0.83rem", lineHeight: 1.5, whiteSpace: "pre-wrap" }}>
            {m.role === "ai" && <Sparkles size={12} color="#22d3ee" style={{ marginRight: "0.35rem", verticalAlign: "-1px" }} />}
            {m.text}
          </div>
        ))}
        {checking && <div style={{ fontSize: "0.8rem", color: "#888" }}>Checking your link's sizes…</div>}
      </div>

      <div style={{ display: "flex", gap: "0.5rem", marginTop: "0.6rem" }}>
        <input className="input" style={{ flex: 1 }} placeholder={jobId ? "Ask me about this job… (or tap “Explain what's wrong”)" : "Paste a YouTube link to begin…"}
          value={draft} onChange={(e) => setDraft(e.target.value)}
          onKeyDown={(e) => { if (e.key === "Enter") sendDraft(); }} />
        <button type="button" className="btn btn-primary btn-sm" onClick={sendDraft}><Send size={14} /> Send</button>
      </div>

      {!jobId && (
        <>
          {rows && (
            <div style={{ marginTop: "0.9rem", background: "#131318", border: "1px solid rgba(255,255,255,0.09)", borderRadius: "12px", padding: "0.8rem" }}>
              <div style={{ fontSize: "0.8rem", fontWeight: 700, color: "#fff", marginBottom: "0.5rem" }}>1 · Pick a size (or skip)</div>
              <div style={{ display: "flex", flexWrap: "wrap", gap: "0.4rem" }}>
                {rows.filter((r: any) => [480, 720, 1080, 1440, 2160].includes(Number(r.height))).map((r: any, i: number) => (
                  <button key={i} type="button" style={chip(String(r.height) === quality)} onClick={() => pickQuality(Number(r.height))}>
                    {r.height}p{Number(r.height) === 1080 ? " · recommended" : ""} · {fmtSize(r.filesize)}{r.is_estimate ? " ~" : ""}
                  </button>
                ))}
                <button type="button" style={chip(false)} onClick={() => pickQuality(null)}>Skip — use 1080p</button>
              </div>
            </div>
          )}

          <div style={{ marginTop: "0.9rem", background: "#131318", border: "1px solid rgba(255,255,255,0.09)", borderRadius: "12px", padding: "0.8rem", display: "flex", flexDirection: "column", gap: "0.8rem" }}>
            <div>
              <div style={{ fontSize: "0.8rem", fontWeight: 700, color: "#fff", marginBottom: "0.4rem" }}>2 · How should the picture stack?</div>
              <div style={{ display: "flex", flexWrap: "wrap", gap: "0.4rem" }}>
                {LAYOUTS.map(([v, label]) => (
                  <button key={v} type="button" style={chip(layout === v)} onClick={() => { setLayout(v); say("ai", `Layout: ${label}.`); }}>{label}</button>
                ))}
              </div>
            </div>
            <div>
              <div style={{ fontSize: "0.8rem", fontWeight: 700, color: "#fff", marginBottom: "0.4rem" }}>3 · Face tracking / crop</div>
              <div style={{ display: "flex", flexWrap: "wrap", gap: "0.4rem" }}>
                {TRACKING.map(([v, label]) => (
                  <button key={v} type="button" style={chip(tracking === v)} onClick={() => setTracking(v)}>{label}</button>
                ))}
              </div>
              <div style={{ fontSize: "0.72rem", color: "#888", marginTop: "0.35rem" }}>{TRACKING.find(t => t[0] === tracking)?.[2]} · Aspect: {ASPECTS.map(a => (
                <button key={a} type="button" onClick={() => setAspect(a)} style={{ ...chip(aspect === a), padding: "0.15rem 0.5rem", marginLeft: "0.25rem" }}>{a}</button>
              ))} · <button type="button" onClick={() => setSubtitles(!subtitles)} style={{ ...chip(subtitles), padding: "0.15rem 0.5rem" }}>Subtitles {subtitles ? "on" : "off"}</button></div>
            </div>
            <div>
              <div style={{ fontSize: "0.8rem", fontWeight: 700, color: "#fff", marginBottom: "0.4rem" }}>4 · Your narration recording</div>
              <label className="btn btn-secondary btn-sm" style={{ display: "inline-flex", alignItems: "center", gap: "0.4rem", cursor: "pointer" }}>
                <Upload size={14} /> {voBusy ? "Uploading…" : voName ? `Replace audio (${voName})` : "Upload narration audio"}
                <input type="file" accept="audio/*,video/*" hidden onChange={(e) => onVoFile(e.target.files?.[0] || null)} />
              </label>
              <textarea className="input" rows={3} style={{ width: "100%", marginTop: "0.5rem" }}
                placeholder="Optional: paste the exact script you recorded from (cleans names/numbers in captions)…"
                value={script} onChange={(e) => setScript(e.target.value)} />
            </div>
            <button type="button" className="btn btn-primary btn-sm" disabled={starting} onClick={startJob} style={{ alignSelf: "flex-start", display: "inline-flex", alignItems: "center", gap: "0.4rem" }}>
              <Play size={14} /> {starting ? "Starting…" : "Start analysis"}
            </button>
            <div style={{ fontSize: "0.72rem", color: "#888" }}>Nothing renders automatically — after analysis I'll explain everything and wait for your approval.</div>
          </div>
        </>
      )}

      {jobId && (
        <div style={{ marginTop: "0.9rem", display: "flex", flexDirection: "column", gap: "0.9rem" }}>
          {planErr && <div style={{ color: "#f87171", fontSize: "0.82rem" }}>{planErr}</div>}
          {plan && (
            <>
              <div style={{ background: "#131318", border: "1px solid rgba(255,255,255,0.09)", borderRadius: "12px", padding: "0.8rem" }}>
                <div style={{ display: "flex", flexWrap: "wrap", alignItems: "center", gap: "0.6rem" }}>
                  <span style={{ fontSize: "0.82rem", fontWeight: 700, color: "#fff" }}>
                    {plan.task_status === "completed" ? "Finished ✅" : plan.status === "needs_rerecord" ? "Needs a re-record — I'll explain below" : plan.status === "needs_review" ? "Analyzed — please review (I'll explain any flags)" : plan.status === "ready" ? "Ready to render" : `${plan.progress_message || "Working…"} (${plan.progress || 0}%)`}
                  </span>
                  <span style={{ marginLeft: "auto", display: "flex", gap: "0.4rem", flexWrap: "wrap" }}>
                    <button type="button" className="btn btn-secondary btn-sm" disabled={explaining} onClick={() => explain()} style={{ display: "inline-flex", alignItems: "center", gap: "0.35rem" }}>
                      <MessageSquareText size={14} /> {explaining ? "Thinking…" : "Explain what's wrong"}
                    </button>
                    <button type="button" className="btn btn-secondary btn-sm" onClick={retryPlan} style={{ display: "inline-flex", alignItems: "center", gap: "0.35rem" }}>
                      <RefreshCw size={14} /> Re-run analysis
                    </button>
                    <button type="button" className="btn btn-secondary btn-sm" disabled={kaggleBusy} onClick={startKaggle} style={{ display: "inline-flex", alignItems: "center", gap: "0.35rem" }}>
                      <Zap size={14} /> {kaggleBusy ? "Kaggle running…" : "Run face tracking on Kaggle"}
                    </button>
                    <button type="button" className="btn btn-primary btn-sm" disabled={!canRender || rendering} onClick={doRender} style={{ display: "inline-flex", alignItems: "center", gap: "0.35rem" }}>
                      <Check size={14} /> {rendering ? "Rendering…" : "Approve & render"}
                    </button>
                  </span>
                </div>
                {kaggleMsg && <div style={{ fontSize: "0.78rem", color: "#aaa", marginTop: "0.5rem" }}>{kaggleMsg}</div>}
                {kaggleTracking && (
                  <button type="button" className="btn btn-primary btn-sm" onClick={applyKaggleTracking} style={{ marginTop: "0.5rem" }}>
                    <Check size={14} /> Apply tracking &amp; save
                  </button>
                )}
                {hasErrors && <div style={{ fontSize: "0.75rem", color: "#fbbf24", marginTop: "0.4rem" }}>This job has errors/flags ({defects.length} defect{defects.length === 1 ? "" : "s"}). Tap “Explain what's wrong” — or ask me anything below — and I'll tell you in plain language, including for jobs made before this tab existed.</div>}
              </div>

              {(voSentences.length > 0 || srcSentences.length > 0) && (
                <div style={{ background: "#131318", border: "1px solid rgba(255,255,255,0.09)", borderRadius: "12px", padding: "0.8rem" }}>
                  <div style={{ fontSize: "0.8rem", fontWeight: 700, color: "#fff", marginBottom: "0.5rem" }}>Transcripts</div>
                  <div style={{ display: "flex", gap: "0.8rem", flexWrap: "wrap" }}>
                    {transcriptCol("🎙️ Your narration (from your audio)", voSentences, "No narration transcript yet — it appears after analysis runs.")}
                    {transcriptCol("📺 Source video transcript", srcSentences, "No source transcript yet.")}
                  </div>
                </div>
              )}
            </>
          )}
        </div>
      )}
    </div>
  );
}
