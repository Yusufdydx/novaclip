import { useEffect, useMemo, useRef, useState } from "react";
import { useNavigate } from "react-router-dom";
import { Mic, Sparkles, Scissors, Upload, X, ChevronUp, ChevronDown, Check, RefreshCw, Search } from "lucide-react";
import { toast } from "sonner";
import { api, API_BASE } from "../lib/api";
import LibraryPicker, { type LibraryClip } from "../components/LibraryPicker";
import CropDragModal from "../components/CropDragModal";
import NarrateAiChat from "../components/NarrateAiChat";
import ElapsedTimer from "../components/ElapsedTimer";

const VOICES = [
  { id: "aura-2-orion-en", label: "Male English (default)" },
  { id: "aura-2-asteria-en", label: "Female English" },
  { id: "aura-2-athena-en", label: "Female English (Athena)" },
  { id: "aura-2-luna-en", label: "Female English (Luna)" },
  { id: "aura-2-stella-en", label: "Female English (Stella)" },
  { id: "aura-2-arcas-en", label: "Male English (Arcas)" },
  { id: "aura-2-perseus-en", label: "Male English (Perseus)" },
  { id: "aura-2-angus-en", label: "Male English (Angus)" },
  { id: "aura-2-orpheus-en", label: "Male English (Orpheus)" },
];

const card: React.CSSProperties = {
  background: "#0c0c0f", border: "1px solid rgba(255,255,255,0.08)",
  borderRadius: "20px", padding: "1.5rem", marginBottom: "1.5rem",
};
const labelStyle: React.CSSProperties = {
  display: "flex", alignItems: "center", gap: "0.4rem", fontSize: "0.82rem",
  color: "#aaa", fontWeight: 700, marginBottom: "0.4rem",
};

function estSeconds(text: string): number {
  const words = text.trim().split(/\s+/).filter(Boolean).length;
  return Math.round((words / 2.5) * 10) / 10;
}

type SourceCheckRow = { height?: number; width?: number; fps?: number; vcodec?: string; codec?: string; ext?: string; format_id?: string; filesize?: number | null; is_estimate?: boolean };
type SourceCheckResult = { title?: string; duration?: number; disk_free_bytes?: number; rows?: SourceCheckRow[] };
const ALLOWED_QUALITIES = [480, 720, 1080, 1440, 2160];
function fmtCheckSize(bytes?: number | null): string {
  if (!bytes || bytes <= 0) return "—";
  const u = ["B", "KB", "MB", "GB"];
  let i = 0; let n = bytes;
  while (n >= 1024 && i < u.length - 1) { n /= 1024; i++; }
  return `${n.toFixed(i === 0 ? 0 : 1)} ${u[i]}`;
}
function fmtCheckDuration(sec?: number): string {
  const t = Math.max(0, Math.round(sec || 0));
  return `${Math.floor(t / 3600)}:${String(Math.floor((t % 3600) / 60)).padStart(2, "0")}:${String(t % 60).padStart(2, "0")}`;
}
function SourceQualityChecker({ url, quality, onUse }: { url: string; quality: string; onUse: (height: number) => void }) {
  const [loading, setLoading] = useState(false);
  const [data, setData] = useState<SourceCheckResult | null>(null);
  const check = async () => {
    if (!url.trim()) { toast.error("Paste a YouTube link first"); return; }
    setLoading(true);
    try {
      const r = await fetch(`${API_BASE}/source/check`, { method: "POST", headers: { "Content-Type": "application/json" }, body: JSON.stringify({ url: url.trim() }) });
      const d = await r.json().catch(() => ({}));
      if (!r.ok) throw new Error(d.error || (typeof d.detail === "string" ? d.detail : "") || `Check failed (HTTP ${r.status})`);
      setData(d);
    } catch (e: any) {
      toast.error(e.message || "Check failed");
    } finally { setLoading(false); }
  };
  const useRow = (row: SourceCheckRow) => { const h = Number(row.height); if (ALLOWED_QUALITIES.includes(h)) onUse(h); };
  return (
    <>
      <button type="button" className="btn btn-secondary btn-sm" onClick={check} disabled={loading} style={{ display: "inline-flex", alignItems: "center", gap: "0.35rem", flexShrink: 0 }}>
        <Search size={13} /> {loading ? "Checking…" : "Check quality & size"}
      </button>
      {data && (
        <div style={{ flexBasis: "100%", width: "100%", background: "#131318", border: "1px solid rgba(255,255,255,0.08)", borderRadius: "10px", padding: "0.7rem 0.8rem" }}>
          <div style={{ fontSize: "0.82rem", color: "#fff", fontWeight: 700, overflow: "hidden", textOverflow: "ellipsis", whiteSpace: "nowrap" }}>{data.title || "Source"}</div>
          <div style={{ fontSize: "0.72rem", color: "#888", margin: "0.2rem 0 0.5rem" }}>Duration {fmtCheckDuration(data.duration)} · Disk free {fmtCheckSize(data.disk_free_bytes)}</div>
          <div style={{ overflowX: "auto" }}>
            <table style={{ width: "100%", borderCollapse: "collapse", fontSize: "0.78rem" }}>
              <thead><tr style={{ color: "#888", textAlign: "left" }}><th style={{ padding: "0.3rem 0.4rem", fontWeight: 700 }}>Quality</th><th style={{ padding: "0.3rem 0.4rem", fontWeight: 700 }}>Codec</th><th style={{ padding: "0.3rem 0.4rem", fontWeight: 700 }}>Size</th><th style={{ padding: "0.3rem 0.4rem" }} /></tr></thead>
              <tbody>
                {(data.rows || []).map((row, i) => {
                  const h = Number(row.height);
                  const allowed = ALLOWED_QUALITIES.includes(h);
                  const selected = String(row.height) === String(quality);
                  const bg = selected ? "rgba(34,211,238,0.12)" : "transparent";
                  return (
                    <tr key={i} onClick={() => useRow(row)} title={allowed ? "Use this quality" : "No matching quality option above"} style={{ cursor: allowed ? "pointer" : "default", background: bg, color: "#ddd", borderTop: "1px solid rgba(255,255,255,0.08)" }}
                      onMouseEnter={(e) => { e.currentTarget.style.background = selected ? bg : "rgba(255,255,255,0.06)"; }}
                      onMouseLeave={(e) => { e.currentTarget.style.background = bg; }}>
                      <td style={{ padding: "0.35rem 0.4rem" }}>{row.height ? `${row.height}p${row.width ? ` · ${row.width}×${row.height}` : ""}` : "—"}{selected ? " ✓" : ""}</td>
                      <td style={{ padding: "0.35rem 0.4rem", color: "#aaa" }}>{row.vcodec || row.codec || row.ext || "—"}</td>
                      <td style={{ padding: "0.35rem 0.4rem" }}>{row.filesize ? `${row.is_estimate ? "~" : ""}${fmtCheckSize(row.filesize)}` : "—"}</td>
                      <td style={{ padding: "0.35rem 0.4rem", textAlign: "right" }}>
                        <button type="button" className="btn btn-secondary btn-sm" disabled={!allowed} title={allowed ? "Use this quality" : "Only 480/720/1080/1440/2160p can be selected above"} onClick={(e) => { e.stopPropagation(); useRow(row); }} style={{ padding: "0.25rem 0.6rem", fontSize: "0.72rem" }}>Use</button>
                      </td>
                    </tr>
                  );
                })}
              </tbody>
            </table>
            {(data.rows || []).length === 0 && <div style={{ fontSize: "0.78rem", color: "#888", padding: "0.35rem 0" }}>No formats returned.</div>}
          </div>
        </div>
      )}
    </>
  );
}


type MomentChatMsg = { role: string; text: string; ts?: string; proposal?: any };

// Conversational fixer for ONE evidence moment: chat with the AI about why
// it picked (or missed) a moment, see its proposal, and Apply it — which
// re-runs ONLY this bracket's match with the approved span as authoritative
// correction. Thread is stored server-side per bracket (matches_json.chat).
function MomentChat({ jobId, instructionIndex, initialChat, sentences, planning, onApplied, defaultOpen }: {
  jobId: string | null;
  instructionIndex: number;
  initialChat?: MomentChatMsg[];
  sentences?: any[];
  planning?: boolean;
  onApplied?: () => void;
  defaultOpen?: boolean;
}) {
  const [open, setOpen] = useState(!!defaultOpen);
  const [messages, setMessages] = useState<MomentChatMsg[]>(initialChat || []);
  const [input, setInput] = useState("");
  const [busy, setBusy] = useState(false);
  const [applying, setApplying] = useState(false);
  const listRef = useRef<HTMLDivElement>(null);

  // Keep thread in sync when polling refreshes the plan (e.g. after Apply).
  const chatLen = (initialChat || []).length;
  useEffect(() => {
    setMessages((prev) => ((initialChat || []).length >= prev.length ? (initialChat || []) : prev));
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [chatLen]);
  useEffect(() => {
    if (open && listRef.current) listRef.current.scrollTop = listRef.current.scrollHeight;
  }, [messages, open, busy]);

  if (!jobId) return null;
  const sentenceTime = (idx: number) => {
    const s = (sentences || []).find((x: any) => x.index === idx);
    return typeof s?.start === "number" ? fmtMmSs(s.start) : null;
  };
  const lastProposalMsg = [...messages].reverse().find((m) => m.role === "assistant" && m.proposal && typeof m.proposal === "object");

  const send = async () => {
    const text = input.trim();
    if (!text || busy || planning) return;
    setInput("");
    setBusy(true);
    setMessages((prev) => [...prev, { role: "user", text }]);
    try {
      const r = await fetch(`${API_BASE}/narrate-direct/jobs/${jobId}/moments/${instructionIndex}/chat`, {
        method: "POST", headers: { "Content-Type": "application/json" }, body: JSON.stringify({ message: text }),
      });
      const d = await r.json().catch(() => ({}));
      if (!r.ok) throw new Error(d.error || `Chat failed (HTTP ${r.status})`);
      if (Array.isArray(d.chat)) setMessages(d.chat);
    } catch (e: any) {
      toast.error(e.message || "Chat failed");
      setMessages((prev) => prev.slice(0, -1));
      setInput(text);
    } finally { setBusy(false); }
  };

  const apply = async (proposal?: any) => {
    setApplying(true);
    try {
      const r = await fetch(`${API_BASE}/narrate-direct/jobs/${jobId}/moments/${instructionIndex}/apply-proposal`, {
        method: "POST", headers: { "Content-Type": "application/json" },
        body: JSON.stringify(proposal ? { proposal } : {}),
      });
      const d = await r.json().catch(() => ({}));
      if (!r.ok) throw new Error(d.error || `Apply failed (HTTP ${r.status})`);
      toast.success("Proposal applied — re-planning this moment only (matched moments are kept)");
      onApplied?.();
    } catch (e: any) {
      toast.error(e.message || "Apply failed");
    } finally { setApplying(false); }
  };

  const proposalCard = (pr: any) => {
    if (!pr || typeof pr !== "object") return null;
    const t0 = sentenceTime(pr.start_sentence);
    const t1 = sentenceTime(pr.end_sentence);
    return (
      <div style={{ marginTop: "0.45rem", background: "rgba(34,211,238,0.10)", border: "1px solid rgba(34,211,238,0.4)", borderRadius: "8px", padding: "0.55rem 0.65rem" }}>
        <div style={{ fontSize: "0.74rem", fontWeight: 800, color: "#22d3ee" }}>
          AI proposal: sentences {pr.start_sentence}–{pr.end_sentence}{t0 ? ` · ~${t0}–${t1 || t0}` : ""} · confidence {Math.round((pr.confidence ?? 0) * 100)}%
        </div>
        {pr.matched_text && <div style={{ fontSize: "0.76rem", color: "#ddd", marginTop: "0.25rem" }}>“{String(pr.matched_text).slice(0, 220)}”</div>}
        {pr.reasoning && <div style={{ fontSize: "0.72rem", color: "#9db3c8", marginTop: "0.25rem" }}>{String(pr.reasoning).slice(0, 300)}</div>}
        <button type="button" className="btn btn-sm btn-primary" disabled={applying || !!planning} onClick={() => void apply(pr)} style={{ marginTop: "0.45rem", background: "#22d3ee", color: "#000", fontWeight: 800 }}>
          {applying ? "Applying…" : "Apply this moment"}
        </button>
      </div>
    );
  };

  if (!open) {
    return (
      <button type="button" className="btn btn-ghost btn-sm" onClick={() => setOpen(true)} style={{ color: "#22d3ee", fontWeight: 700 }} data-testid={`moment-chat-open-${instructionIndex}`}>
        Chat with AI about this moment{messages.length ? ` (${messages.length})` : ""}
      </button>
    );
  }

  return (
    <div style={{ marginTop: "0.5rem", background: "#0c0c0f", border: "1px solid rgba(34,211,238,0.35)", borderRadius: "10px", padding: "0.65rem 0.7rem" }} data-testid={`moment-chat-${instructionIndex}`}>
      <div style={{ display: "flex", alignItems: "center", justifyContent: "space-between", gap: "0.5rem" }}>
        <span style={{ fontSize: "0.78rem", color: "#fff", fontWeight: 700 }}>Chat with the AI about this moment</span>
        <button type="button" className="btn btn-ghost btn-sm" onClick={() => setOpen(false)} style={{ color: "#888", fontSize: "0.72rem" }}>Hide</button>
      </div>
      <div style={{ fontSize: "0.72rem", color: "#888", marginTop: "0.2rem" }}>
        Tell it what you actually said / where the moment is (wording, approximate timestamp, what the current match gets wrong). It will reply and may propose a corrected span — Apply re-runs only this moment.
      </div>
      <div ref={listRef} style={{ marginTop: "0.55rem", display: "flex", flexDirection: "column", gap: "0.45rem", maxHeight: "280px", overflowY: "auto", paddingRight: "0.2rem" }}>
        {messages.length === 0 && <div style={{ fontSize: "0.76rem", color: "#777" }}>No messages yet — say what the right moment sounds like.</div>}
        {messages.map((m, i) => (
          <div key={i} style={{ alignSelf: m.role === "user" ? "flex-end" : "flex-start", maxWidth: "92%" }}>
            <div style={{
              background: m.role === "user" ? "rgba(34,211,238,0.18)" : "#16161c",
              border: `1px solid ${m.role === "user" ? "rgba(34,211,238,0.45)" : "rgba(255,255,255,0.12)"}`,
              borderRadius: "10px", padding: "0.5rem 0.65rem", fontSize: "0.78rem", color: "#e6e6e6", lineHeight: 1.45, whiteSpace: "pre-wrap",
            }}>
              <b style={{ color: m.role === "user" ? "#22d3ee" : "#fbbf24", fontSize: "0.68rem", display: "block", marginBottom: "0.15rem" }}>{m.role === "user" ? "You" : "AI"}</b>
              {m.text}
              {m.role === "assistant" && proposalCard(m.proposal)}
            </div>
          </div>
        ))}
        {busy && <div style={{ fontSize: "0.76rem", color: "#9db3c8" }}>AI is thinking…</div>}
      </div>
      {planning && <div style={{ fontSize: "0.74rem", color: "#fbbf24", marginTop: "0.45rem" }}>Planning is running — chat resumes when it finishes.</div>}
      <div style={{ display: "flex", gap: "0.45rem", marginTop: "0.55rem", alignItems: "flex-end" }}>
        <textarea
          className="input" rows={2} value={input}
          onChange={(e) => setInput(e.target.value)}
          onKeyDown={(e) => { if (e.key === "Enter" && !e.shiftKey) { e.preventDefault(); void send(); } }}
          placeholder="e.g. The right moment is at about 12:40 — he says joining alone is not enough. The current pick is the intro pricing bit."
          disabled={busy || !!planning}
          style={{ flex: 1, fontSize: "0.8rem" }}
          data-testid={`moment-chat-input-${instructionIndex}`}
        />
        <button type="button" className="btn btn-sm btn-primary" disabled={busy || !!planning || !input.trim()} onClick={() => void send()} style={{ background: "#22d3ee", color: "#000", fontWeight: 800 }} data-testid={`moment-chat-send-${instructionIndex}`}>
          {busy ? "Sending…" : "Send"}
        </button>
      </div>
      {lastProposalMsg && !planning && (
        <div style={{ marginTop: "0.45rem" }}>
          <button type="button" className="btn btn-ghost btn-sm" disabled={applying} onClick={() => void apply()} style={{ color: "#22d3ee", fontWeight: 700, fontSize: "0.74rem" }}>
            Apply latest AI proposal
          </button>
        </div>
      )}
    </div>
  );
}

function fmtMmSs(secs: number): string {
  const t = Math.max(0, Math.round(secs || 0));
  return `${Math.floor(t / 60)}:${String(t % 60).padStart(2, "0")}`;
}


const DEFECT_ACTION_LABELS: Record<string, string> = {
  waive_script_marker_mismatch: "Ignore the script marker mismatch — audio markers rule (script still cleans names/numbers)",
  drop_unclosed_tail: "Cut off the unclosed tail — the last instruction and anything after it are dropped from the video",
  close_at_eof: "Close the final instruction at end of audio — keep its moment; narration after it is dropped",
};
const WAIVABLE_ACTIONS: Record<string, string[]> = {
  SCRIPT_AUDIO_MARKER_MISMATCH: ["waive_script_marker_mismatch"],
  UNCLOSED_INTERVAL: ["drop_unclosed_tail", "close_at_eof"],
};

// Chat for a (non-moment) blocking defect or a provider error: the AI
// explains the error in plain English and may propose a concrete,
// server-validated resolution action; Apply executes exactly that action
// (waive / drop tail / close at EOF) and re-plans. No action is invented
// in the UI — the server decides what is waivable per defect code.
function DefectChat({ jobId, code, initialChat, waivedMode, planning, onApplied, defaultOpen }: {
  jobId: string | null;
  code: string;
  initialChat?: MomentChatMsg[];
  waivedMode?: string;
  planning?: boolean;
  onApplied?: () => void;
  defaultOpen?: boolean;
}) {
  const [open, setOpen] = useState(!!defaultOpen);
  const [messages, setMessages] = useState<MomentChatMsg[]>(initialChat || []);
  const [input, setInput] = useState("");
  const [busy, setBusy] = useState(false);
  const [applying, setApplying] = useState(false);
  const listRef = useRef<HTMLDivElement>(null);

  const chatLen = (initialChat || []).length;
  useEffect(() => {
    setMessages((prev) => ((initialChat || []).length >= prev.length ? (initialChat || []) : prev));
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [chatLen]);
  useEffect(() => {
    if (open && listRef.current) listRef.current.scrollTop = listRef.current.scrollHeight;
  }, [messages, open, busy]);

  if (!jobId) return null;
  const actions = WAIVABLE_ACTIONS[code] || [];
  const lastProposalMsg = [...messages].reverse().find((m) => m.role === "assistant" && m.proposal && typeof m.proposal === "object");

  const send = async () => {
    const text = input.trim();
    if (!text || busy || planning) return;
    setInput("");
    setBusy(true);
    setMessages((prev) => [...prev, { role: "user", text }]);
    try {
      const r = await fetch(`${API_BASE}/narrate-direct/jobs/${jobId}/defects/chat`, {
        method: "POST", headers: { "Content-Type": "application/json" }, body: JSON.stringify({ code, message: text }),
      });
      const d = await r.json().catch(() => ({}));
      if (!r.ok) throw new Error(d.error || `Chat failed (HTTP ${r.status})`);
      if (Array.isArray(d.chat)) setMessages(d.chat);
    } catch (e: any) {
      toast.error(e.message || "Chat failed");
      setMessages((prev) => prev.slice(0, -1));
      setInput(text);
    } finally { setBusy(false); }
  };

  const apply = async (action?: string) => {
    setApplying(true);
    try {
      const r = await fetch(`${API_BASE}/narrate-direct/jobs/${jobId}/defects/apply-resolution`, {
        method: "POST", headers: { "Content-Type": "application/json" }, body: JSON.stringify({ code, action }),
      });
      const d = await r.json().catch(() => ({}));
      if (!r.ok) throw new Error(d.error || `Apply failed (HTTP ${r.status})`);
      toast.success("Resolution applied — re-planning with it kept");
      onApplied?.();
    } catch (e: any) {
      toast.error(e.message || "Apply failed");
    } finally { setApplying(false); }
  };

  const actionButton = (action: string) => (
    <button key={action} type="button" className="btn btn-sm btn-primary" disabled={applying || !!planning} onClick={() => void apply(action)}
      style={{ background: "#22d3ee", color: "#000", fontWeight: 800, marginTop: "0.45rem", display: "block", width: "fit-content" }}>
      {applying ? "Applying…" : `Apply: ${DEFECT_ACTION_LABELS[action] || action}`}
    </button>
  );

  if (!open) {
    return (
      <button type="button" className="btn btn-ghost btn-sm" onClick={() => setOpen(true)} style={{ color: waivedMode ? "#4ade80" : "#22d3ee", fontWeight: 700, marginTop: "0.4rem" }} data-testid={`defect-chat-open-${code}`}>
        {waivedMode ? "Resolved ✓ — " : ""}Ask AI about this error{messages.length ? ` (${messages.length})` : ""}
      </button>
    );
  }

  return (
    <div style={{ marginTop: "0.5rem", background: "#0c0c0f", border: "1px solid rgba(34,211,238,0.35)", borderRadius: "10px", padding: "0.65rem 0.7rem" }} data-testid={`defect-chat-${code}`}>
      <div style={{ display: "flex", alignItems: "center", justifyContent: "space-between", gap: "0.5rem" }}>
        <span style={{ fontSize: "0.78rem", color: "#fff", fontWeight: 700 }}>Ask the AI about this error</span>
        <button type="button" className="btn btn-ghost btn-sm" onClick={() => setOpen(false)} style={{ color: "#888", fontSize: "0.72rem" }}>Hide</button>
      </div>
      {waivedMode && (
        <div style={{ fontSize: "0.74rem", color: "#4ade80", marginTop: "0.3rem" }}>
          Resolved ({waivedMode === "waive" ? "waived — audio markers rule" : waivedMode}) — re-planning keeps this.
        </div>
      )}
      <div style={{ fontSize: "0.72rem", color: "#888", marginTop: "0.2rem" }}>
        The AI explains the error and, when a safe fix exists, proposes it for you to apply. Nothing is changed until you click Apply.
      </div>
      <div ref={listRef} style={{ marginTop: "0.55rem", display: "flex", flexDirection: "column", gap: "0.45rem", maxHeight: "280px", overflowY: "auto", paddingRight: "0.2rem" }}>
        {messages.length === 0 && <div style={{ fontSize: "0.76rem", color: "#777" }}>No messages yet — ask what this error means or how to fix it safely.</div>}
        {messages.map((m, i) => (
          <div key={i} style={{ alignSelf: m.role === "user" ? "flex-end" : "flex-start", maxWidth: "92%" }}>
            <div style={{
              background: m.role === "user" ? "rgba(34,211,238,0.18)" : "#16161c",
              border: `1px solid ${m.role === "user" ? "rgba(34,211,238,0.45)" : "rgba(255,255,255,0.12)"}`,
              borderRadius: "10px", padding: "0.5rem 0.65rem", fontSize: "0.78rem", color: "#e6e6e6", lineHeight: 1.45, whiteSpace: "pre-wrap",
            }}>
              <b style={{ color: m.role === "user" ? "#22d3ee" : "#fbbf24", fontSize: "0.68rem", display: "block", marginBottom: "0.15rem" }}>{m.role === "user" ? "You" : "AI"}</b>
              {m.text}
              {m.role === "assistant" && m.proposal?.action && actionButton(String(m.proposal.action))}
            </div>
          </div>
        ))}
        {busy && <div style={{ fontSize: "0.76rem", color: "#9db3c8" }}>AI is thinking…</div>}
      </div>
      {planning && <div style={{ fontSize: "0.74rem", color: "#fbbf24", marginTop: "0.45rem" }}>Planning is running — chat resumes when it finishes.</div>}
      {!waivedMode && actions.length > 0 && !lastProposalMsg && !planning && (
        <div style={{ marginTop: "0.45rem" }}>
          <div style={{ fontSize: "0.72rem", color: "#888" }}>Or apply a safe resolution directly:</div>
          {actions.map(actionButton)}
        </div>
      )}
      {lastProposalMsg && !waivedMode && !planning && (
        <div style={{ marginTop: "0.2rem" }}>{actionButton(String((lastProposalMsg.proposal as any).action))}</div>
      )}
      <div style={{ display: "flex", gap: "0.45rem", marginTop: "0.55rem", alignItems: "flex-end" }}>
        <textarea
          className="input" rows={2} value={input}
          onChange={(e) => setInput(e.target.value)}
          onKeyDown={(e) => { if (e.key === "Enter" && !e.shiftKey) { e.preventDefault(); void send(); } }}
          placeholder="Ask about this error — e.g. can I just drop the last instruction? What do I lose if I waive this?"
          disabled={busy || !!planning}
          style={{ flex: 1, fontSize: "0.8rem" }}
          data-testid={`defect-chat-input-${code}`}
        />
        <button type="button" className="btn btn-sm btn-primary" disabled={busy || !!planning || !input.trim()} onClick={() => void send()} style={{ background: "#22d3ee", color: "#000", fontWeight: 800 }} data-testid={`defect-chat-send-${code}`}>
          {busy ? "Sending…" : "Send"}
        </button>
      </div>
    </div>
  );
}

export default function Narrate() {
  const navigate = useNavigate();
  const [clips, setClips] = useState<LibraryClip[]>([]);
  const [brief, setBrief] = useState("");
  const [intro, setIntro] = useState("");
  const [bridges, setBridges] = useState<Record<string, string>>({});
  const [outro, setOutro] = useState("");
  const [voiceMode, setVoiceMode] = useState<Record<string, "tts" | "upload">>({});
  const [voiceUploads, setVoiceUploads] = useState<Record<string, string>>({});
  const [defaultVoice, setDefaultVoice] = useState("aura-2-orion-en");
  const [maxSeconds, setMaxSeconds] = useState(12);
  const [cropPosition, setCropPosition] = useState("auto"); // existing mode: was hardcoded center
  const [aiBusy, setAiBusy] = useState(false);
  const [rendering, setRendering] = useState(false);
  const [title, setTitle] = useState("");

  const savedBranding = (() => {
    try { return JSON.parse(localStorage.getItem("novaclip_narrate_branding") || "{}"); } catch { return {}; }
  })();
  const [brandingEnabled, setBrandingEnabled] = useState(savedBranding.enabled !== false);
  const [channelName, setChannelName] = useState(savedBranding.channel_name || "");
  const [channelLink, setChannelLink] = useState(savedBranding.channel_link || "");
  const [website, setWebsite] = useState(savedBranding.website || "");
  const [ctaText, setCtaText] = useState(savedBranding.cta_text || "");
  const [watermarkRef, setWatermarkRef] = useState("");
  const [watermarkName, setWatermarkName] = useState("");
  const [watermarkPos, setWatermarkPos] = useState("top_right");

  // --- Direct mode ("clip clip clip") state ---
  const [mode, setMode] = useState<"existing" | "direct" | "direct-ai">("existing");
  const [dUrl, setDUrl] = useState("");
  const [dQuality, setDQuality] = useState("1080");
  const [dAspect, setDAspect] = useState("9:16");
  const [dCrop, setDCrop] = useState("colab");
  const [dLayout, setDLayout] = useState("single");
  const [dSubtitles, setDSubtitles] = useState(true);
  const [dVoRef, setDVoRef] = useState("");
  const [dVoName, setDVoName] = useState("");
  const [dVoBusy, setDVoBusy] = useState(false);
  const [dScript, setDScript] = useState("");
  const [dBranding, setDBranding] = useState(false); // CTA card: included, OFF by default (D12)
  const [dJobId, setDJobId] = useState("");
  const [dRecent, setDRecent] = useState<any[]>([]);
  const [dLoadError, setDLoadError] = useState("");
  const [dBusy, setDBusy] = useState("");
  const [dPlanning, setDPlanning] = useState(false);
  const [dPlanningSince, setDPlanningSince] = useState<number | null>(null);
  const dPlanningKeyRef = useRef("");
  const [dRunSeq, setDRunSeq] = useState(0);
  const [dPlan, setDPlan] = useState<any>(null);
  const [dDetailsJob, setDDetailsJob] = useState<any>(null); // job shown in the details popup (Open button)
  const [evEdits, setEvEdits] = useState<Record<number, { ss: number; es: number; crop: string; acked: boolean; keyframes?: { t: number; x_frac: number }[] }>>({});
  const [cropModalSeg, setCropModalSeg] = useState<number | null>(null);
  const [driveBusy, setDriveBusy] = useState<"" | "export" | "import">("");
  const [exportPop, setExportPop] = useState<any>(null); // {exportId, stage, pct, done, error, link}
  const [snippetCopied, setSnippetCopied] = useState(false);
  const COLAB_SNIPPET = `# NovaClip via Google Drive — paste into a NEW Colab cell and Run.
# (This replaces notebook cell 2: mount + find newest job + unzip.)
from google.colab import drive
drive.mount('/content/drive')

import os, glob, zipfile, json, shutil
base = "/content/drive/MyDrive/NovaClip/exports"
folders = [d for d in glob.glob(base + "/*") if os.path.isdir(d)]
if not folders:
    raise SystemExit("No exported job found in " + base + " — click 'Export to Google Drive' in NovaClip first.")
JOB_FOLDER = max(folders, key=os.path.getmtime)
zips = sorted(glob.glob(os.path.join(JOB_FOLDER, "bundle*.zip")), key=os.path.getmtime)
if not zips:
    raise SystemExit("No bundle.zip inside " + JOB_FOLDER)
os.makedirs("/content/bundle", exist_ok=True)
with zipfile.ZipFile(zips[-1]) as z:
    z.extractall("/content/bundle")
manifest = {"preset": "talking_head", "layout": "single", "frame_skip": 1, "speaker_aware": False, "label": "clip"}
for mp in glob.glob("/content/bundle/**/manifest.json", recursive=True):
    manifest.update(json.load(open(mp)))
    break
mp4s = glob.glob("/content/bundle/**/*.mp4", recursive=True)
segment = max(mp4s, key=os.path.getsize) if mp4s else None
print("Job folder:", JOB_FOLDER)
print("Bundle:", zips[-1], "| segments:", len(mp4s))
# NEXT: run notebook cell 3 (tracking), then cell 4 (saves tracking_multi.json
# back into JOB_FOLDER in Drive). Then in NovaClip: "Import tracking from Drive".`;
  const applyMultiTracking = (multi: any) => {
    const segs = multi.segments || {};
    setDPlan((p: any) => {
      if (!p) return p;
      let narrOrd = 0;
      const segments = p.edl.segments.map((x: any) => {
        if (x.type === "evidence") {
          const t = segs[`evidence-${x.instruction_index + 1}`];
          return t?.frames ? { ...x, tracking_rects: t.frames, tracking_pending: false } : x;
        }
        if (x.type === "narration") {
          narrOrd += 1;
          const t = segs[`narration-${narrOrd}`];
          return t?.frames ? { ...x, tracking_rects: t.frames, tracking_pending: false } : x;
        }
        return x;
      });
      return { ...p, edl: { ...p.edl, segments } };
    });
  };
  const startDriveExport = async () => {
    if (!dJobId || driveBusy) return;
    setDriveBusy("export");
    try {
      const r = await api.exportJobToDrive(dJobId);
      setExportPop({ exportId: r.export_id, stage: "generating", pct: 2, done: false, error: null, link: null });
    } catch (err: any) {
      toast.error(err.message || "Export failed to start");
      setDriveBusy("");
    }
  };
  const importFromDrive = async () => {
    if (!dJobId || driveBusy) return;
    setDriveBusy("import");
    try {
      const r = await api.importJobTrackingFromDrive(dJobId);
      applyMultiTracking(r.tracking);
      toast.success(`Imported ${r.file_name} from Drive — saved with Save edits & render`);
    } catch (err: any) {
      toast.error(err.message || "Drive import failed");
    } finally {
      setDriveBusy("");
    }
  };
  const copySnippet = async () => {
    try {
      await navigator.clipboard.writeText(COLAB_SNIPPET);
      setSnippetCopied(true);
      setTimeout(() => setSnippetCopied(false), 2500);
    } catch {
      toast.error("Copy failed — select the text manually");
    }
  };
  useEffect(() => {
    if (!exportPop?.exportId || exportPop.done || !dJobId) return;
    const iv = setInterval(async () => {
      try {
        const s = await api.getExportStatus(dJobId, exportPop.exportId);
        setExportPop((p: any) => (p ? { ...p, ...s } : p));
        if (s.done) {
          setDriveBusy("");
          if (s.error) toast.error(`Drive export failed: ${s.error}`);
          else toast.success("Exported to Google Drive — NovaClip/exports");
        }
      } catch (err: any) {
        setExportPop((p: any) => (p ? { ...p, done: true, error: err.message || "Lost export status (server restarted?)" } : p));
        setDriveBusy("");
      }
    }, 2000);
    return () => clearInterval(iv);
  }, [exportPop?.exportId, exportPop?.done, dJobId]);

  const moveClip = (idx: number, dir: -1 | 1) => {
    setClips((prev) => {
      const next = [...prev];
      const j = idx + dir;
      if (j < 0 || j >= next.length) return prev;
      [next[idx], next[j]] = [next[j], next[idx]];
      return next;
    });
  };

  const geminiKey = () => localStorage.getItem("novaclip_gemini_key") || "";

  const draftWithAI = async () => {
    if (clips.length === 0) { toast.error("Pick at least one existing clip first"); return; }
    setAiBusy(true);
    try {
      const r = await fetch(`${API_BASE}/narrate/draft`, {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({ brief, clips: clips.map((c) => ({ clip_id: c.clip_id })), gemini_key: geminiKey() }),
      });
      const d = await r.json();
      if (!r.ok) throw new Error(d.error || "AI draft failed");
      if (d.intro) setIntro(d.intro);
      if (d.outro) setOutro(d.outro);
      if (d.bridges) setBridges((prev) => ({ ...prev, ...d.bridges }));
      toast.success("Script drafted — review and edit before rendering");
    } catch (e: any) {
      toast.error(e.message || "AI draft failed");
    }
    setAiBusy(false);
  };

  const shortenWithAI = async () => {
    const rows: { key: string; text: string }[] = [];
    if (intro.trim()) rows.push({ key: "intro", text: intro });
    clips.forEach((c) => { if (bridges[c.clip_id]?.trim()) rows.push({ key: c.clip_id, text: bridges[c.clip_id] }); });
    if (outro.trim()) rows.push({ key: "outro", text: outro });
    if (rows.length === 0) { toast.error("Write some narration text first"); return; }
    setAiBusy(true);
    try {
      const r = await fetch(`${API_BASE}/narrate/shorten`, {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({ rows: rows.map((x) => ({ text: x.text })), max_seconds: maxSeconds, gemini_key: geminiKey() }),
      });
      const d = await r.json();
      if (!r.ok) throw new Error(d.error || "AI shorten failed");
      const out: string[] = d.rows || [];
      rows.forEach((row, i) => {
        if (!out[i]) return;
        if (row.key === "intro") setIntro(out[i]);
        else if (row.key === "outro") setOutro(out[i]);
        else setBridges((prev) => ({ ...prev, [row.key]: out[i] }));
      });
      toast.success("Script shortened to fit duration targets");
    } catch (e: any) {
      toast.error(e.message || "AI shorten failed");
    }
    setAiBusy(false);
  };

  const uploadVoice = async (key: string, file: File | null) => {
    if (!file) return;
    try {
      const res = await api.uploadVideo(file);
      setVoiceUploads((prev) => ({ ...prev, [key]: res.video_path }));
      setVoiceMode((prev) => ({ ...prev, [key]: "upload" }));
      toast.success("Recording attached");
    } catch {
      toast.error("Voice upload failed");
    }
  };

  const uploadWatermark = async (file: File | null) => {
    if (!file) return;
    try {
      const res = await api.uploadVideo(file);
      setWatermarkRef(res.video_path);
      setWatermarkName(file.name);
      toast.success("Watermark logo attached");
    } catch {
      toast.error("Watermark upload failed");
    }
  };

  const fmtDur = (s: number) => {
    const t = Math.max(0, Math.round(s));
    return `${Math.floor(t / 60)}:${String(t % 60).padStart(2, "0")}`;
  };

  const fetchDirectPlan = async (jobId: string) => {
    const r = await fetch(`${API_BASE}/narrate-direct/jobs/${jobId}/plan`);
    const d = await r.json();
    if (!r.ok) throw new Error(d.error || "Failed to load plan");
    setDPlan(d);
    return d;
  };

  // --- Persist the Direct job across reloads (URL ?job= + localStorage) ---
  const persistDirectJob = (id: string) => {
    try {
      const u = new URL(window.location.href);
      u.searchParams.set("job", id);
      window.history.replaceState({}, "", u.toString());
    } catch {}
  };
  const forgetDirectJob = () => {
    try {
      const u = new URL(window.location.href);
      u.searchParams.delete("job");
      window.history.replaceState({}, "", u.toString());
    } catch {}
    setDJobId(""); setDPlan(null); setDPlanning(false); setDLoadError("");
  };
  const refreshRecent = async () => {
    try {
      const r = await api.listTasks();
      setDRecent((r.tasks || []).filter((t: any) => t.source_type === "narrate-direct" || t.source_type === "narrate"));
    } catch {}
  };
  const openDirectJob = async (id: string) => {
    setMode("direct");
    persistDirectJob(id);
    setDJobId(id);
    setDLoadError("");
    setDPlanning(true);
    setDRunSeq((s) => s + 1);
    try {
      await fetchDirectPlan(id);
    } catch (e: any) {
      setDLoadError(e.message || "Failed to load your Direct job");
      setDPlanning(false);
      toast.error(e.message || "Failed to load Direct job");
    }
  };

  // Restore the Direct job from the URL (?job= survives reload; the job
  // itself lives in the DB — this is only a pointer, no job data stored here)
  useEffect(() => {
    try {
      const urlJob = new URLSearchParams(window.location.search).get("job");
      if (urlJob) {
        setMode("direct");
        setDJobId(urlJob);
      }
    } catch {}
    refreshRecent();
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  useEffect(() => {
    if (mode === "direct") {
      refreshRecent();
      const iv = setInterval(refreshRecent, 10000);
      return () => clearInterval(iv);
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [mode]);

  // Elapsed-timer anchor for the "Analyzing…" views: get_plan carries no
  // timestamps, so stamp when this run (job + dRunSeq) first enters an
  // analyzing state. dRunSeq bumps on create/open/retry, resetting the anchor.
  useEffect(() => {
    const analyzing =
      dPlanning ||
      (!!dJobId && !dPlan?.edl && !dPlan?.provider_error);
    if (!analyzing) return;
    const key = `${dJobId}:${dRunSeq}`;
    if (dPlanningKeyRef.current !== key) {
      dPlanningKeyRef.current = key;
      setDPlanningSince(Date.now());
    }
  }, [dPlanning, dJobId, dRunSeq, dPlan?.edl, dPlan?.provider_error]);

  // Poll plan while planning runs in the worker (stops at terminal/review states).
  // dRunSeq is bumped on every create/retry so polling RESTARTS for the new run
  // even when the job id is unchanged (the old bug: froze on the previous run).
  useEffect(() => {
    if (!dJobId || mode !== "direct") return;
    let stop = false;
    const tick = async () => {
      try {
        const d = await fetchDirectPlan(dJobId);
        const st = d.task_status || d.status;
        if (["ready", "needs_review", "needs_rerecord", "completed", "error", "failed", "cancelled"].includes(st)) { stop = true; setDPlanning(false); }
        else setDPlanning(true);
        setDLoadError("");
      } catch (e: any) { setDLoadError(e?.message || "Failed to load your Direct job — retrying…"); }
    };
    tick();
    const iv = setInterval(() => { if (!stop) tick(); else clearInterval(iv); }, 3000);
    return () => { stop = true; clearInterval(iv); };
  }, [dJobId, mode, dRunSeq]);

  // Initialize per-evidence edits whenever a fresh EDL version arrives
  useEffect(() => {
    const segs = dPlan?.edl?.segments;
    if (!Array.isArray(segs)) return;
    const init: Record<number, { ss: number; es: number; crop: string; acked: boolean; keyframes?: { t: number; x_frac: number }[] }> = {};
    segs.filter((s: any) => s.type === "evidence").forEach((s: any) => {
      init[s.instruction_index] = {
        ss: s.start_sentence ?? 0,
        es: s.end_sentence ?? 0,
        crop: s.crop || "center",
        acked: !!s.acked,
        keyframes: Array.isArray(s.crop_keyframes) && s.crop_keyframes.length ? s.crop_keyframes : undefined,
      };
    });
    setEvEdits(init);
  }, [dPlan?.edl_version, dPlan?.edl]);

  const uploadDirectVo = async (file: File | null) => {
    if (!file) return;
    setDVoBusy(true);
    try {
      const res = await api.uploadVideo(file);
      setDVoRef(res.video_path);
      setDVoName(file.name);
      toast.success("Narration audio uploaded");
    } catch {
      toast.error("Audio upload failed");
    }
    setDVoBusy(false);
  };

  const createDirectJob = async () => {
    if (!dUrl.trim()) { toast.error("Paste a YouTube link first"); return; }
    if (!dVoRef) { toast.error("Upload your narration recording first"); return; }
    setDBusy("Starting analysis…");
    try {
      const r = await fetch(`${API_BASE}/narrate-direct/jobs`, {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({
          url: dUrl.trim(),
          vo_ref: dVoRef,
          script_text: dScript || undefined,
          source_quality: dQuality,
          aspect_ratio: dAspect,
          crop_position: dCrop,
          layout: dLayout,
          add_subtitles: dSubtitles,
          caption_template: "default",
          caption_pos_x: 0.5,
          caption_pos_y: 0.82,
          gemini_key: localStorage.getItem("novaclip_gemini_key") || "",
          deepgram_key: localStorage.getItem("novaclip_deepgram_key") || "",
          branding: { enabled: dBranding, channel_name: channelName, channel_link: channelLink, website, cta_text: ctaText },
        }),
      });
      const d = await r.json();
      if (!r.ok) throw new Error(d.error || "Failed to create Direct job");
      setDJobId(d.task_id);
      persistDirectJob(d.task_id);
      setDLoadError("");
      refreshRecent();
      setDPlan(null);
      setDPlanning(true);
      setDRunSeq((s) => s + 1);
      toast.success("Direct job started — analyzing narration…");
    } catch (e: any) {
      toast.error(e.message || "Failed to start Direct job");
    }
    setDBusy("");
  };

  const saveDirectEdl = async (): Promise<boolean> => {
    if (!dJobId || !dPlan?.edl) return false;
    const sentences: any[] = Array.isArray(dPlan.source_sentences) ? dPlan.source_sentences : [];
    const edl = JSON.parse(JSON.stringify(dPlan.edl));
    let cursor = 0;
    for (const seg of edl.segments) {
      if (seg.type === "evidence") {
        const ed = evEdits[seg.instruction_index];
        if (ed) {
          let ss = Math.max(0, Math.min(ed.ss, sentences.length - 1));
          let es = Math.max(ss, Math.min(ed.es, sentences.length - 1));
          // whole sentences only, hard cap 20s (D5): trim end sentence down
          while (es > ss && sentences[es] && sentences[ss] && sentences[es].end - sentences[ss].start > 20) es -= 1;
          seg.start_sentence = ss;
          seg.end_sentence = es;
          if (sentences[ss] && sentences[es]) {
            seg.source_start = sentences[ss].start;
            seg.source_end = Math.min(sentences[es].end, sentences[ss].start + 20);
          }
          seg.crop = ed.crop;
          seg.acked = !!ed.acked;
          if (ed.keyframes && ed.keyframes.length) seg.crop_keyframes = ed.keyframes;
          else delete seg.crop_keyframes;
        }
        seg.final_start = cursor;
        cursor += Math.max(0, (seg.source_end ?? 0) - (seg.source_start ?? 0));
      } else if (seg.type === "narration") {
        seg.final_start = cursor;
        cursor += Math.max(0, (seg.vo_end ?? 0) - (seg.vo_start ?? 0));
      }
    }
    edl.estimated_duration = cursor;
    try {
      const r = await fetch(`${API_BASE}/narrate-direct/jobs/${dJobId}/edl`, {
        method: "PATCH",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({ edl }),
      });
      const d = await r.json();
      if (!r.ok) throw new Error(d.error || "Failed to save edit plan");
      await fetchDirectPlan(dJobId);
      return true;
    } catch (e: any) {
      toast.error(e.message || "Failed to save edit plan");
      return false;
    }
  };

  const renderDirect = async () => {
    if (!dJobId) return;
    setDBusy("Saving edit plan…");
    if (!(await saveDirectEdl())) { setDBusy(""); return; }
    setDBusy("Queuing render…");
    try {
      const r = await fetch(`${API_BASE}/narrate-direct/jobs/${dJobId}/render`, { method: "POST" });
      const d = await r.json();
      if (!r.ok) throw new Error(d.error || "Render refused");
      toast.success("Rendering your Direct video!");
      navigate(`/task/${dJobId}`);
    } catch (e: any) {
      toast.error(e.message || "Render refused");
      await fetchDirectPlan(dJobId).catch(() => {});
    }
    setDBusy("");
  };

  const retryDirectPlan = async () => {
    if (!dJobId) return;
    setDBusy("Re-queuing analysis…");
    setDPlanning(true);
    setDPlan((p: any) => (p ? { ...p, defects: [], provider_error: null, task_status: "processing", progress_message: "Re-queuing analysis…" } : p));
    try {
      const r = await fetch(`${API_BASE}/narrate-direct/jobs/${dJobId}/plan`, { method: "POST" });
      const d = await r.json();
      if (!r.ok) throw new Error(d.error || "Retry failed");
      toast.success("Analysis re-queued — resuming from checkpoints");
      setDRunSeq((s) => s + 1); // restart polling for this run
      await fetchDirectPlan(dJobId).catch(() => {});
    } catch (e: any) {
      toast.error(e.message || "Retry failed");
      setDPlanning(false);
    }
    setDBusy("");
  };

  const handleMomentApplied = () => {
    setDPlanning(true);
    setDPlan((p: any) => (p ? { ...p, provider_error: null, task_status: "processing", progress_message: "Re-planning this moment with the approved proposal…" } : p));
    setDRunSeq((s2: number) => s2 + 1);
    if (dJobId) fetchDirectPlan(dJobId).catch(() => {});
  };

  const totalEst = useMemo(() => {
    let t = estSeconds(intro) + estSeconds(outro);
    clips.forEach((c) => { t += c.duration + estSeconds(bridges[c.clip_id] || ""); });
    return Math.round(t);
  }, [intro, outro, bridges, clips]);

  const render = async () => {
    if (clips.length === 0) { toast.error("Pick at least one existing clip first"); return; }
    const entries: any[] = [];
    const narration = (slot: string, key: string, text: string, clipId?: string) => {
      const mode = voiceMode[key] || "tts";
      if (mode === "upload") {
        if (!voiceUploads[key]) return false;
        entries.push({ type: "narration", slot, text: text || undefined, voice_mode: "upload", audio_ref: voiceUploads[key], clip_id: clipId });
        return true;
      }
      if (!text.trim()) return false;
      entries.push({ type: "narration", slot, text: text.trim(), voice_mode: "tts", voice: defaultVoice, clip_id: clipId });
      return true;
    };
    narration("intro", "intro", intro, clips[0].clip_id);
    clips.forEach((c) => {
      narration("bridge", c.clip_id, bridges[c.clip_id] || "", c.clip_id);
      entries.push({ type: "clip", clip_id: c.clip_id });
    });
    narration("outro", "outro", outro, clips[clips.length - 1].clip_id);

    localStorage.setItem("novaclip_narrate_branding", JSON.stringify({
      enabled: brandingEnabled, channel_name: channelName, channel_link: channelLink, website, cta_text: ctaText,
    }));

    setRendering(true);
    try {
      const task = await api.createTask({
        url: "narrate://compilation",
        source_title: title.trim() || brief.trim().slice(0, 60) || "Narrated compilation",
        aspect_ratio: "9:16",
        crop_position: cropPosition,
        caption_pos_x: 0.5,
        caption_pos_y: 0.82,
        add_subtitles: true,
        caption_template: "default",
        stt_provider: "deepgram",
        llm_provider: "gemini-3.1-flash-lite",
        novaedit_payload: {
          entries,
          branding: { enabled: brandingEnabled, channel_name: channelName, channel_link: channelLink, website, cta_text: ctaText },
          watermark: watermarkRef ? { upload_ref: watermarkRef, position: watermarkPos, opacity: 0.8 } : {},
        },
      } as any);
      toast.success("Narrated compilation started!");
      navigate(`/task/${task.task_id}`);
    } catch (e: any) {
      toast.error(e.message || "Failed to start narration render");
    }
    setRendering(false);
  };

  const voiceRow = (rowKey: string) => (
    <div style={{ display: "flex", alignItems: "center", gap: "0.5rem", marginTop: "0.4rem", flexWrap: "wrap" }}>
      <select
        value={voiceMode[rowKey] || "tts"}
        onChange={(e) => setVoiceMode((p) => ({ ...p, [rowKey]: e.target.value as "tts" | "upload" }))}
        style={{ background: "#131318", color: "#fff", border: "1px solid rgba(255,255,255,0.15)", borderRadius: "8px", padding: "0.35rem 0.5rem", fontSize: "0.78rem" }}
      >
        <option value="tts">Computer voice (TTS)</option>
        <option value="upload">My recording</option>
      </select>
      {(voiceMode[rowKey] || "tts") === "upload" && (
        <label style={{ display: "inline-flex", alignItems: "center", gap: "0.35rem", fontSize: "0.78rem", color: "#22d3ee", cursor: "pointer", fontWeight: 700 }}>
          <Upload size={13} /> {voiceUploads[rowKey] ? "Recording attached ✓" : "Upload audio"}
          <input type="file" accept="audio/*,video/*" hidden onChange={(e) => uploadVoice(rowKey, e.target.files?.[0] || null)} />
        </label>
      )}
    </div>
  );

  return (
    <div style={{ maxWidth: "1100px", margin: "0 auto", padding: "1.5rem 1rem 3rem" }}>
      <div style={{ textAlign: "center", marginBottom: "2rem" }}>
        <div style={{ display: "inline-flex", alignItems: "center", gap: "0.5rem", background: "rgba(34,211,238,0.1)", border: "1px solid rgba(34,211,238,0.3)", padding: "0.4rem 1rem", borderRadius: "20px", color: "#22d3ee", fontSize: "0.78rem", fontWeight: 800, textTransform: "uppercase", letterSpacing: "0.08em", marginBottom: "1.2rem" }}>
          <Mic size={14} /> Narrate
        </div>
        <h1 style={{ fontSize: "clamp(1.8rem, 3.8vw, 3rem)", fontWeight: 900, lineHeight: 1.1, color: "#fff", marginBottom: "0.75rem" }}>
          Your Voice. Their Clips. <span style={{ color: "#22d3ee" }}>One Story.</span>
        </h1>
        <p style={{ fontSize: "1rem", color: "#a1a1aa", maxWidth: "700px", margin: "0 auto" }}>
          Pick finished clips from your jobs, write the narration, and NovaClip weaves your voice between the real moments — no frozen pictures, no overlapping audio.
        </p>
      </div>

      <div style={{ display: "flex", gap: "0.5rem", justifyContent: "center", marginBottom: "1.5rem", flexWrap: "wrap" }}>
        <button type="button" onClick={() => setMode("existing")} className="btn btn-sm" style={{ background: mode === "existing" ? "#22d3ee" : "#131318", color: mode === "existing" ? "#000" : "#ccc", border: "1px solid rgba(255,255,255,0.15)", fontWeight: 700 }}>From existing clips</button>
        <button type="button" onClick={() => setMode("direct")} className="btn btn-sm" style={{ background: mode === "direct" ? "#22d3ee" : "#131318", color: mode === "direct" ? "#000" : "#ccc", border: "1px solid rgba(255,255,255,0.15)", fontWeight: 700 }}>Direct — paste link + your voice</button>
        <button type="button" onClick={() => setMode("direct-ai")} className="btn btn-sm" style={{ background: mode === "direct-ai" ? "#22d3ee" : "#131318", color: mode === "direct-ai" ? "#000" : "#ccc", border: "1px solid rgba(255,255,255,0.15)", fontWeight: 700 }}>✨ Narrate AI — chat guided</button>
      </div>

      {mode === "direct-ai" && (
        <NarrateAiChat
          jobId={dJobId || null}
          onJobCreated={(id) => { persistDirectJob(id); setDJobId(id); setDLoadError(""); setDPlan(null); setDPlanning(true); setDRunSeq((s) => s + 1); refreshRecent(); }}
        />
      )}

      {mode === "existing" && (<>
      <div style={card}>
        <label style={labelStyle}><Scissors size={15} color="#22d3ee" /> 1 · Pick clips (from any job — Clipper, Studio, B-roll)</label>
        <LibraryPicker mode="multiple" value={clips.map((c) => c.clip_id)} onChange={(_ids, cs) => setClips(cs)} placeholder="Search clips by video title or hook…" />
        {clips.length > 0 && (
          <div style={{ display: "flex", flexDirection: "column", gap: "0.4rem", marginTop: "0.75rem" }}>
            {clips.map((c, i) => (
              <div key={c.clip_id} style={{ display: "flex", alignItems: "center", gap: "0.5rem", background: "#131318", border: "1px solid rgba(255,255,255,0.08)", borderRadius: "8px", padding: "0.45rem 0.6rem" }}>
                <span style={{ color: "#22d3ee", fontWeight: 800, fontSize: "0.78rem" }}>{i + 1}</span>
                <span style={{ flex: 1, fontSize: "0.8rem", color: "#fff", overflow: "hidden", textOverflow: "ellipsis", whiteSpace: "nowrap" }}>{c.hook_title || c.title}</span>
                <span style={{ fontSize: "0.72rem", color: "#888" }}>{Math.round(c.duration)}s</span>
                <button type="button" onClick={() => moveClip(i, -1)} style={{ background: "none", border: "none", color: "#aaa", cursor: "pointer", display: "flex" }}><ChevronUp size={15} /></button>
                <button type="button" onClick={() => moveClip(i, 1)} style={{ background: "none", border: "none", color: "#aaa", cursor: "pointer", display: "flex" }}><ChevronDown size={15} /></button>
                <button type="button" onClick={() => setClips((prev) => prev.filter((x) => x.clip_id !== c.clip_id))} style={{ background: "none", border: "none", color: "#ef4444", cursor: "pointer", display: "flex" }}><X size={15} /></button>
              </div>
            ))}
          </div>
        )}
      </div>

      <div style={card}>
        <label style={labelStyle}><Sparkles size={15} color="#22d3ee" /> 2 · Write the narration (AI can draft/shorten — you approve)</label>
        <textarea className="input" rows={3} value={brief} onChange={(e) => setBrief(e.target.value)} placeholder="Brief for AI draft + facts it must preserve, e.g. 'Emmanuel made over ₦1M in 30 days. CTA: visit answerz.com free sales prospecting course.'" style={{ width: "100%", marginBottom: "0.75rem", fontSize: "0.85rem" }} />
        <div style={{ display: "flex", gap: "0.5rem", flexWrap: "wrap", alignItems: "center", marginBottom: "1rem" }}>
          <button type="button" className="btn btn-secondary btn-sm" onClick={draftWithAI} disabled={aiBusy} style={{ display: "inline-flex", alignItems: "center", gap: "0.4rem" }}>
            <Sparkles size={14} /> Draft script with AI
          </button>
          <label style={{ fontSize: "0.78rem", color: "#aaa", fontWeight: 700 }}>Max seconds per line</label>
          <input type="number" min={4} max={60} value={maxSeconds} onChange={(e) => setMaxSeconds(Number(e.target.value) || 12)} style={{ width: "70px", background: "#131318", color: "#fff", border: "1px solid rgba(255,255,255,0.15)", borderRadius: "8px", padding: "0.35rem 0.5rem", fontSize: "0.82rem" }} />
          <button type="button" className="btn btn-secondary btn-sm" onClick={shortenWithAI} disabled={aiBusy}>AI shorten to fit</button>
          <label style={{ fontSize: "0.78rem", color: "#aaa", fontWeight: 700 }}>Crop</label>
          <select value={cropPosition} onChange={(e) => setCropPosition(e.target.value)} style={{ background: "#131318", color: "#fff", border: "1px solid rgba(255,255,255,0.15)", borderRadius: "8px", padding: "0.35rem 0.5rem", fontSize: "0.78rem", fontWeight: 700 }}>
            <option value="auto">Auto (rotate L/C/R)</option><option value="left">Left</option><option value="center">Center</option><option value="right">Right</option>
          </select>
          <label style={{ fontSize: "0.78rem", color: "#aaa", fontWeight: 700 }}>TTS voice</label>
          <select value={defaultVoice} onChange={(e) => setDefaultVoice(e.target.value)} style={{ background: "#131318", color: "#fff", border: "1px solid rgba(255,255,255,0.15)", borderRadius: "8px", padding: "0.35rem 0.5rem", fontSize: "0.82rem" }}>
            {VOICES.map((v) => <option key={v.id} value={v.id}>{v.label}</option>)}
          </select>
        </div>

        <label style={{ ...labelStyle, marginTop: "0.5rem" }}>Intro (before the first clip)</label>
        <textarea className="input" rows={2} value={intro} onChange={(e) => setIntro(e.target.value)} placeholder="Hook the viewer: who is this, what happened…" style={{ width: "100%", fontSize: "0.85rem" }} />
        {voiceRow("intro")}

        {clips.map((c, i) => (
          <div key={c.clip_id} style={{ marginTop: "1rem" }}>
            <label style={labelStyle}>Bridge before clip {i + 1}: {c.hook_title || c.title}</label>
            <textarea className="input" rows={2} value={bridges[c.clip_id] || ""} onChange={(e) => setBridges((p) => ({ ...p, [c.clip_id]: e.target.value }))} placeholder="Introduce this moment (leave empty to play clip directly)…" style={{ width: "100%", fontSize: "0.85rem" }} />
            {voiceRow(c.clip_id)}
          </div>
        ))}

        <div style={{ marginTop: "1rem" }}>
          <label style={labelStyle}>Outro (after the last clip)</label>
          <textarea className="input" rows={2} value={outro} onChange={(e) => setOutro(e.target.value)} placeholder="Wrap up + where to go next…" style={{ width: "100%", fontSize: "0.85rem" }} />
          {voiceRow("outro")}
        </div>
      </div>

      <div style={card}>
        <label style={{ ...labelStyle, cursor: "pointer" }}>
          <input type="checkbox" checked={brandingEnabled} onChange={(e) => setBrandingEnabled(e.target.checked)} style={{ accentColor: "var(--accent)" }} />
          3 · Outro branding card (saved default — uncheck to skip)
        </label>
        {brandingEnabled && (
          <div style={{ display: "grid", gridTemplateColumns: "1fr 1fr", gap: "0.75rem", marginTop: "0.75rem" }}>
            <input className="input" placeholder="Channel name" value={channelName} onChange={(e) => setChannelName(e.target.value)} />
            <input className="input" placeholder="Channel link (youtube.com/@…)" value={channelLink} onChange={(e) => setChannelLink(e.target.value)} />
            <input className="input" placeholder="Website (e.g. answerz.com)" value={website} onChange={(e) => setWebsite(e.target.value)} />
            <input className="input" placeholder="CTA line" value={ctaText} onChange={(e) => setCtaText(e.target.value)} />
          </div>
        )}
        <div style={{ marginTop: "1.25rem", paddingTop: "1.25rem", borderTop: "1px solid rgba(255,255,255,0.08)", display: "flex", alignItems: "center", gap: "0.6rem", flexWrap: "wrap" }}>
          <label style={{ fontSize: "0.82rem", color: "#aaa", fontWeight: 700 }}>Watermark logo (optional, like Clipper)</label>
          <label style={{ display: "inline-flex", alignItems: "center", gap: "0.35rem", fontSize: "0.78rem", color: "#22d3ee", cursor: "pointer", fontWeight: 700 }}>
            <Upload size={13} /> {watermarkName || "Upload logo"}
            <input type="file" accept="image/*" hidden onChange={(e) => uploadWatermark(e.target.files?.[0] || null)} />
          </label>
          {watermarkRef && (
            <select value={watermarkPos} onChange={(e) => setWatermarkPos(e.target.value)} style={{ background: "#131318", color: "#fff", border: "1px solid rgba(255,255,255,0.15)", borderRadius: "8px", padding: "0.35rem 0.5rem", fontSize: "0.78rem" }}>
              <option value="top_right">Top right</option>
              <option value="top_left">Top left</option>
              <option value="bottom_right">Bottom right</option>
              <option value="bottom_left">Bottom left</option>
            </select>
          )}
        </div>
      </div>

      <div style={card}>
        <label style={labelStyle}><Check size={15} color="#22d3ee" /> 4 · Preview timeline & render</label>
        <div style={{ display: "flex", flexDirection: "column", gap: "0.35rem", fontSize: "0.82rem", color: "#ccc" }}>
          {intro.trim() && <div>🎙️ Intro narration — ~{estSeconds(intro)}s</div>}
          {clips.map((c, i) => (
            <div key={c.clip_id}>
              {bridges[c.clip_id]?.trim() && <div>🎙️ Bridge {i + 1} — ~{estSeconds(bridges[c.clip_id])}s</div>}
              <div>🎬 Clip {i + 1}: {c.hook_title || c.title} — {Math.round(c.duration)}s</div>
            </div>
          ))}
          {outro.trim() && <div>🎙️ Outro narration — ~{estSeconds(outro)}s</div>}
          {brandingEnabled && !outro.trim() && <div>🪧 Outro branding card — 4s</div>}
          <div style={{ marginTop: "0.5rem", fontWeight: 800, color: "#fff" }}>Estimated total: ~{totalEst}s</div>
        </div>
        <input className="input" placeholder="Compilation title (optional)" value={title} onChange={(e) => setTitle(e.target.value)} style={{ width: "100%", marginTop: "1rem", fontSize: "0.85rem" }} />
        <button
          type="button"
          onClick={render}
          disabled={rendering}
          className="btn btn-primary"
          style={{ marginTop: "1rem", background: "var(--accent)", color: "#000", fontWeight: 800, display: "inline-flex", alignItems: "center", gap: "0.5rem" }}
        >
          <Mic size={16} /> {rendering ? "Starting…" : "Render narrated compilation"}
        </button>
      </div>
      </>)}

      {mode === "direct" && (
        <div>
          <div style={card}>
            <div style={{ display: "flex", alignItems: "center", justifyContent: "space-between", marginBottom: "0.6rem" }}>
              <label style={{ ...labelStyle, marginBottom: 0 }}>Recent Direct jobs <span style={{ color: "#888", fontWeight: 400 }}>(from your History — click to reopen)</span></label>
              <button type="button" className="btn btn-ghost btn-sm" onClick={() => refreshRecent()} style={{ display: "inline-flex", alignItems: "center", gap: "0.35rem" }}><RefreshCw size={13} /> Refresh</button>
            </div>
            {dRecent.length === 0 ? (
              <div style={{ fontSize: "0.82rem", color: "#888" }}>No Direct jobs yet — create one below and it will appear here (reload-safe).</div>
            ) : (
              <div style={{ display: "flex", flexDirection: "column", gap: "0.4rem" }}>
                {dRecent.map((t: any) => {
                  const failed = t.status === "error" || t.status === "failed";
                  const badgeBg = t.status === "completed" ? "#047857" : failed ? "#7f1d1d" : "#854d0e";
                  const timerFrozenAt = t.status === "completed" ? t.completed_at : failed ? (t.updated_at || t.completed_at || null) : null;
                  const showTimer = ["processing", "queued", "planning"].includes(t.status) || !!timerFrozenAt;
                  return (
                    <div key={t.id} style={{ display: "flex", alignItems: "center", gap: "0.6rem", background: t.id === dJobId ? "rgba(34,211,238,0.08)" : "#131318", border: `1px solid ${t.id === dJobId ? "rgba(34,211,238,0.4)" : "rgba(255,255,255,0.08)"}`, borderRadius: "8px", padding: "0.5rem 0.7rem" }}>
                      <div style={{ flex: 1, minWidth: 0 }}>
                        <div style={{ fontSize: "0.82rem", color: "#fff", fontWeight: 700, overflow: "hidden", textOverflow: "ellipsis", whiteSpace: "nowrap" }}>{t.source_title || t.source_url || t.id}</div>
                        <div style={{ fontSize: "0.72rem", color: failed ? "#f87171" : "#888" }}>{t.status}{t.progress > 0 && t.status !== "completed" ? ` ${t.progress}%` : ""}{t.progress_message ? ` — ${t.progress_message}` : ""}{failed && t.error_message ? ` — ${String(t.error_message).slice(0, 120)}` : ""}{showTimer && <ElapsedTimer from={t.created_at} frozenAt={timerFrozenAt} style={{ marginLeft: "0.4rem" }} />}</div>
                      </div>
                      <span style={{ fontSize: "0.68rem", fontWeight: 900, padding: "0.15rem 0.55rem", borderRadius: "999px", background: badgeBg, color: "#fff", textTransform: "uppercase", flexShrink: 0 }}>{t.status}</span>
                      <button type="button" className="btn btn-secondary btn-sm" onClick={() => { setDDetailsJob(t); openDirectJob(t.id); }} style={{ flexShrink: 0 }}>{t.id === dJobId ? "Open ✓" : "Open"}</button>
                    </div>
                  );
                })}
              </div>
            )}
          </div>

          {dJobId && !dPlan && !dLoadError && (
            <div style={{ ...card, display: "flex", alignItems: "center", gap: "0.75rem" }}>
              <span className="spinner" style={{ width: 20, height: 20, borderWidth: 3, flexShrink: 0 }} />
              <div style={{ fontSize: "0.85rem", color: "#ccc" }}>Opening your Direct job… <span style={{ color: "#888" }}>Reload-safe: this job is saved in the database and linked in the page URL (?job=).</span></div>
            </div>
          )}

          {dLoadError && (
            <div style={{ ...card, borderColor: "rgba(239,68,68,0.5)" }}>
              <label style={{ ...labelStyle, color: "#ef4444" }}>Couldn't load your Direct job</label>
              <div style={{ fontSize: "0.82rem", color: "#fca5a5", wordBreak: "break-word", marginBottom: "0.6rem" }}>{dLoadError}</div>
              <div style={{ display: "flex", gap: "0.5rem", flexWrap: "wrap" }}>
                <button type="button" className="btn btn-secondary btn-sm" onClick={() => openDirectJob(dJobId)}>Retry loading</button>
                <button type="button" className="btn btn-ghost btn-sm" onClick={forgetDirectJob}>Forget this job link</button>
                <button type="button" className="btn btn-ghost btn-sm" onClick={() => refreshRecent()}>Refresh recent jobs</button>
              </div>
              <div style={{ fontSize: "0.72rem", color: "#888", marginTop: "0.45rem" }}>Your job is safe in the database — pick it from “Recent Direct jobs” above if this link is stale.</div>
            </div>
          )}

          <div style={card}>
            <label style={labelStyle}><Mic size={15} color="#22d3ee" /> Direct · Paste a YouTube link, upload your voice — say “clip… clip… clip…” around each instruction</label>
            <p style={{ fontSize: "0.82rem", color: "#a1a1aa", marginBottom: "1rem" }}>
              Record your narration in one take. Wherever you say <b style={{ color: "#fff" }}>clip… clip… clip…</b>, everything until the next
              clip… clip… clip… is an instruction to the AI (e.g. “check where he says…”) — it is cut out of your audio and replaced by the exact
              source moment. Everything outside the markers is your narration. Speak the marker as three separated words.
            </p>
            <input className="input" placeholder="YouTube link — https://www.youtube.com/watch?v=…" value={dUrl} onChange={(e) => setDUrl(e.target.value)} style={{ width: "100%", fontSize: "0.85rem", marginBottom: "0.75rem" }} />
            <div style={{ display: "flex", gap: "0.6rem", flexWrap: "wrap", alignItems: "center", marginBottom: "0.75rem" }}>
              <label style={{ fontSize: "0.78rem", color: "#aaa", fontWeight: 700 }}>Source quality</label>
              <select value={dQuality} onChange={(e) => setDQuality(e.target.value)} style={{ background: "#131318", color: "#fff", border: "1px solid rgba(255,255,255,0.15)", borderRadius: "8px", padding: "0.35rem 0.5rem", fontSize: "0.82rem" }}>
                <option value="480">Up to 480p (smallest)</option>
                <option value="720">Up to 720p</option>
                <option value="1080">Up to 1080p (recommended)</option>
                <option value="1440">Up to 1440p</option>
                <option value="2160">Up to 2160p (4K)</option>
                <option value="best">Best available (largest)</option>
              </select>
              <SourceQualityChecker url={dUrl} quality={dQuality} onUse={(h) => setDQuality(String(h))} />
              <label style={{ fontSize: "0.78rem", color: "#aaa", fontWeight: 700 }}>Aspect</label>
              <select value={dAspect} onChange={(e) => { const v = e.target.value; if (v !== "9:16" && (dLayout === "split_tb" || dLayout === "auto_tb")) { setDLayout("single"); toast.error("Stacked is only available for 9:16 output"); } setDAspect(v); }} style={{ background: "#131318", color: "#fff", border: "1px solid rgba(255,255,255,0.15)", borderRadius: "8px", padding: "0.35rem 0.5rem", fontSize: "0.82rem" }}>
                <option value="9:16">9:16</option><option value="1:1">1:1</option><option value="16:9">16:9</option><option value="4:3">4:3</option>
              </select>
              <label style={{ fontSize: "0.78rem", color: "#aaa", fontWeight: 700 }}>Crop</label>
              <select value={dCrop} onChange={(e) => setDCrop(e.target.value)} style={{ background: "#131318", color: "#fff", border: "1px solid rgba(255,255,255,0.15)", borderRadius: "8px", padding: "0.35rem 0.5rem", fontSize: "0.82rem" }}>
                <option value="colab">AI Tracking (Colab)</option><option value="ai">AI Screenshot</option><option value="auto">Auto (rotate L/C/R)</option><option value="center">Center</option><option value="left">Left</option><option value="right">Right</option>
              </select>
              <label style={{ fontSize: "0.78rem", color: "#aaa", fontWeight: 700 }}>Layout</label>
              <select value={dLayout} onChange={(e) => { const v = e.target.value; if ((v === "split_tb" || v === "auto_tb") && dAspect !== "9:16") { toast.error("Stacked is only available for 9:16 output"); return; } setDLayout(v); }} style={{ background: "#131318", color: "#fff", border: "1px solid rgba(255,255,255,0.15)", borderRadius: "8px", padding: "0.35rem 0.5rem", fontSize: "0.82rem", opacity: dAspect !== "9:16" ? 0.75 : 1 }}>
                <option value="single">Single</option><option value="split_tb">Stacked Top/Bottom{dAspect !== "9:16" ? " (9:16 only)" : ""}</option><option value="auto_tb">Auto Stacked{dAspect !== "9:16" ? " (9:16 only)" : ""}</option><option value="split">Split Screen</option><option value="auto">Auto</option>
              </select>
              <label style={{ display: "inline-flex", alignItems: "center", gap: "0.35rem", fontSize: "0.78rem", color: "#aaa", fontWeight: 700, cursor: "pointer" }}>
                <input type="checkbox" checked={dSubtitles} onChange={(e) => setDSubtitles(e.target.checked)} style={{ accentColor: "var(--accent)" }} /> Burn subtitles (yours + source, merged)
              </label>
            </div>
            <label style={{ display: "inline-flex", alignItems: "center", gap: "0.35rem", fontSize: "0.82rem", color: "#22d3ee", cursor: "pointer", fontWeight: 700, marginBottom: "0.75rem" }}>
              <Upload size={14} /> {dVoBusy ? "Uploading…" : dVoRef ? `Recording attached ✓ ${dVoName}` : "Upload narration audio (one take)"}
              <input type="file" accept="audio/*,video/*" hidden onChange={(e) => uploadDirectVo(e.target.files?.[0] || null)} />
            </label>
            <label style={labelStyle}>Script you recorded from (optional — cleans names/numbers in AI matching + subtitles; audio timestamps always rule)</label>
            <textarea className="input" rows={4} value={dScript} onChange={(e) => setDScript(e.target.value)} placeholder="Paste the exact script you read from (including your clip… clip… clip… markers)…" style={{ width: "100%", fontSize: "0.85rem", marginBottom: "0.75rem" }} />
            <label style={{ ...labelStyle, cursor: "pointer" }}>
              <input type="checkbox" checked={dBranding} onChange={(e) => setDBranding(e.target.checked)} style={{ accentColor: "var(--accent)" }} />
              Outro branding card (off by default — uses the channel details from the other mode)
            </label>
            <button type="button" onClick={createDirectJob} disabled={!!dBusy} className="btn btn-primary" style={{ marginTop: "0.5rem", background: "var(--accent)", color: "#000", fontWeight: 800, display: "inline-flex", alignItems: "center", gap: "0.5rem" }}>
              <Sparkles size={16} /> {dBusy || "Analyze narration"}
            </button>
            {dBranding && <p style={{ fontSize: "0.75rem", color: "#888", marginTop: "0.5rem" }}>Branding details are saved from “From existing clips” mode.</p>}
          </div>

          {dPlanning && (
            <div style={{ ...card, display: "flex", alignItems: "center", gap: "0.75rem" }}>
              <div className="spinner" style={{ width: 22, height: 22, borderWidth: 3, flexShrink: 0 }} />
              <div style={{ fontSize: "0.85rem", color: "#ccc" }}>
                <b style={{ color: "#fff" }}>Analyzing…</b> {dPlan?.progress_message || "Working on your narration…"}
                {typeof dPlan?.progress === "number" && dPlan.progress > 0 ? ` (${dPlan.progress}%)` : ""} <ElapsedTimer from={dPlan?.created_at || dPlan?.started_at || dPlanningSince} />
                <div style={{ fontSize: "0.72rem", color: "#888", marginTop: "0.15rem" }}>Checkpoints are saved per stage — if the AI spikes, Retry resumes where it stopped instead of starting over.</div>
              </div>
            </div>
          )}

          {!dPlanning && dPlan?.provider_error && (
            <div style={{ ...card, borderColor: "rgba(239,68,68,0.5)" }}>
              <label style={{ ...labelStyle, color: "#ef4444" }}>AI / provider error — stage: {dPlan.provider_error.stage || "unknown"} (full text, uncut)</label>
              <pre style={{ whiteSpace: "pre-wrap", wordBreak: "break-word", fontSize: "0.75rem", color: "#fca5a5", maxHeight: "220px", overflow: "auto", margin: 0 }}>{String(dPlan.provider_error.error || "")}</pre>
              <div style={{ display: "flex", gap: "0.5rem", marginTop: "0.75rem", flexWrap: "wrap" }}>
                <button type="button" className="btn btn-secondary btn-sm" onClick={() => { navigator.clipboard?.writeText(String(dPlan.provider_error.error || "")); toast.success("Error copied"); }}>Copy error</button>
                <button type="button" className="btn btn-secondary btn-sm" onClick={retryDirectPlan} disabled={!!dBusy}>Retry analysis</button>
              </div>
              <DefectChat
                jobId={dJobId}
                code="PROVIDER_ERROR"
                initialChat={(Array.isArray(dPlan.defect_chat?.chats?.["PROVIDER_ERROR"]) ? dPlan.defect_chat.chats["PROVIDER_ERROR"] : undefined) || []}
                planning={!!dPlanning}
                onApplied={handleMomentApplied}
              />
            </div>
          )}

          {Array.isArray(dPlan?.defects) && dPlan.defects.length > 0 && (!dPlanning || dPlan.defects.some((d: any) => d.code === "MATCH_NOT_FOUND")) && (
            <div style={{ ...card, borderColor: dPlan.defects.some((d: any) => d.blocking) ? "rgba(239,68,68,0.5)" : "rgba(74,222,128,0.45)" }}>
              <label style={{ ...labelStyle, color: dPlan.defects.some((d: any) => d.blocking) ? "#ef4444" : "#4ade80" }}>{dPlan.defects.some((d: any) => d.blocking) ? `Fix your recording (${dPlan.defects.filter((d: any) => d.blocking).length} blocking)` : "Recording defects — resolved (0 blocking)"}</label>
              {dPlan.provider_error && <div style={{ fontSize: "0.75rem", color: "#fbbf24", marginBottom: "0.5rem" }}>Latest run failed above — defects below are from the previous run. The moment chat below still applies.</div>}
              {dPlanning && <div style={{ fontSize: "0.75rem", color: "#aaa", marginBottom: "0.5rem" }}>Re-planning — spinner follows the worker's live progress above.</div>}
              {dPlan.defects.map((d: any, i: number) => (
                <div key={i} style={{ background: "#131318", border: "1px solid rgba(255,255,255,0.08)", borderRadius: "8px", padding: "0.5rem 0.7rem", marginBottom: "0.4rem", fontSize: "0.8rem", color: "#ddd" }}>
                  <b style={{ color: d.blocking ? "#ef4444" : "#4ade80" }}>{d.code}{(!d.blocking || d.waived) && " ✓ Resolved"}</b> — {d.message}
                  {d.say_exactly && <div style={{ marginTop: "0.25rem", color: "#fbbf24" }}>Say exactly: “{d.say_exactly}” at that point, then re-upload / retry.</div>}
                  {d.code !== "MATCH_NOT_FOUND" && (
                    <DefectChat
                      jobId={dJobId}
                      code={String(d.code || "PROVIDER_ERROR")}
                      initialChat={(Array.isArray(dPlan.defect_chat?.chats?.[d.code]) ? dPlan.defect_chat.chats[d.code] : undefined) || []}
                      waivedMode={dPlan.defect_chat?.waived?.[d.code]}
                      planning={!!dPlanning}
                      onApplied={handleMomentApplied}
                    />
                  )}
                  {(d.code === "MATCH_NOT_FOUND") && (() => {
                    const mIdx = typeof d.instruction_index === "number" ? d.instruction_index : Math.max(0, (parseInt(String(d.message || "").match(/instruction (\d+)/)?.[1] || "1", 10) - 1));
                    const chat = (Array.isArray(dPlan.matches) ? dPlan.matches.find((m: any) => m.instruction_index === mIdx)?.chat : undefined) || [];
                    return (
                      <MomentChat
                        jobId={dJobId}
                        instructionIndex={mIdx}
                        initialChat={chat}
                        sentences={dPlan.source_sentences || []}
                        planning={!!dPlanning}
                        onApplied={handleMomentApplied}
                        defaultOpen
                      />
                    );
                  })()}
                </div>
              ))}
              <button type="button" className="btn btn-secondary btn-sm" onClick={retryDirectPlan} disabled={!!dBusy} style={{ marginTop: "0.25rem" }}>Retry analysis</button>
            </div>
          )}

          {dPlan?.edl && (
            <div style={{ ...card, scrollMarginTop: "80px" }} id="direct-plan">
              <label style={labelStyle}><Check size={15} color="#22d3ee" /> Review the edit plan — estimated final duration: <b style={{ color: "#fff" }}>{fmtDur(dPlan.edl.estimated_duration || 0)}</b> ({Math.round(dPlan.edl.estimated_duration || 0)}s)</label>
              <div style={{ display: "flex", flexDirection: "column", gap: "0.4rem" }}>
                {dPlan.edl.segments.filter((s: any) => s.type === "evidence").map((s: any) => {
                  const ed = evEdits[s.instruction_index] || { ss: s.start_sentence ?? 0, es: s.end_sentence ?? 0, crop: s.crop || "center", acked: !!s.acked, keyframes: Array.isArray(s.crop_keyframes) ? s.crop_keyframes : undefined };
                  const setEd = (patch: Partial<typeof ed>) => setEvEdits((p) => ({ ...p, [s.instruction_index]: { ...ed, ...patch } }));
                  const dur = Math.max(0, (s.source_end ?? 0) - (s.source_start ?? 0));
                  const lowConf = (s.confidence ?? 1) < 0.65;
                  return (
                    <div key={s.instruction_index} style={{ background: "#131318", border: "1px solid rgba(255,255,255,0.08)", borderRadius: "8px", padding: "0.6rem 0.75rem" }}>
                      <div style={{ fontSize: "0.8rem", color: "#fff", fontWeight: 700 }}>#{s.instruction_index + 1} · {fmtDur(s.source_start || 0)} → {fmtDur(s.source_end || 0)} ({dur.toFixed(1)}s)</div>
                      <div style={{ fontSize: "0.78rem", color: "#aaa", marginTop: "0.25rem" }}>You said: “{(s.instruction_text || "").slice(0, 140)}”</div>
                      <div style={{ fontSize: "0.78rem", color: "#ddd", marginTop: "0.2rem" }}>AI found: “{(s.matched_text || "").slice(0, 180)}”</div>
                      <div style={{ display: "flex", gap: "0.5rem", flexWrap: "wrap", alignItems: "center", marginTop: "0.45rem", fontSize: "0.75rem", color: "#aaa" }}>
                        <span style={{ color: lowConf ? "#ef4444" : "#4ade80", fontWeight: 700 }}>Confidence {Math.round((s.confidence ?? 0) * 100)}%</span>
                        {Array.isArray(s.flags) && s.flags.map((f: string) => <span key={f} style={{ background: "rgba(251,191,36,0.15)", color: "#fbbf24", borderRadius: "6px", padding: "0.1rem 0.4rem", fontWeight: 700 }}>{f}</span>)}
                        {Array.isArray(s.flags) && s.flags.includes("HARD_CUT_AT_20S") && <span style={{ color: "#fbbf24", fontWeight: 700 }}>Over 20s — open chat below to tighten it to the exact sentence</span>}
                        {Array.isArray(s.flags) && s.flags.includes("OVERLAPPING_EVIDENCE") && <span style={{ color: "#fbbf24", fontWeight: 700 }}>Overlaps another moment — open chat below to move this one</span>}
                        <label>Sentences <input type="number" value={ed.ss} onChange={(e) => setEd({ ss: Number(e.target.value) || 0 })} style={{ width: "64px", background: "#0c0c0f", color: "#fff", border: "1px solid rgba(255,255,255,0.15)", borderRadius: "6px", padding: "0.2rem 0.35rem" }} /> → <input type="number" value={ed.es} onChange={(e) => setEd({ es: Number(e.target.value) || 0 })} style={{ width: "64px", background: "#0c0c0f", color: "#fff", border: "1px solid rgba(255,255,255,0.15)", borderRadius: "6px", padding: "0.2rem 0.35rem" }} /></label>
                        <label>Crop <select value={ed.crop} onChange={(e) => setEd({ crop: e.target.value, keyframes: undefined })} style={{ background: "#0c0c0f", color: "#fff", border: "1px solid rgba(255,255,255,0.15)", borderRadius: "6px", padding: "0.2rem 0.35rem" }}><option value="auto">Auto (rotate)</option><option value="center">Center</option><option value="left">Left</option><option value="right">Right</option></select></label>
                        {s.crop_source === "ai" && <span style={{ background: "rgba(34,211,238,0.15)", color: "#22d3ee", fontSize: "0.68rem", fontWeight: 700 }}>AI placed ✓</span>}
                        <button type="button" className="btn btn-ghost btn-sm" onClick={() => setCropModalSeg(s.instruction_index)} title="Custom: drag the 9:16 frame over source screenshots (start/mid/end)" style={{ color: "#22d3ee", fontWeight: 700 }}>Custom{ed.keyframes?.length ? " ✓" : ""}</button>
                        {s.tracking_pending && <span style={{ background: "rgba(251,191,36,0.15)", color: "#fbbf24", fontSize: "0.68rem", fontWeight: 700 }}>Tracking pending</span>}
                        {Array.isArray(s.tracking_rects) && s.tracking_rects.length > 0 && <span style={{ background: "rgba(34,211,238,0.15)", color: "#22d3ee", fontSize: "0.68rem", fontWeight: 700 }}>Tracked ✓</span>}
                        <a href={`${API_BASE}/narrate-direct/jobs/${dJobId}/segment-bundle?seg=${s.instruction_index}`} title="Download segment + manifest + commands for Google Colab tracking" style={{ color: "#a78bfa", fontSize: "0.72rem", fontWeight: 700, textDecoration: "none" }}>Colab bundle</a>
                        <label title="Upload tracking JSON from Colab (tools/colab_reframe.ipynb)" style={{ color: "#a78bfa", fontSize: "0.72rem", fontWeight: 700, cursor: "pointer" }}>
                          Import tracking
                          <input type="file" accept=".json,application/json" hidden onChange={(e) => {
                            const f = e.target.files?.[0];
                            e.target.value = "";
                            if (!f) return;
                            f.text().then((txt) => {
                              try {
                                const data = JSON.parse(txt);
                                if (!Array.isArray(data.frames) || !data.frames.length) throw new Error("Tracking JSON has no frames");
                                setDPlan((p: any) => p ? { ...p, edl: { ...p.edl, segments: p.edl.segments.map((x: any) => x.type === "evidence" && x.instruction_index === s.instruction_index ? { ...x, tracking_rects: data.frames, tracking_pending: false } : x) } } : p);
                                toast.success("Tracking imported for this moment — saved with Save edits & render");
                              } catch (err: any) {
                                toast.error(err.message || "Invalid tracking JSON");
                              }
                            });
                          }} />
                        </label>
                        {lowConf && (
                          <label style={{ display: "inline-flex", alignItems: "center", gap: "0.3rem", cursor: "pointer", fontWeight: 700, color: "#fbbf24" }}>
                            <input type="checkbox" checked={ed.acked} onChange={(e) => setEd({ acked: e.target.checked })} style={{ accentColor: "var(--accent)" }} /> I reviewed this low-confidence match
                          </label>
                        )}
                      </div>
                      <MomentChat
                        jobId={dJobId}
                        instructionIndex={s.instruction_index}
                        initialChat={(Array.isArray(dPlan.matches) ? dPlan.matches.find((m: any) => m.instruction_index === s.instruction_index)?.chat : undefined) || []}
                        sentences={dPlan.source_sentences || []}
                        planning={!!dPlanning}
                        onApplied={handleMomentApplied}
                      />
                    </div>
                  );
                })}
              </div>
              {cropModalSeg !== null && dJobId && (() => {
                const seg = (dPlan.edl.segments || []).find((x: any) => x.type === "evidence" && x.instruction_index === cropModalSeg);
                if (!seg) return null;
                const dur = Math.max(0, (seg.source_end ?? 0) - (seg.source_start ?? 0));
                const FR = [0.02, 0.5, 0.98];
                const xAt = (frac: number): number => {
                  const kfs = (evEdits[cropModalSeg]?.keyframes || seg.crop_keyframes || []) as { t: number; x_frac: number }[];
                  if (!kfs.length) { const c = evEdits[cropModalSeg]?.crop || seg.crop || "center"; return c === "left" ? 0 : c === "right" ? 1 : c === "auto" ? [0, 0.5, 1][cropModalSeg % 3] : 0.5; }
                  const t = frac * dur;
                  const sorted = [...kfs].sort((a, b) => a.t - b.t);
                  if (t <= sorted[0].t) return sorted[0].x_frac;
                  const last = sorted[sorted.length - 1];
                  if (t >= last.t) return last.x_frac;
                  for (let i = 0; i < sorted.length - 1; i++) { const a = sorted[i], b = sorted[i + 1]; if (t >= a.t && t <= b.t) return b.t === a.t ? b.x_frac : a.x_frac + (b.x_frac - a.x_frac) * ((t - a.t) / (b.t - a.t)); }
                  return 0.5;
                };
                return (
                  <CropDragModal
                    title={`Custom crop — moment ${cropModalSeg + 1}`}
                    frames={[
                      { label: "Start", url: `${API_BASE}/narrate-direct/jobs/${dJobId}/frame?seg=${cropModalSeg}&t=0.02` },
                      { label: "Middle", url: `${API_BASE}/narrate-direct/jobs/${dJobId}/frame?seg=${cropModalSeg}&t=0.5` },
                      { label: "End", url: `${API_BASE}/narrate-direct/jobs/${dJobId}/frame?seg=${cropModalSeg}&t=0.98` },
                    ]}
                    initialX={FR.map(xAt)}
                    onSave={(xs) => {
                      const keyframes = xs.map((x, i) => ({ t: FR[i] * dur, x_frac: x }));
                      setEvEdits((p) => ({ ...p, [cropModalSeg]: { ...(p[cropModalSeg] || evEdits[cropModalSeg]), keyframes } }));
                      setCropModalSeg(null);
                      toast.success("Custom positions saved in the plan — they render with Save edits & render");
                    }}
                    onClose={() => setCropModalSeg(null)}
                  />
                );
              })()}
              {/* P15: Colab tracking section (Drive serverless + classic download/upload preserved) */}
              <div style={{ marginTop: "1.25rem", background: "#101016", border: "1px solid rgba(167,139,250,0.35)", borderRadius: "10px", padding: "0.9rem 1rem" }}>
                <div style={{ fontSize: "0.9rem", fontWeight: 800, color: "#fff" }}>Google Colab tracking</div>
                <div style={{ fontSize: "0.78rem", color: "#aaa", marginTop: "0.3rem", lineHeight: 1.5 }}>
                  <b style={{ color: "#ddd" }}>Drive way (recommended — nothing passes through your connection):</b>
                  <br />1) Click <b style={{ color: "#ddd" }}>Export to Google Drive</b> below — the job bundle is uploaded to <span style={{ color: "#c4b5fd" }}>MyDrive/NovaClip/exports/&lt;job&gt;/</span>.
                  <br />2) Open the <b style={{ color: "#ddd" }}>Colab notebook</b> (GitHub button below → “Open in Colab”) and run its cells top to bottom — it mounts Drive, finds this job’s bundle, tracks every segment on Colab’s GPU/CPU, and saves <span style={{ color: "#c4b5fd" }}>tracking_multi.json</span> back into the same Drive folder. (The paste-in snippet below does the same job if you prefer a fresh Colab.)
                  <br />3) Come back here and click <b style={{ color: "#ddd" }}>Import tracking from Drive</b>.
                  <br /><b style={{ color: "#ddd" }}>Classic way:</b> download the job bundle instead, run the same notebook on it in Colab, then upload the tracking JSON here. Both ways finish with “Save edits &amp; render” below.
                </div>
                <div style={{ marginTop: "0.6rem" }}>
                  <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center", marginBottom: "0.3rem" }}>
                    <span style={{ fontSize: "0.72rem", fontWeight: 700, color: "#a78bfa" }}>PASTE THIS IN GOOGLE COLAB (static — same every time)</span>
                    <button type="button" className="btn btn-secondary btn-sm" onClick={copySnippet} disabled={!!driveBusy}>{snippetCopied ? "Copied ✓" : "Copy snippet"}</button>
                  </div>
                  <pre style={{ margin: 0, background: "#0b0b10", border: "1px solid rgba(255,255,255,0.1)", borderRadius: "8px", padding: "0.6rem 0.75rem", fontSize: "0.72rem", color: "#c4b5fd", overflowX: "auto", whiteSpace: "pre-wrap", wordBreak: "break-all" }}>{COLAB_SNIPPET}</pre>
                </div>
                <div style={{ display: "flex", gap: "0.75rem", flexWrap: "wrap", marginTop: "0.9rem" }}>
                  <button type="button" className="btn btn-primary" onClick={startDriveExport} disabled={!!driveBusy} style={{ background: "var(--accent)", color: "#000", fontWeight: 800, minHeight: "42px", padding: "0.65rem 1.1rem", display: "inline-flex", alignItems: "center", gap: "0.5rem" }}>
                    {driveBusy === "export" ? <span className="spinner" style={{ width: 14, height: 14, borderWidth: 2 }} /> : null}
                    {driveBusy === "export" ? "Exporting…" : "Export to Google Drive"}
                  </button>
                  <button type="button" className="btn btn-secondary" onClick={importFromDrive} disabled={!!driveBusy} style={{ minHeight: "42px", padding: "0.65rem 1.1rem", display: "inline-flex", alignItems: "center", gap: "0.5rem" }}>
                    {driveBusy === "import" ? <span className="spinner" style={{ width: 14, height: 14, borderWidth: 2 }} /> : null}
                    {driveBusy === "import" ? "Importing…" : "Import tracking from Drive"}
                  </button>
                  <a href="https://github.com/Yusufdydx/novaclip/blob/diet/tools/colab_reframe.ipynb" target="_blank" rel="noreferrer" title="NovaClip's Colab tracking notebook on GitHub — open it, then 'Open in Colab' and run the cells" className="btn btn-ghost btn-sm" style={{ color: "#a78bfa", fontWeight: 700, minHeight: "42px", padding: "0.65rem 1.1rem", display: "inline-flex", alignItems: "center", gap: "0.5rem", textDecoration: "none" }}>
                    Colab notebook on GitHub ↗
                  </a>
                </div>
                <div style={{ display: "flex", gap: "0.75rem", flexWrap: "wrap", marginTop: "0.6rem", alignItems: "center" }}>
                  <a href={`${API_BASE}/narrate-direct/jobs/${dJobId}/job-bundle`} title="All evidence + narration segments with manifest and commands for Google Colab" className="btn btn-ghost btn-sm" style={{ color: "#a78bfa", fontWeight: 700, minHeight: "38px", display: "inline-flex", alignItems: "center", padding: "0.5rem 0.9rem", textDecoration: "none" }}>Download job bundle (Colab)</a>
                  <label title="Upload tracking_multi.json from Colab — applies to all moments + narration visuals" className="btn btn-ghost btn-sm" style={{ color: "#a78bfa", fontWeight: 700, cursor: "pointer", minHeight: "38px", display: "inline-flex", alignItems: "center", padding: "0.5rem 0.9rem" }}>
                    Import job tracking (upload file)
                    <input type="file" accept=".json,application/json" hidden onChange={(e) => {
                      const f = e.target.files?.[0];
                      e.target.value = "";
                      if (!f) return;
                      f.text().then((txt) => {
                        try {
                          const multi = JSON.parse(txt);
                          if (!multi.segments) throw new Error("Tracking JSON has no segments");
                          applyMultiTracking(multi);
                          toast.success("Job tracking imported — saved with Save edits & render");
                        } catch (err: any) {
                          toast.error(err.message || "Invalid tracking JSON");
                        }
                      });
                    }} />
                  </label>
                </div>
              </div>
              <div style={{ display: "flex", gap: "0.5rem", alignItems: "center", flexWrap: "wrap", marginTop: "1.25rem", paddingTop: "1rem", borderTop: "1px solid rgba(255,255,255,0.1)" }}>
                <button type="button" onClick={renderDirect} disabled={!!dBusy || !!dPlanning || (dPlan.status && !["ready", "needs_review", "completed"].includes(dPlan.status))} title={dPlan.status && !["ready", "needs_review", "completed"].includes(dPlan.status) ? "Finish analysis first — rendering unlocks when the edit plan is ready" : undefined} className="btn btn-primary" style={{ background: "var(--accent)", color: "#000", fontWeight: 800, minHeight: "44px", padding: "0.7rem 1.25rem", display: "inline-flex", alignItems: "center", gap: "0.5rem", opacity: (dPlan.status && !["ready", "needs_review", "completed"].includes(dPlan.status)) ? 0.45 : 1 }}>
                  <Mic size={16} /> {dBusy || "Save edits & render Direct video"}
                </button>
                {dPlan.status && !["ready", "needs_review", "completed"].includes(dPlan.status) && (
                  <span style={{ fontSize: "0.78rem", color: "#fbbf24" }}>Plan status: {dPlan.status} — click “Retry analysis” above and let the edit plan finish first. Rendering unlocks when it’s ready (this prevents rendering a stale narration-only plan).</span>
                )}
              </div>
              {exportPop && (
                <div style={{ position: "fixed", inset: 0, zIndex: 10000, background: "rgba(0,0,0,0.85)", backdropFilter: "blur(6px)", display: "flex", alignItems: "center", justifyContent: "center", padding: "1.25rem" }}>
                  <div style={{ width: "min(460px, 100%)", background: "#121218", border: "1px solid rgba(255,255,255,0.14)", borderRadius: "16px", padding: "1.2rem 1.25rem" }}>
                    <div style={{ fontWeight: 800, fontSize: "1rem", marginBottom: "0.25rem", display: "flex", alignItems: "center", gap: "0.6rem" }}>
                      {!exportPop.done && <span className="spinner" style={{ width: 18, height: 18 }} />}
                      Exporting to Google Drive
                    </div>
                    <div style={{ fontSize: "0.8rem", color: "#aaa", marginBottom: "0.8rem" }}>
                      {exportPop.error ? <span style={{ color: "#f87171" }}>Failed: {exportPop.error}</span>
                        : exportPop.done ? "Done — bundle is in Drive under NovaClip/exports. Now run the Colab snippet, then click “Import tracking from Drive”."
                        : exportPop.stage === "generating" ? "Preparing bundle on the server (first time can take a few minutes)…"
                        : "Uploading bundle to your Google Drive… keep this tab open is not required — you can check back shortly."}
                    </div>
                    <div style={{ height: "10px", borderRadius: "999px", background: "#26262e", overflow: "hidden", marginBottom: "0.5rem" }}>
                      <div style={{ height: "100%", width: `${Math.min(100, exportPop.pct || 0)}%`, background: exportPop.error ? "#ef4444" : "var(--accent)", transition: "width 0.6s ease" }} />
                    </div>
                    <div style={{ fontSize: "0.78rem", color: "#888", marginBottom: "0.9rem" }}>{exportPop.pct || 0}% · {exportPop.stage}</div>
                    {exportPop.link && <div style={{ marginBottom: "0.9rem" }}><a href={exportPop.link} target="_blank" rel="noreferrer" style={{ color: "#a78bfa", fontWeight: 700, fontSize: "0.82rem" }}>Open Drive folder</a></div>}
                    <div style={{ display: "flex", gap: "0.5rem", justifyContent: "flex-end" }}>
                      {!exportPop.done && <button type="button" className="btn btn-ghost btn-sm" onClick={async () => { await api.cancelExport(dJobId, exportPop.exportId); setExportPop((p: any) => (p ? { ...p, done: true, stage: "cancelling", error: "Cancelling…" } : p)); }}>Cancel export</button>}
                      {exportPop.done && <button type="button" className="btn btn-secondary btn-sm" onClick={() => { setExportPop(null); setDriveBusy(""); }}>Close</button>}
                    </div>
                  </div>
                </div>
              )}
            </div>
          )}

              {dDetailsJob && (
                <div style={{ position: "fixed", inset: 0, zIndex: 10001, background: "rgba(0,0,0,0.85)", backdropFilter: "blur(6px)", display: "flex", alignItems: "center", justifyContent: "center", padding: "1rem" }} onClick={() => setDDetailsJob(null)}>
                  <div style={{ width: "min(560px, 100%)", maxHeight: "88vh", overflowY: "auto", background: "#121218", border: "1px solid rgba(255,255,255,0.14)", borderRadius: "16px", padding: "1.25rem" }} onClick={(e) => e.stopPropagation()}>
                    <div style={{ display: "flex", alignItems: "flex-start", justifyContent: "space-between", gap: "0.75rem", marginBottom: "0.75rem" }}>
                      <div style={{ fontWeight: 800, fontSize: "1rem", color: "#fff", minWidth: 0 }}>{dDetailsJob.source_title || dDetailsJob.source_url || "Direct job"}</div>
                      <button type="button" className="btn btn-ghost btn-sm" onClick={() => setDDetailsJob(null)} style={{ flexShrink: 0 }}>✕ Close</button>
                    </div>
                    {(() => {
                      const planHere = dJobId === dDetailsJob.id ? dPlan : null;
                      const row = (k: string, v: any) => v !== undefined && v !== null && v !== "" ? (
                        <div key={k} style={{ display: "flex", gap: "0.6rem", padding: "0.35rem 0", borderBottom: "1px solid rgba(255,255,255,0.06)", fontSize: "0.82rem" }}>
                          <span style={{ color: "#888", fontWeight: 700, flex: "0 0 118px" }}>{k}</span>
                          <span style={{ color: "#ddd", wordBreak: "break-word", minWidth: 0 }}>{String(v)}</span>
                        </div>
                      ) : null;
                      const evCount = planHere?.edl?.segments?.filter((s: any) => s.type === "evidence").length;
                      const narrCount = planHere?.edl?.segments?.filter((s: any) => s.type === "narration").length;
                      return (
                        <div>
                          {row("Status", dDetailsJob.status)}
                          {row("Plan status", planHere?.status)}
                          {row("Progress", dDetailsJob.progress !== undefined && dDetailsJob.progress !== null ? `${dDetailsJob.progress}%` : undefined)}
                          {row("Progress message", dDetailsJob.progress_message || planHere?.progress_message)}
                          {row("Created", dDetailsJob.created_at)}
                          {row("Updated", dDetailsJob.updated_at)}
                          {row("Completed", dDetailsJob.completed_at)}
                          {row("Task ID", dDetailsJob.id)}
                          {row("Source URL", dDetailsJob.source_url)}
                          {row("Error", dDetailsJob.error_message)}
                          {row("Blocking defects", Array.isArray(planHere?.defects) ? planHere.defects.filter((d: any) => d.blocking).length : undefined)}
                          {row("All defects", Array.isArray(planHere?.defects) ? planHere.defects.length : undefined)}
                          {row("Evidence moments", evCount !== undefined ? evCount : undefined)}
                          {row("Narration parts", narrCount !== undefined ? narrCount : undefined)}
                          {row("Estimated duration", planHere?.edl?.estimated_duration ? `${fmtDur(planHere.edl.estimated_duration)} (${Math.round(planHere.edl.estimated_duration)}s)` : undefined)}
                          {!planHere && <div style={{ display: "flex", alignItems: "center", gap: "0.5rem", fontSize: "0.82rem", color: "#aaa", marginTop: "0.6rem" }}><span className="spinner" style={{ width: 16, height: 16 }} /> Loading full plan details…</div>}
                          {planHere?.provider_error && <div style={{ fontSize: "0.78rem", color: "#fca5a5", marginTop: "0.6rem", wordBreak: "break-word" }}>AI/provider error ({planHere.provider_error.stage || "?"}): {String(planHere.provider_error.error || "").slice(0, 300)}</div>}
                        </div>
                      );
                    })()}
                    <div style={{ display: "flex", gap: "0.5rem", flexWrap: "wrap", marginTop: "1rem" }}>
                      <button type="button" className="btn btn-primary" style={{ background: "var(--accent)", color: "#000", fontWeight: 800, minHeight: "42px", padding: "0.6rem 1.1rem" }} onClick={() => { setDDetailsJob(null); setTimeout(() => document.getElementById("direct-plan")?.scrollIntoView({ behavior: "smooth", block: "start" }), 60); }}>Open full workspace ↓</button>
                      <button type="button" className="btn btn-secondary" style={{ minHeight: "42px" }} onClick={() => setDDetailsJob(null)}>Close</button>
                    </div>
                  </div>
                </div>
              )}
          {!dPlan?.edl && dJobId && !dPlanning && !dPlan?.provider_error && (
            <div style={card}>
              <div style={{ fontSize: "0.85rem", color: "#ccc" }}>Analyzing… status: <b style={{ color: "#fff" }}>{dPlan?.task_status || dPlan?.status || "queued"}</b>{dPlan?.progress_message ? ` — ${dPlan.progress_message}` : ""} <ElapsedTimer from={dPlan?.created_at || dPlan?.started_at || dPlanningSince} /></div>
            </div>
          )}
        </div>
      )}
    </div>
  );
}
