import { useEffect, useRef, useState } from "react";
import { X, ChevronLeft, ChevronRight, Check } from "lucide-react";

export interface CropFrame {
  label: string;
  url: string;
}

interface Props {
  title: string;
  frames: CropFrame[];
  /** Initial x fraction (0..1 travel) per frame. */
  initialX?: number[];
  /** Output aspect w/h (default 9:16). */
  aspect?: number;
  saving?: boolean;
  onSave: (xs: number[]) => void;
  onClose: () => void;
}

/**
 * Fullscreen drag-to-place crop UI: shows a SOURCE-video screenshot and a
 * draggable output-aspect rectangle (default 9:16 vertical) over it.
 * One x position per screenshot moment; Save returns all of them.
 */
export default function CropDragModal({ title, frames, initialX, aspect = 9 / 16, saving, onSave, onClose }: Props) {
  const [idx, setIdx] = useState(0);
  const [xs, setXs] = useState<number[]>(() => frames.map((_, i) => initialX?.[i] ?? 0.5));
  const [loaded, setLoaded] = useState<Record<number, boolean>>({});
  const [failed, setFailed] = useState<Record<number, boolean>>({});
  const [stage, setStage] = useState({ w: 0, h: 0 });
  const stageRef = useRef<HTMLDivElement>(null);
  const drag = useRef<{ startX: number; startFrac: number } | null>(null);

  useEffect(() => {
    const measure = () => {
      const el = stageRef.current;
      if (el) setStage({ w: el.clientWidth, h: el.clientHeight });
    };
    measure();
    window.addEventListener("resize", measure);
    return () => window.removeEventListener("resize", measure);
  }, [idx]);

  const boxW = Math.min(stage.w || 1, (stage.h || 0) * aspect) || 1;
  const travel = Math.max(1, stage.w - boxW);
  const xFrac = xs[idx] ?? 0.5;
  const left = xFrac * travel;

  const setXFromClientX = (clientX: number) => {
    const el = stageRef.current;
    if (!el) return;
    const rect = el.getBoundingClientRect();
    const center = clientX - rect.left;
    const frac = (center - boxW / 2) / travel;
    setXs((prev) => prev.map((v, i) => (i === idx ? Math.min(1, Math.max(0, frac)) : v)));
  };

  const onPointerDown = (e: React.PointerEvent) => {
    (e.target as HTMLElement).setPointerCapture?.(e.pointerId);
    drag.current = { startX: e.clientX, startFrac: xFrac };
    setXFromClientX(e.clientX);
  };
  const onPointerMove = (e: React.PointerEvent) => {
    if (!drag.current) return;
    const frac = drag.current.startFrac + (e.clientX - drag.current.startX) / travel;
    setXs((prev) => prev.map((v, i) => (i === idx ? Math.min(1, Math.max(0, frac)) : v)));
  };
  const endDrag = () => { drag.current = null; };

  const frame = frames[idx];
  const isLoaded = !!loaded[idx];
  const isFailed = !!failed[idx];

  return (
    <div
      style={{ position: "fixed", inset: 0, zIndex: 10000, background: "rgba(0,0,0,0.9)", display: "flex", flexDirection: "column", alignItems: "center", justifyContent: "center", padding: "1rem" }}
      onClick={onClose}
    >
      <div
        style={{ width: "min(1000px, 100%)", maxHeight: "92vh", overflowY: "auto", background: "#121218", border: "1px solid rgba(255,255,255,0.15)", borderRadius: "16px", padding: "1.1rem 1.2rem" }}
        onClick={(e) => e.stopPropagation()}
      >
        <div style={{ display: "flex", alignItems: "center", justifyContent: "space-between", marginBottom: "0.4rem" }}>
          <div>
            <div style={{ fontWeight: 800, color: "#fff", fontSize: "1rem" }}>{title}</div>
            <div style={{ fontSize: "0.78rem", color: "#aaa" }}>Drag the 9:16 box over the person in each moment — Save re-renders with these positions.</div>
          </div>
          <button type="button" className="btn btn-ghost btn-icon" onClick={onClose} aria-label="Cancel"><X size={18} /></button>
        </div>

        <div style={{ display: "flex", alignItems: "center", gap: "0.5rem", margin: "0.5rem 0" }}>
          <button type="button" className="btn btn-ghost btn-sm" disabled={idx === 0} onClick={() => setIdx(idx - 1)}><ChevronLeft size={14} /> Prev moment</button>
          <div style={{ display: "flex", gap: "0.35rem", flex: 1, justifyContent: "center" }}>
            {frames.map((f, i) => (
              <button key={i} type="button" className="btn btn-sm" onClick={() => setIdx(i)} style={{ background: i === idx ? "#22d3ee" : "#131318", color: i === idx ? "#000" : "#ccc", border: "1px solid rgba(255,255,255,0.15)", fontWeight: 700 }}>
                {f.label}
              </button>
            ))}
          </div>
          <button type="button" className="btn btn-ghost btn-sm" disabled={idx === frames.length - 1} onClick={() => setIdx(idx + 1)}>Next moment <ChevronRight size={14} /></button>
        </div>

        <div
          ref={stageRef}
          onPointerDown={onPointerDown}
          onPointerMove={onPointerMove}
          onPointerUp={endDrag}
          onPointerCancel={endDrag}
          style={{ position: "relative", width: "100%", borderRadius: "10px", overflow: "hidden", background: "#000", touchAction: "none", cursor: "grab", userSelect: "none" }}
        >
          <img
            key={frame.url}
            src={frame.url}
            alt={frame.label}
            draggable={false}
            onLoad={() => { setLoaded((p) => ({ ...p, [idx]: true })); const el = stageRef.current; if (el) setStage({ w: el.clientWidth, h: el.clientHeight }); }}
            onError={() => setFailed((p) => ({ ...p, [idx]: true }))}
            style={{ display: "block", width: "100%", height: "auto", maxHeight: "62vh", objectFit: "contain", background: "#000" }}
          />
          {isLoaded && !isFailed && (
            <div
              style={{
                position: "absolute", top: 0, height: "100%", width: boxW, left,
                border: "2px solid #22d3ee", borderRadius: "6px", boxSizing: "border-box",
                boxShadow: "0 0 0 9999px rgba(0,0,0,0.55)", cursor: "grab", touchAction: "none",
              }}
            >
              <div style={{ position: "absolute", top: "50%", left: "50%", transform: "translate(-50%,-50%)", color: "#22d3ee", fontSize: "0.68rem", fontWeight: 800, background: "rgba(0,0,0,0.6)", padding: "0.15rem 0.45rem", borderRadius: "999px", pointerEvents: "none", whiteSpace: "nowrap" }}>
                9:16 export
              </div>
            </div>
          )}
          {!isLoaded && !isFailed && (
            <div style={{ position: "absolute", inset: 0, display: "flex", flexDirection: "column", gap: "0.6rem", alignItems: "center", justifyContent: "center", color: "#ccc", fontSize: "0.85rem", background: "rgba(0,0,0,0.55)" }}>
              <span className="spinner" style={{ width: 26, height: 26, borderWidth: 3 }} />
              Loading source frame…
            </div>
          )}
          {isFailed && (
            <div style={{ position: "absolute", inset: 0, display: "flex", alignItems: "center", justifyContent: "center", color: "#f87171", fontSize: "0.85rem", background: "rgba(0,0,0,0.75)", padding: "1rem", textAlign: "center" }}>
              Couldn't load this source frame — the original source video may no longer be on the server. Close and use L / C / R instead.
            </div>
          )}
        </div>

        <div style={{ display: "flex", gap: "0.5rem", justifyContent: "flex-end", marginTop: "0.9rem" }}>
          <button type="button" className="btn btn-ghost btn-sm" onClick={onClose}>Cancel</button>
          <button
            type="button"
            className="btn btn-primary btn-sm"
            disabled={saving || !isLoaded || isFailed}
            onClick={() => onSave(xs)}
            style={{ background: "#22d3ee", color: "#000", fontWeight: 800, display: "inline-flex", alignItems: "center", gap: "0.4rem" }}
          >
            {saving ? <span className="spinner" style={{ width: 14, height: 14, borderWidth: 2, borderColor: "#000", borderTopColor: "transparent" }} /> : <Check size={14} />}
            {saving ? "Saving & re-rendering…" : `Save positions (${frames.length} moments)`}
          </button>
        </div>
      </div>
    </div>
  );
}
