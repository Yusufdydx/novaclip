import { useRef, useState } from "react";
import { X, Check, Move } from "lucide-react";

interface Props {
  aspectRatio: string;
  x: number;
  y: number;
  onSave: (x: number, y: number) => void;
  onClose: () => void;
}

export default function CaptionPositionDrag({ aspectRatio, x, y, onSave, onClose }: Props) {
  const [pos, setPos] = useState({ x, y });
  const stageRef = useRef<HTMLDivElement>(null);
  const dragging = useRef(false);

  const [aw, ah] = aspectRatio.split(":").map(Number);
  const ratio = aw && ah ? aw / ah : 9 / 16;

  const updateFromClient = (clientX: number, clientY: number) => {
    const el = stageRef.current;
    if (!el) return;
    const r = el.getBoundingClientRect();
    const nx = Math.min(0.95, Math.max(0.05, (clientX - r.left) / r.width));
    const ny = Math.min(0.95, Math.max(0.05, (clientY - r.top) / r.height));
    setPos({ x: nx, y: ny });
  };

  return (
    <div
      style={{
        position: "fixed", inset: 0, zIndex: 10000, background: "rgba(0,0,0,0.85)",
        backdropFilter: "blur(6px)", display: "flex", flexDirection: "column",
        alignItems: "center", justifyContent: "center", padding: "1rem",
      }}
      onClick={onClose}
    >
      <div
        style={{ width: "100%", maxWidth: ratio >= 1 ? "860px" : "420px", display: "flex", justifyContent: "space-between", alignItems: "center", marginBottom: "0.75rem" }}
        onClick={(e) => e.stopPropagation()}
      >
        <div style={{ color: "#fff", fontWeight: 800, fontSize: "0.95rem", display: "flex", alignItems: "center", gap: "0.5rem" }}>
          <Move size={16} color="var(--accent, #FFE000)" />
          Drag caption position ({aspectRatio})
        </div>
        <button
          type="button"
          onClick={onClose}
          title="Cancel"
          style={{ background: "rgba(239,68,68,0.15)", border: "1px solid rgba(239,68,68,0.4)", color: "#ef4444", borderRadius: "8px", padding: "0.35rem", cursor: "pointer", display: "flex" }}
        >
          <X size={16} />
        </button>
      </div>

      <div
        ref={stageRef}
        onClick={(e) => e.stopPropagation()}
        onPointerDown={(e) => { dragging.current = true; updateFromClient(e.clientX, e.clientY); }}
        onPointerMove={(e) => { if (dragging.current) updateFromClient(e.clientX, e.clientY); }}
        onPointerUp={() => { dragging.current = false; }}
        onPointerLeave={() => { dragging.current = false; }}
        style={{
          aspectRatio: `${aw} / ${ah}`,
          height: ratio >= 1 ? "auto" : "min(72vh, 640px)",
          width: ratio >= 1 ? "min(92vw, 860px)" : "auto",
          maxWidth: "92vw",
          background: "linear-gradient(160deg, #23232e 0%, #101016 70%)",
          border: "2px dashed rgba(255,255,255,0.35)",
          borderRadius: "12px",
          position: "relative",
          touchAction: "none",
          cursor: "grab",
          userSelect: "none",
        }}
      >
        <div style={{ position: "absolute", inset: 0, display: "flex", alignItems: "center", justifyContent: "center", color: "#555", fontSize: "0.8rem", fontWeight: 700, pointerEvents: "none" }}>
          VIDEO PREVIEW ({aspectRatio})
        </div>
        <div
          style={{
            position: "absolute",
            left: `${pos.x * 100}%`,
            top: `${pos.y * 100}%`,
            transform: "translate(-50%, -50%)",
            background: "rgba(0,0,0,0.75)",
            color: "#fff",
            fontWeight: 900,
            fontSize: "clamp(0.7rem, 1.6vw, 1rem)",
            padding: "0.3rem 0.6rem",
            borderRadius: "6px",
            border: "2px solid var(--accent, #FFE000)",
            whiteSpace: "nowrap",
            pointerEvents: "none",
          }}
        >
          Caption preview text
        </div>
      </div>

      <div style={{ display: "flex", gap: "0.5rem", marginTop: "1rem" }} onClick={(e) => e.stopPropagation()}>
        <button type="button" className="btn btn-secondary btn-sm" onClick={onClose}>Cancel</button>
        <button
          type="button"
          className="btn btn-primary btn-sm"
          onClick={() => onSave(pos.x, pos.y)}
          style={{ display: "flex", alignItems: "center", gap: "0.4rem", background: "var(--accent)", color: "#000", fontWeight: 700 }}
        >
          <Check size={15} /> Save Position ({Math.round(pos.x * 100)}%, {Math.round(pos.y * 100)}%)
        </button>
      </div>
    </div>
  );
}
