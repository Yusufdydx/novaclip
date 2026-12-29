import { useState, useEffect, type CSSProperties } from "react";
import { Link } from "react-router-dom";
import { ArrowLeft, ExternalLink, Trash2, Search, Play, X, Video, Film, Wand2, RefreshCw, Download, Link2 } from "lucide-react";
import { toast } from "sonner";
import { motion, AnimatePresence } from "framer-motion";
import { api, API_BASE } from "@/lib/api";

interface TaskSummary {
  id: string;
  status: string;
  progress: number;
  progress_message?: string;
  error_message?: string;
  source_url: string;
  source_title?: string;
  source_type: string;
  clips_count: number;
  created_at: string;
  completed_at?: string;
}

interface Clip {
  id: string;
  filename: string;
  hook_title?: string;
  duration: number;
  virality_score: number;
  start_time: string;
  end_time: string;
}

function timeAgo(iso: string) {
  const diff = Date.now() - new Date(iso).getTime();
  const mins = Math.floor(diff / 60000);
  if (mins < 1) return "just now";
  if (mins < 60) return `${mins}m ago`;
  const hours = Math.floor(mins / 60);
  if (hours < 24) return `${hours}h ago`;
  return `${Math.floor(hours / 24)}d ago`;
}

export default function History() {
  const [tasks, setTasks] = useState<TaskSummary[]>([]);
  const [firstClipMap, setFirstClipMap] = useState<Record<string, string>>({});
  const [loading, setLoading] = useState(true);
  const [search, setSearch] = useState("");
  const [filter, setFilter] = useState<"all" | "studio" | "novaedit" | "repurpose" | "narrate" | "clipper">("all");
  const [selectedTask, setSelectedTask] = useState<{ id: string; title: string; sourceType: string; clips: Clip[]; status?: string; progress?: number; progressMessage?: string; errorMessage?: string } | null>(null);
  const [retryingId, setRetryingId] = useState("");
  const [delTarget, setDelTarget] = useState<TaskSummary | null>(null);
  const [delStorage, setDelStorage] = useState<any>(null);
  const [delBusy, setDelBusy] = useState<"" | "output" | "full">("");
  const fmtBytes = (n?: number) => {
    if (!n) return "0 B";
    const u = ["B", "KB", "MB", "GB"];
    let i = 0;
    while (n >= 1024 && i < u.length - 1) { n /= 1024; i++; }
    return `${n.toFixed(i ? 1 : 0)} ${u[i]}`;
  };
  const [directErrors, setDirectErrors] = useState<Record<string, string>>({});

  const isDirect = (t: { source_type?: string; sourceType?: string; source_url?: string }) =>
    t.source_type === "narrate-direct" || t.sourceType === "narrate-direct" || t.source_url?.startsWith("narrate-direct://");
  const isFailed = (s?: string) => s === "error" || s === "failed";

  const retryTask = async (t: { id: string; source_type?: string; sourceType?: string; source_url?: string }) => {
    setRetryingId(t.id);
    try {
      if (isDirect(t)) {
        const r = await fetch(`${API_BASE}/narrate-direct/jobs/${t.id}/plan`, { method: "POST" });
        const d = await r.json().catch(() => ({}));
        if (!r.ok) throw new Error(d.error || "Retry failed");
        toast.success("Analysis re-queued — resuming from checkpoints");
      } else {
        await api.resumeTask(t.id);
        toast.success("Task resumed");
      }
      await loadTasks(true);
    } catch (e: any) {
      toast.error(e.message || "Retry failed");
    }
    setRetryingId("");
  };

  const loadTasks = async (silent = false) => {
    try {
      const r = await api.listTasks();
      const taskList = r.tasks || [];
      setTasks(taskList);
      if (!silent) setLoading(false);
      // Poster frames for completed tasks missing from the map (poll-safe)
      setFirstClipMap((prev) => {
        const next = { ...prev };
        for (const t of taskList) {
          if (t.status === "completed" && !next[t.id]) {
            api.getTask(t.id).then((details) => {
              if (details.clips?.[0]?.id) setFirstClipMap((m) => ({ ...m, [t.id]: details.clips[0].id }));
            }).catch(() => {});
          }
        }
        return next;
      });
      // Verbatim provider errors for failed Direct jobs (shown on card/modal)
      for (const t of taskList) {
        if (isFailed(t.status) && isDirect(t)) {
          fetch(`${API_BASE}/narrate-direct/jobs/${t.id}/plan`)
            .then((rr) => rr.json())
            .then((d) => {
              const pe = d?.provider_error;
              if (pe?.error) { const txt = `[${pe.stage || "unknown"}] ${String(pe.error)}`; setDirectErrors((m) => (m[t.id] === txt ? m : { ...m, [t.id]: txt })); }
            })
            .catch(() => {});
        }
      }
    } catch {
      if (!silent) setLoading(false);
    }
  };

  useEffect(() => {
    loadTasks();
    // Auto-refresh: status/progress/errors update without a manual page reload
    const iv = setInterval(() => { if (document.visibilityState === "visible") loadTasks(true); }, 3000);
    return () => clearInterval(iv);
  }, []);

  const openDelete = async (task: TaskSummary, e: React.MouseEvent) => {
    e.stopPropagation();
    if (delBusy) return;
    setDelTarget(task);
    setDelStorage(null);
    try {
      setDelStorage(await api.getTaskStorage(task.id));
    } catch {
      setDelStorage({ source_exists: false, source_size_bytes: 0, source_shared_count: 0, output_size_bytes: 0 });
    }
  };

  const deleteTask = async (mode: "output" | "full") => {
    const task = delTarget;
    if (!task || delBusy) return;
    setDelBusy(mode);
    try {
      const r = await api.deleteTask(task.id, mode);
      if (mode === "full") {
        setTasks(t => t.filter(x => x.id !== task.id));
      } else {
        setTasks(t => t.map(x => (x.id === task.id ? { ...x, progress_message: "Output deleted — source retained" } : x)));
      }
      toast.success(`${r.message || "Deleted"}${r.freed_bytes ? ` (freed ${fmtBytes(r.freed_bytes)})` : ""}`);
      setDelTarget(null);
    } catch (err: any) {
      toast.error(err.message || "Delete failed");
    } finally {
      setDelBusy("");
    }
  };

  const openPreview = async (taskId: string, title: string, sourceType: string) => {
    try {
      const fullTask = await api.getTask(taskId);
      setSelectedTask({
        id: taskId,
        title: title || fullTask.source_title || fullTask.source_url,
        sourceType,
        clips: fullTask.clips || [],
        status: fullTask.status,
        progress: fullTask.progress,
        progressMessage: fullTask.progress_message || "",
        errorMessage: fullTask.error_message || "",
      });
    } catch (e) {
      toast.error("Failed to load task clips");
    }
  };

  const filteredTasks = tasks.filter(t => {
    if (filter === "studio" && t.source_type !== "studio") return false;
    if (filter === "novaedit" && t.source_type !== "agentic") return false;
    if (filter === "repurpose" && t.source_type !== "repurpose") return false;
    if (filter === "narrate" && !(t.source_type === "narrate" || t.source_type === "narrate-direct" || t.source_url?.startsWith("narrate://"))) return false;
    if (filter === "clipper" && (t.source_type === "studio" || t.source_type === "agentic" || t.source_type === "repurpose" || t.source_type === "narrate" || t.source_type === "narrate-direct")) return false;
    return (
      (t.source_title || t.source_url).toLowerCase().includes(search.toLowerCase()) ||
      t.id.toLowerCase().includes(search.toLowerCase())
    );
  });
  const selectedAccent = (selectedTask?.sourceType === "narrate" || selectedTask?.sourceType === "narrate-direct")
    ? "#34d399"
    : selectedTask?.sourceType === "studio"
    ? "#8b5cf6"
    : selectedTask?.sourceType === "agentic"
      ? "#22d3ee"
      : selectedTask?.sourceType === "repurpose"
        ? "#f43f5e"
      : "var(--accent)";

  return (
    <div style={{ paddingTop: "64px", minHeight: "100vh", background: "#0b0b0e", color: "#fff" }}>
      <div className="container" style={{ maxWidth: "1200px", margin: "0 auto", padding: "2.5rem 1.5rem 4rem" }}>
        
        {/* Header Bar */}
        <div style={{ display: "flex", alignItems: "center", justifyContent: "space-between", marginBottom: "2rem", flexWrap: "wrap", gap: "1rem" }}>
          <div style={{ display: "flex", alignItems: "center", gap: "1rem" }}>
            <Link to="/" className="btn btn-ghost btn-icon" style={{ background: "#16161c" }}><ArrowLeft size={18} /></Link>
            <div>
              <h1 style={{ fontSize: "1.6rem", fontWeight: 800, margin: 0 }}>Task & Clip History</h1>
              <p style={{ fontSize: "0.82rem", color: "#888", margin: 0 }}>View and preview all generated clip tasks</p>
            </div>
          </div>

          {/* Search Input (Serivia Inspired) */}
          <div style={{ position: "relative", minWidth: "280px" }}>
            <Search size={16} style={{ position: "absolute", left: "0.85rem", top: "50%", transform: "translateY(-50%)", color: "#666" }} />
            <input
              type="text"
              placeholder="Search tasks or clips..."
              value={search}
              onChange={e => setSearch(e.target.value)}
              style={{
                width: "100%",
                padding: "0.55rem 0.85rem 0.55rem 2.4rem",
                background: "#16161c",
                border: "1px solid rgba(255,255,255,0.1)",
                borderRadius: "10px",
                color: "#fff",
                fontSize: "0.85rem",
              }}
            />
          </div>
        </div>

        {/* Filter Tabs */}
        <div style={{ display: "flex", gap: "0.5rem", marginBottom: "1.5rem" }}>
          {(["all", "clipper", "studio", "novaedit", "repurpose", "narrate"] as const).map(f => {
            const colors = f === "clipper"
              ? { background: "var(--accent)", color: "#000" }
              : f === "novaedit"
                ? { background: "#22d3ee", color: "#001014" }
                : f === "repurpose"
                  ? { background: "#f43f5e", color: "#fff" }
                : f === "narrate"
                  ? { background: "#34d399", color: "#052e22" }
                : f === "studio"
                  ? { background: "#8b5cf6", color: "#fff" }
                  : { background: "#fff", color: "#000" };
            return (
            <button
              key={f}
              onClick={() => setFilter(f)}
              style={{
                padding: "0.4rem 1rem",
                borderRadius: "8px",
                fontSize: "0.78rem",
                fontWeight: 800,
                border: "none",
                cursor: "pointer",
                background: filter === f ? colors.background : "rgba(255,255,255,0.06)",
                color: filter === f ? colors.color : "#aaa",
              }}
            >
              {f === "all" ? "All" : f === "clipper" ? "Nova Clipper" : f === "novaedit" ? "Nova Edit" : f === "repurpose" ? "Nova Repurpose" : f === "narrate" ? "Narrate" : "Nova Studio"}
            </button>
            );
          })}
        </div>

        {loading && (
          <div style={{ display: "flex", justifyContent: "center", paddingTop: "4rem" }}>
            <div className="spinner" style={{ width: 32, height: 32, borderColor: "var(--accent)" }} />
          </div>
        )}

        {!loading && filteredTasks.length === 0 && (
          <div style={{ textAlign: "center", paddingTop: "4rem", color: "#888" }}>
            <Film size={48} style={{ opacity: 0.3, marginBottom: "1rem" }} />
            <p style={{ fontSize: "1rem" }}>No tasks found.</p>
            <Link to="/" className="btn btn-primary" style={{ marginTop: "1rem", background: "var(--accent)", color: "#000", fontWeight: 700 }}>Create your first clip</Link>
          </div>
        )}

        {/* Serivia-inspired Task Grid */}
        <div style={{ display: "grid", gridTemplateColumns: "repeat(auto-fill, minmax(320px, 1fr))", gap: "1.25rem" }}>
          {filteredTasks.map((task, i) => {
            const theme = task.source_type === "studio"
              ? { accent: "#8b5cf6", soft: "rgba(139,92,246,0.18)", glow: "rgba(139,92,246,0.35)", label: "Faceless AI" }
              : task.source_type === "agentic"
                ? { accent: "#22d3ee", soft: "rgba(34,211,238,0.16)", glow: "rgba(34,211,238,0.35)", label: "Nova Edit" }
                : task.source_type === "repurpose"
                  ? { accent: "#f43f5e", soft: "rgba(244,63,94,0.16)", glow: "rgba(244,63,94,0.35)", label: "Nova Repurpose" }
                : task.source_type === "narrate-direct"
                  ? { accent: "#34d399", soft: "rgba(52,211,153,0.16)", glow: "rgba(52,211,153,0.35)", label: "Narrate Direct" }
                : (task.source_type === "narrate" || task.source_url?.startsWith("narrate://"))
                  ? { accent: "#34d399", soft: "rgba(52,211,153,0.16)", glow: "rgba(52,211,153,0.35)", label: "Narrate" }
                : { accent: "var(--accent)", soft: "rgba(255,224,0,0.14)", glow: "rgba(255,224,0,0.35)", label: "Clip" };
            return (
            <motion.div
              key={task.id}
              initial={{ opacity: 0, y: 16 }}
              animate={{ opacity: 1, y: 0 }}
              transition={{ delay: i * 0.05 }}
              style={{
                background: "#131318",
                border: "1px solid rgba(255, 255, 255, 0.08)",
                borderRadius: "14px",
                overflow: "hidden",
                cursor: "pointer",
                transition: "all 0.2s",
                display: "flex",
                flexDirection: "column",
              }}
              onClick={() => openPreview(task.id, task.source_title || task.source_url, task.source_type)}
            >
              {/* Card Banner / Real Video Frame Preview */}
              <div style={{ position: "relative", height: "160px", background: "#050507", overflow: "hidden", display: "flex", alignItems: "center", justifyContent: "center" }}>
                {task.status === "completed" && firstClipMap[task.id] ? (
                  <video
                    src={`${api.clipFileUrl(task.id, firstClipMap[task.id])}#t=0.5`}
                    preload="metadata"
                    style={{ width: "100%", height: "100%", objectFit: "contain", pointerEvents: "none" }}
                  />
                ) : task.source_type === "agentic" ? (
                  <Wand2 size={36} color={theme.accent} style={{ opacity: 0.5 }} />
                ) : (
                  <Video size={36} color={theme.accent} style={{ opacity: 0.4 }} />
                )}

                <div
                  style={{
                    position: "absolute", inset: 0, background: "rgba(0,0,0,0.3)",
                    display: "flex", alignItems: "center", justifyContent: "center",
                  }}
                >
                  <div style={{ width: 44, height: 44, borderRadius: "50%", background: theme.accent, display: "flex", alignItems: "center", justifyContent: "center", boxShadow: `0 0 16px ${theme.glow}` }}>
                    <Play size={20} fill="#000" color="#000" />
                  </div>
                </div>

                {/* Deep Solid Emerald Badge */}
                <span
                  style={{
                    position: "absolute", top: "0.75rem", right: "0.75rem",
                    fontSize: "0.7rem", fontWeight: 900, textTransform: "uppercase", padding: "0.25rem 0.75rem", borderRadius: "999px",
                    background: task.status === "completed" ? "#047857" : (task.status === "error" || task.status === "failed") ? "#7f1d1d" : "#854d0e",
                    color: "#ffffff",
                    border: `1px solid ${task.status === "completed" ? "#10b981" : (task.status === "error" || task.status === "failed") ? "#ef4444" : "#eab308"}`,
                    boxShadow: "0 4px 12px rgba(0,0,0,0.9)",
                    letterSpacing: "0.05em",
                  }}
                >
                  {task.status}{(task.status === "processing" || task.status === "queued") && task.progress > 0 ? ` ${task.progress}%` : ""}
                </span>
              </div>

              {/* Card Body */}
              <div style={{ padding: "1.1rem", flex: 1, display: "flex", flexDirection: "column", justifyContent: "space-between" }}>
                <div>
                  <h3 style={{ fontSize: "0.95rem", fontWeight: 700, marginBottom: "0.4rem", overflow: "hidden", textOverflow: "ellipsis", whiteSpace: "nowrap", color: "#fff" }}>
                    {task.source_title || task.source_url}
                  </h3>
                  <div style={{ display: "flex", gap: "0.6rem", fontSize: "0.75rem", color: "#888", marginBottom: "1rem", alignItems: "center" }}>
                    <span>{timeAgo(task.created_at)}</span>
                    <span>•</span>
                    <span style={{ background: theme.soft, color: theme.accent, padding: "0.15rem 0.5rem", borderRadius: "6px", fontWeight: 800, fontSize: "0.7rem" }}>{theme.label}</span>
                    <span>•</span>
                    <span style={{ color: theme.accent, fontWeight: 700 }}>{task.clips_count} {task.clips_count === 1 ? "clip" : "clips"}</span>
                  </div>
                  {(task.status === "processing" || task.status === "queued") && (
                    <div style={{ marginTop: "0.35rem" }}>
                      <div style={{ background: "#09090c", height: "6px", borderRadius: "3px", overflow: "hidden" }}>
                        <div style={{ width: `${task.progress || 0}%`, background: theme.accent, height: "100%", transition: "width 0.4s ease-out" }} />
                      </div>
                      <div style={{ fontSize: "0.72rem", color: "#aaa", marginTop: "0.25rem" }}>{task.progress || 0}%{task.progress_message ? ` — ${task.progress_message}` : ""}</div>
                    </div>
                  )}
                  {(task.status === "error" || task.status === "failed") && (
                    <div style={{ marginTop: "0.35rem", fontSize: "0.72rem", color: "#f87171", lineHeight: 1.35 }}>
                      {directErrors[task.id] || task.error_message || task.progress_message || "Task failed — open the task page or use Retry."}
                    </div>
                  )}
                </div>

                <div style={{ display: "flex", alignItems: "center", justifyContent: "space-between", borderTop: "1px solid rgba(255,255,255,0.06)", paddingTop: "0.75rem" }}>
                  <Link
                     to={`/task/${task.id}`}
                     onClick={(e) => {
                       e.stopPropagation();
                       sessionStorage.setItem("nova_last_task_type", task.source_type === "studio" ? "studio" : task.source_type === "agentic" ? "agentic" : task.source_type === "repurpose" ? "repurpose" : (task.source_type === "narrate" || task.source_type === "narrate-direct") ? "narrate" : "clipper");
                     }}
                    className="btn btn-secondary btn-sm"
                    style={{ fontSize: "0.75rem", display: "flex", alignItems: "center", gap: "0.3rem" }}
                  >
                    <ExternalLink size={12} /> Open Task Page
                  </Link>

                  {(task.status === "error" || task.status === "failed") && (
                    <button
                      className="btn btn-secondary btn-sm"
                      onClick={(e) => { e.stopPropagation(); retryTask(task); }}
                      disabled={retryingId === task.id}
                      style={{ display: "inline-flex", alignItems: "center", gap: "0.35rem", color: "#f87171", borderColor: "rgba(239,68,68,0.4)", flexShrink: 0 }}
                    >
                      <RefreshCw size={13} /> {retryingId === task.id ? "Retrying…" : "Retry"}
                    </button>
                  )}
                  <button
                    className="btn btn-ghost btn-icon btn-sm"
                    onClick={(e) => openDelete(task, e)}
                    disabled={!!delBusy}
                    style={{ color: "#ef4444", opacity: delBusy && delTarget?.id === task.id ? 0.5 : 1 }}
                    title="Delete task / output / source"
                  >
                    {delBusy && delTarget?.id === task.id ? <span className="spinner" style={{ width: 14, height: 14, borderWidth: 2 }} /> : <Trash2 size={14} />}
                  </button>
                </div>
              </div>
            </motion.div>
            );
          })}
        </div>
      </div>

      {/* Delete dialog: output-only vs everything, source row fades when gone/shared */}
      <AnimatePresence>
        {delTarget && (() => {
          const isRunning = delTarget.status === "processing" || delTarget.status === "queued";
          const srcGone = !!delStorage && !delStorage.source_exists;
          const srcShared = (delStorage?.source_shared_count || 0) > 0;
          const fullDisabled = isRunning || !delStorage || srcShared;
          const rowStyle = (faded: boolean): CSSProperties => ({ display: "flex", justifyContent: "space-between", alignItems: "center", gap: "1rem", padding: "0.55rem 0.7rem", borderRadius: "8px", background: "#131318", border: "1px solid rgba(255,255,255,0.08)", opacity: faded ? 0.4 : 1 });
          return (
            <div style={{ position: "fixed", inset: 0, zIndex: 10000, background: "rgba(0,0,0,0.85)", backdropFilter: "blur(6px)", display: "flex", alignItems: "center", justifyContent: "center", padding: "1.25rem" }} onClick={() => !delBusy && setDelTarget(null)}>
              <motion.div initial={{ opacity: 0, y: 12 }} animate={{ opacity: 1, y: 0 }} exit={{ opacity: 0 }} onClick={(e) => e.stopPropagation()} style={{ width: "min(480px, 100%)", background: "#121218", border: "1px solid rgba(255,255,255,0.14)", borderRadius: "16px", padding: "1.2rem 1.25rem" }}>
                <div style={{ fontWeight: 800, fontSize: "1.02rem", marginBottom: "0.25rem" }}>Delete task</div>
                <div style={{ fontSize: "0.8rem", color: "#aaa", marginBottom: "0.8rem", wordBreak: "break-all" }}>{delTarget.source_title || delTarget.source_url}</div>
                <div style={{ display: "flex", flexDirection: "column", gap: "0.45rem", fontSize: "0.8rem", marginBottom: "0.9rem" }}>
                  <div style={rowStyle(false)}>
                    <span>Output (clips)</span>
                    <b>{delStorage ? fmtBytes(delStorage.output_size_bytes) : "…"}</b>
                  </div>
                  <div style={rowStyle(srcGone || srcShared)}>
                    <span>Source video</span>
                    <b>
                      {!delStorage ? (
                        <span style={{ display: "inline-flex", alignItems: "center", gap: "0.4rem" }}>
                          <span className="spinner" style={{ width: 12, height: 12, borderWidth: 2 }} />Checking…
                        </span>
                      ) : srcGone ? "Already deleted"
                        : srcShared ? `${fmtBytes(delStorage.source_size_bytes)} — shared with ${delStorage.source_shared_count} other task(s)`
                        : fmtBytes(delStorage.source_size_bytes)}
                    </b>
                  </div>
                </div>
                {isRunning && <div style={{ fontSize: "0.78rem", color: "#f87171", marginBottom: "0.7rem" }}>This task is still processing — cancel it first, then delete.</div>}
                {srcShared && !isRunning && <div style={{ fontSize: "0.78rem", color: "#fbbf24", marginBottom: "0.7rem" }}>Full delete is blocked while the source is shared — delete the other task(s) first, or use Output only.</div>}
                <div style={{ display: "flex", gap: "0.5rem", justifyContent: "flex-end", flexWrap: "wrap" }}>
                  <button type="button" className="btn btn-ghost btn-sm" disabled={!!delBusy} onClick={() => setDelTarget(null)}>Cancel</button>
                  <button type="button" className="btn btn-secondary btn-sm" disabled={!!delBusy || isRunning || !delStorage} onClick={() => deleteTask("output")} style={{ display: "inline-flex", alignItems: "center", gap: "0.4rem" }}>
                    {delBusy === "output" && <span className="spinner" style={{ width: 13, height: 13, borderWidth: 2 }} />}
                    {delBusy === "output" ? "Deleting…" : "Delete output only"}
                  </button>
                  <button type="button" className="btn btn-sm" disabled={!!delBusy || fullDisabled} onClick={() => deleteTask("full")} style={{ background: "#ef4444", color: "#fff", display: "inline-flex", alignItems: "center", gap: "0.4rem", opacity: fullDisabled ? 0.4 : 1 }}>
                    {delBusy === "full" && <span className="spinner" style={{ width: 13, height: 13, borderWidth: 2 }} />}
                    {delBusy === "full" ? "Deleting…" : srcGone ? "Delete task + output" : "Delete everything"}
                  </button>
                </div>
                <div style={{ fontSize: "0.72rem", color: "#888", marginTop: "0.65rem" }}>Output only keeps this History row and the source (Custom crop / re-render still work). Everything also removes the task row{srcGone ? " (source already gone)" : srcShared ? " (source kept until unshared)" : " and the source video"}.</div>
              </motion.div>
            </div>
          );
        })()}
      </AnimatePresence>

      {/* Instant Video Clip Preview Modal (Serivia Inspired) */}
      <AnimatePresence>
        {selectedTask && (
          <div
            style={{
              position: "fixed", inset: 0, zIndex: 9999,
              background: "rgba(0,0,0,0.85)", backdropFilter: "blur(8px)",
              display: "flex", alignItems: "center", justifyContent: "center", padding: "1.5rem",
            }}
            onClick={() => setSelectedTask(null)}
          >
            <motion.div
              initial={{ opacity: 0, scale: 0.95 }}
              animate={{ opacity: 1, scale: 1 }}
              exit={{ opacity: 0, scale: 0.95 }}
              style={{
                background: "#121218",
                border: "1px solid rgba(255,255,255,0.12)",
                borderRadius: "16px",
                width: "100%",
                maxWidth: "750px",
                maxHeight: "85vh",
                overflowY: "auto",
                padding: "1.5rem",
                position: "relative",
              }}
              onClick={(e) => e.stopPropagation()}
            >
              <div style={{ display: "flex", alignItems: "center", justifyContent: "space-between", marginBottom: "1.25rem" }}>
                <div>
                  <h2 style={{ fontSize: "1.1rem", fontWeight: 700, margin: 0, color: "#fff" }}>{selectedTask.title}</h2>
                  <span style={{ fontSize: "0.78rem", color: selectedAccent }}>{selectedTask.clips.length} Clips Generated</span>
                </div>
                <button className="btn btn-ghost btn-icon" onClick={() => setSelectedTask(null)}><X size={18} /></button>
              </div>

              {(selectedTask.status === "error" || selectedTask.status === "failed") && (
                <div style={{ background: "rgba(127,29,29,0.18)", border: "1px solid rgba(239,68,68,0.45)", borderRadius: "12px", padding: "1rem 1.1rem", marginBottom: "1rem" }}>
                  <div style={{ color: "#f87171", fontWeight: 800, fontSize: "0.85rem", marginBottom: "0.35rem" }}>Task failed{typeof selectedTask.progress === "number" && selectedTask.progress > 0 ? ` at ${selectedTask.progress}%` : ""}</div>
                  <pre style={{ whiteSpace: "pre-wrap", wordBreak: "break-word", fontSize: "0.78rem", color: "#fca5a5", maxHeight: "180px", overflow: "auto", margin: 0 }}>{directErrors[selectedTask.id] || selectedTask.errorMessage || selectedTask.progressMessage || "No error detail recorded."}</pre>
                  <div style={{ display: "flex", gap: "0.5rem", marginTop: "0.75rem", flexWrap: "wrap" }}>
                    <button type="button" className="btn btn-sm" disabled={retryingId === selectedTask.id} onClick={() => retryTask(selectedTask)} style={{ background: "#ef4444", color: "#fff", fontWeight: 800, display: "inline-flex", alignItems: "center", gap: "0.4rem" }}>
                      <RefreshCw size={14} /> {retryingId === selectedTask.id ? "Retrying…" : isDirect(selectedTask) ? "Retry analysis (resumes from checkpoints)" : "Retry task"}
                    </button>
                    <Link to={`/task/${selectedTask.id}`} className="btn btn-secondary btn-sm" onClick={() => setSelectedTask(null)}>Open Task Page</Link>
                  </div>
                </div>
              )}
              {(selectedTask.status === "processing" || selectedTask.status === "queued") && (
                <div style={{ background: "#131318", border: "1px solid rgba(255,255,255,0.12)", borderRadius: "12px", padding: "1rem 1.1rem", marginBottom: "1rem" }}>
                  <div style={{ color: "#fff", fontWeight: 800, fontSize: "0.85rem", marginBottom: "0.4rem" }}>Processing… {selectedTask.progress || 0}%</div>
                  <div style={{ background: "#09090c", height: "8px", borderRadius: "4px", overflow: "hidden", marginBottom: "0.4rem" }}>
                    <div style={{ width: `${selectedTask.progress || 0}%`, background: selectedAccent, height: "100%", transition: "width 0.4s ease-out" }} />
                  </div>
                  <div style={{ fontSize: "0.78rem", color: "#aaa" }}>{selectedTask.progressMessage || "Working…"}</div>
                </div>
              )}
              {selectedTask.clips.length === 0 ? (
                <p style={{ color: "#888", fontSize: "0.9rem", textAlign: "center", padding: "2rem 0" }}>{(selectedTask.status === "processing" || selectedTask.status === "queued") ? "Clips will appear here when rendering finishes." : "No clips available for this task."}</p>
              ) : (
                <div style={{ display: "grid", gridTemplateColumns: "repeat(auto-fit, minmax(220px, 1fr))", gap: "1rem" }}>
                  {selectedTask.clips.map(clip => {
                    const fileUrl = api.clipFileUrl(selectedTask.id, clip.id);
                    return (
                      <div key={clip.id} style={{ background: "#09090c", borderRadius: "10px", overflow: "hidden", border: "1px solid rgba(255,255,255,0.08)" }}>
                        <video src={fileUrl} controls style={{ width: "100%", maxHeight: "200px", background: "#000", objectFit: "cover" }} />
                        <div style={{ padding: "0.75rem" }}>
                          <div style={{ fontSize: "0.8rem", fontWeight: 700, color: "#fff", marginBottom: "0.3rem" }}>{clip.hook_title || clip.filename}</div>
                          <div style={{ display: "flex", justifyContent: "space-between", fontSize: "0.72rem", color: "#aaa" }}>
                            <span>{clip.duration.toFixed(1)}s</span>
                            <span style={{ color: selectedAccent, fontWeight: 700 }}>Score: {clip.virality_score}</span>
                          </div>
                          <div style={{ display: "flex", gap: "0.4rem", marginTop: "0.5rem" }}>
                            <a href={fileUrl} download={clip.filename} className="btn btn-primary btn-sm" style={{ display: "inline-flex", alignItems: "center", gap: "0.3rem", flex: 1, justifyContent: "center" }}>
                              <Download size={12} /> Download
                            </a>
                            <button type="button" className="btn btn-secondary btn-sm" style={{ display: "inline-flex", alignItems: "center", gap: "0.3rem" }} onClick={async () => {
                              const link = `${window.location.origin}/tasks/${selectedTask.id}/clips/${clip.id}/file/${clip.filename}`;
                              try { await navigator.clipboard.writeText(link); toast.success("Direct .mp4 link copied (no login needed)"); }
                              catch { toast.error(`Copy failed — link: ${link}`); }
                            }}>
                              <Link2 size={12} /> Copy .mp4 link
                            </button>
                          </div>
                        </div>
                      </div>
                    );
                  })}
                </div>
              )}
            </motion.div>
          </div>
        )}
      </AnimatePresence>
    </div>
  );
}
