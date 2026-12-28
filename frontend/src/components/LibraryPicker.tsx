import { useEffect, useRef, useState } from "react";
import { Film, Search, X } from "lucide-react";
import { API_BASE } from "../lib/api";

export interface LibraryClip {
  clip_id: string;
  task_id: string;
  title: string;
  hook_title?: string | null;
  duration: number;
  source_type: string;
  status: string;
}

interface Props {
  mode: "multiple" | "single";
  /** Selected clip_ids (controlled). */
  value: string[];
  onChange: (clipIds: string[], clips: LibraryClip[]) => void;
  placeholder?: string;
}

/**
 * Searchable picker over already-generated clips from all undeleted jobs.
 * Live search (debounced) on source title + hook title.
 */
export default function LibraryPicker({ mode, value, onChange, placeholder }: Props) {
  const [query, setQuery] = useState("");
  const [items, setItems] = useState<LibraryClip[]>([]);
  const [selectedClips, setSelectedClips] = useState<Record<string, LibraryClip>>({});
  const [loading, setLoading] = useState(false);
  const debounce = useRef<ReturnType<typeof setTimeout> | null>(null);

  useEffect(() => {
    if (debounce.current) clearTimeout(debounce.current);
    debounce.current = setTimeout(async () => {
      setLoading(true);
      try {
        const r = await fetch(`${API_BASE}/library/clips?q=${encodeURIComponent(query)}&limit=100`);
        const d = await r.json();
        setItems(d.clips || []);
      } catch {
        setItems([]);
      }
      setLoading(false);
    }, 300);
    return () => {
      if (debounce.current) clearTimeout(debounce.current);
    };
  }, [query]);

  const toggle = (clip: LibraryClip) => {
    if (mode === "single") {
      setSelectedClips({ [clip.clip_id]: clip });
      onChange([clip.clip_id], [clip]);
      return;
    }
    setSelectedClips((prev) => {
      const next = { ...prev };
      if (next[clip.clip_id]) delete next[clip.clip_id];
      else next[clip.clip_id] = clip;
      const ids = Object.keys(next);
      onChange(ids, ids.map((id) => next[id]));
      return next;
    });
  };

  const remove = (clipId: string) => {
    setSelectedClips((prev) => {
      const next = { ...prev };
      delete next[clipId];
      const ids = Object.keys(next);
      onChange(ids, ids.map((id) => next[id]));
      return next;
    });
  };

  const label = (c: LibraryClip) => c.hook_title || c.title || c.clip_id;

  return (
    <div>
      <div style={{ position: "relative", marginBottom: "0.5rem" }}>
        <Search size={14} style={{ position: "absolute", left: 10, top: "50%", transform: "translateY(-50%)", color: "#777" }} />
        <input
          className="input"
          value={query}
          onChange={(e) => setQuery(e.target.value)}
          placeholder={placeholder || "Search your existing clips by title…"}
          style={{ width: "100%", paddingLeft: 32, fontSize: "0.85rem" }}
        />
      </div>

      {Object.keys(selectedClips).length > 0 && (
        <div style={{ display: "flex", flexWrap: "wrap", gap: "0.35rem", marginBottom: "0.5rem" }}>
          {Object.values(selectedClips).map((c) => (
            <span key={c.clip_id} style={{ display: "inline-flex", alignItems: "center", gap: "0.3rem", background: "rgba(34,211,238,0.12)", border: "1px solid rgba(34,211,238,0.4)", color: "#22d3ee", borderRadius: "999px", padding: "0.15rem 0.3rem 0.15rem 0.6rem", fontSize: "0.72rem", fontWeight: 700 }}>
              {label(c)}
              <button type="button" onClick={() => remove(c.clip_id)} style={{ background: "none", border: "none", color: "#22d3ee", cursor: "pointer", display: "flex", padding: 0 }}>
                <X size={12} />
              </button>
            </span>
          ))}
        </div>
      )}

      <div style={{ maxHeight: "220px", overflowY: "auto", display: "flex", flexDirection: "column", gap: "0.35rem" }}>
        {loading && <div style={{ fontSize: "0.78rem", color: "#888" }}>Searching…</div>}
        {!loading && items.length === 0 && (
          <div style={{ fontSize: "0.78rem", color: "#888" }}>No clips found. Create clips first in Nova Clipper.</div>
        )}
        {items.map((c) => {
          const active = !!selectedClips[c.clip_id] || value.includes(c.clip_id);
          return (
            <button
              key={c.clip_id}
              type="button"
              onClick={() => toggle(c)}
              style={{
                display: "flex", alignItems: "center", gap: "0.5rem", textAlign: "left",
                background: active ? "rgba(34,211,238,0.12)" : "#131318",
                border: `1px solid ${active ? "rgba(34,211,238,0.5)" : "rgba(255,255,255,0.08)"}`,
                borderRadius: "8px", padding: "0.45rem 0.6rem", cursor: "pointer", color: "#fff",
              }}
            >
              <Film size={14} color="#22d3ee" style={{ flexShrink: 0 }} />
              <span style={{ flex: 1, minWidth: 0 }}>
                <span style={{ display: "block", fontSize: "0.78rem", fontWeight: 700, overflow: "hidden", textOverflow: "ellipsis", whiteSpace: "nowrap" }}>{label(c)}</span>
                {c.hook_title && <span style={{ display: "block", fontSize: "0.68rem", color: "#888", overflow: "hidden", textOverflow: "ellipsis", whiteSpace: "nowrap" }}>{c.title}</span>}
              </span>
              <span style={{ fontSize: "0.68rem", color: "#888", flexShrink: 0 }}>{Math.round(c.duration)}s</span>
            </button>
          );
        })}
      </div>
    </div>
  );
}
