import { useMemo, useState } from "react";
import { useNavigate } from "react-router-dom";
import { Mic, Sparkles, Scissors, Upload, X, ChevronUp, ChevronDown, Check } from "lucide-react";
import { toast } from "sonner";
import { api, API_BASE } from "../lib/api";
import LibraryPicker, { type LibraryClip } from "../components/LibraryPicker";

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
        crop_position: "center",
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
    </div>
  );
}
