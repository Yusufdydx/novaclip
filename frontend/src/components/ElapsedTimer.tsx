import { useEffect, useState, type CSSProperties } from "react";
import { Clock } from "lucide-react";

export interface ElapsedTimerProps {
  from?: string | number | null;
  frozenAt?: string | number | null;
  className?: string;
  style?: CSSProperties;
}

function toMs(v: string | number | null | undefined): number | null {
  if (v === null || v === undefined || v === "") return null;
  if (typeof v === "number") {
    if (!Number.isFinite(v) || v <= 0) return null;
    // Small numbers are epoch seconds; large ones are epoch milliseconds.
    return v < 1e11 ? Math.round(v * 1000) : v;
  }
  const s = v.trim();
  if (!s) return null;
  if (/^\d+(\.\d+)?$/.test(s)) {
    const n = Number(s);
    return n > 0 ? toMs(n) : null;
  }
  // SQLite datetime('now') yields "YYYY-MM-DD HH:MM:SS" in UTC without a zone.
  const sqliteUtc = /^\d{4}-\d{2}-\d{2} \d{2}:\d{2}:\d{2}$/.test(s) ? `${s.replace(" ", "T")}Z` : s;
  const t = Date.parse(sqliteUtc);
  return Number.isNaN(t) ? null : t;
}

export function formatElapsed(totalSeconds: number): string {
  const t = Math.max(0, Math.floor(totalSeconds));
  if (t < 60) return `${t}s`;
  if (t < 3600) {
    const m = Math.floor(t / 60);
    return `${m}m ${String(t % 60).padStart(2, "0")}s`;
  }
  const h = Math.floor(t / 3600);
  const m = Math.floor((t % 3600) / 60);
  return `${h}h ${String(m).padStart(2, "0")}m ${String(t % 60).padStart(2, "0")}s`;
}

export default function ElapsedTimer({ from, frozenAt, className, style }: ElapsedTimerProps) {
  const fromMs = toMs(from);
  const frozenMs = toMs(frozenAt);
  const [now, setNow] = useState(() => Date.now());

  useEffect(() => {
    if (fromMs === null || frozenMs !== null) return;
    setNow(Date.now());
    const iv = setInterval(() => setNow(Date.now()), 1000);
    return () => clearInterval(iv);
  }, [fromMs, frozenMs]);

  if (fromMs === null) return null;
  const endMs = frozenMs ?? now;
  if (frozenMs !== null && endMs < fromMs) return null;

  const label = formatElapsed((endMs - fromMs) / 1000);

  return (
    <span
      className={className}
      style={{
        display: "inline-flex",
        alignItems: "center",
        gap: "0.25rem",
        fontSize: "0.72rem",
        color: "#888",
        fontVariantNumeric: "tabular-nums",
        whiteSpace: "nowrap",
        ...style,
      }}
    >
      <Clock size={12} style={{ flexShrink: 0 }} />
      {label}
    </span>
  );
}
