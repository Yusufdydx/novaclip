import { useState, useEffect } from "react";
import { Link, useLocation } from "react-router-dom";
import { History, Settings, Github, Scissors, Film, Wand2, Megaphone, Youtube, Mic, Clapperboard, Menu, X } from "lucide-react";
import { SettingsModal } from "./SettingsModal";
import { GitHubStars } from "./GitHubStars";

type Mode = "clipper" | "studio" | "novaedit" | "repurpose" | "youtube" | "narrate" | "design";

export default function Nav() {
  const [settingsOpen, setSettingsOpen] = useState(false);
  const [mobileOpen, setMobileOpen] = useState(false);
  const location = useLocation();
  const historyActive = location.pathname === "/history";
  const [mode, setMode] = useState<Mode>(() => {
    if (location.pathname === "/studio") return "studio";
    if (location.pathname === "/novaedit") return "novaedit";
    if (location.pathname === "/repurpose") return "repurpose";
    if (location.pathname === "/narration") return "narrate";
    if (location.pathname === "/design") return "design";
    if (location.pathname === "/youtube") return "youtube";
    return "clipper";
  });
  const [studioBroll, setStudioBroll] = useState<"stock" | "ai" | "ai-shorts">(() => {
    const v = sessionStorage.getItem("nova_studio_mode");
    if (v === "ai") return "ai";
    if (v === "ai-shorts") return "ai-shorts";
    return "stock";
  });

  useEffect(() => {
    const syncMode = () => {
      if (location.pathname === "/studio") {
      setMode("studio");
      } else if (location.pathname === "/novaedit") {
      setMode("novaedit");
      } else if (location.pathname === "/repurpose") {
      setMode("repurpose");
      } else if (location.pathname === "/narration") {
      setMode("narrate");
      } else if (location.pathname === "/design") {
      setMode("design");
      } else if (location.pathname === "/youtube") {
      setMode("youtube");
      } else if (location.pathname.startsWith("/task/")) {
      const t = sessionStorage.getItem("nova_last_task_type");
      setMode(t === "studio" ? "studio" : t === "agentic" ? "novaedit" : t === "repurpose" ? "repurpose" : "clipper");
      } else if (location.pathname !== "/history") {
      setMode("clipper");
      }
    };
    const syncStudioBroll = () => {
      const v = sessionStorage.getItem("nova_studio_mode");
      if (v === "ai") setStudioBroll("ai");
      else if (v === "ai-shorts") setStudioBroll("ai-shorts");
      else setStudioBroll("stock");
    };

    syncMode();
    syncStudioBroll();
    window.addEventListener("nova-task-type-change", syncMode);
    window.addEventListener("nova-studio-mode-change", syncStudioBroll);
    return () => {
      window.removeEventListener("nova-task-type-change", syncMode);
      window.removeEventListener("nova-studio-mode-change", syncStudioBroll);
    };
  }, [location.pathname]);

  useEffect(() => { setMobileOpen(false); }, [location.pathname]);

  const tabStyle = (tab: Mode) => {
    const active = !historyActive && mode === tab;
    const colors = {
      clipper: { background: "var(--accent)", color: "#000", glow: "rgba(255,224,0,0.22)" },
      novaedit: { background: "#22d3ee", color: "#001014", glow: "rgba(34,211,238,0.22)" },
      studio: studioBroll === "ai" ? { background: "#d946ef", color: "#fff", glow: "rgba(217,70,239,0.28)" } : studioBroll === "ai-shorts" ? { background: "#a855f7", color: "#fff", glow: "rgba(168,85,247,0.28)" } : { background: "#8b5cf6", color: "#fff", glow: "rgba(139,92,246,0.28)" },
      repurpose: { background: "#f43f5e", color: "#fff", glow: "rgba(244,63,94,0.28)" },
      youtube: { background: "#ef4444", color: "#fff", glow: "rgba(239,68,68,0.35)" },
      narrate: { background: "#10b981", color: "#fff", glow: "rgba(16,185,129,0.28)" },
      design: { background: "#22d3ee", color: "#001014", glow: "rgba(34,211,238,0.28)" },
    }[tab];

    return {
      padding: "0.35rem 0.75rem",
      borderRadius: "8px",
      fontSize: "0.78rem",
      fontWeight: 800,
      textDecoration: "none",
      display: "flex",
      alignItems: "center",
      gap: "0.4rem",
      background: active ? colors.background : "transparent",
      color: active ? colors.color : "#aaa",
      boxShadow: active ? `0 0 14px ${colors.glow}` : "none",
      transition: "all 0.15s",
    } as const;
  };

  return (
    <>
      <nav className="nav">
        <div className="nav-inner">
          <div style={{ display: "flex", alignItems: "center", gap: "1.75rem" }}>
            <button type="button" className="nav-hamburger" aria-label={mobileOpen ? "Close menu" : "Open menu"} aria-expanded={mobileOpen} onClick={() => setMobileOpen((o) => !o)}>
              {mobileOpen ? <X size={20} /> : <Menu size={20} />}
            </button>
            <Link to="/" className="nav-logo" style={{ display: "flex", alignItems: "center", gap: "0.6rem", marginLeft: "-0.85rem" }} onClick={() => setMobileOpen(false)}>
              <img
                src="/logo.jpg?v=2"
                alt="NovaClip Logo"
                style={{
                  width: 38,
                  height: 38,
                  borderRadius: "10px",
                  objectFit: "cover",
                  boxShadow: "0 0 14px rgba(255, 224, 0, 0.25)",
                }}
              />
              <span>Nova<span>Clip</span></span>
            </Link>

            {/* Mode Switcher Pill (desktop; moves into the hamburger drawer on mobile) */}
            <div className="nav-mode-switcher" style={{ display: "flex", background: "#0c0c0f", padding: "0.2rem", borderRadius: "10px", border: "1px solid rgba(255,255,255,0.08)" }}>
              <Link to="/" style={tabStyle("clipper")}>
                <Scissors size={14} /> Nova Clipper
              </Link>
              <Link to="/studio" style={tabStyle("studio")}>
                <Film size={14} /> Nova Studio
              </Link>
              <Link to="/novaedit" style={tabStyle("novaedit")}>
                <Wand2 size={14} /> Nova Edit
              </Link>
              <Link to="/repurpose" style={tabStyle("repurpose")}>
                <Megaphone size={14} /> Nova Repurpose
              </Link>
              <Link to="/youtube" style={tabStyle("youtube")}>
                <Youtube size={14} /> YouTube Studio
              </Link>
              <Link to="/narration" style={tabStyle("narrate")}>
                <Mic size={14} /> Narrate
              </Link>
              <Link to="/design" style={tabStyle("design")}>
                <Clapperboard size={14} /> Design
              </Link>
            </div>
          </div>

          <div className="nav-actions" style={{ display: "flex", gap: "0.5rem", alignItems: "center" }}>
            <button
              className="btn btn-ghost btn-sm"
              data-open-settings
              onClick={() => setSettingsOpen(true)}
              title="Settings & API Keys"
            >
              <Settings size={15} /> Settings
            </button>
            <Link
              to="/history"
              className="btn btn-ghost btn-sm"
              style={{
                background: historyActive ? "rgba(255,255,255,0.12)" : undefined,
                color: historyActive ? "#fff" : undefined,
                border: historyActive ? "1px solid rgba(255,255,255,0.28)" : undefined,
                boxShadow: historyActive ? "0 0 14px rgba(255,255,255,0.16)" : "none",
              }}
            >
              <History size={15} /> History
            </Link>
            <a href="https://github.com/samolubukun/NovaClip" target="_blank" rel="noopener noreferrer" className="btn btn-secondary btn-sm" style={{ display: "flex", alignItems: "center", gap: "0.4rem" }}>
              <Github size={15} /> GitHub
              <GitHubStars />
            </a>
          </div>
        </div>
      </nav>

      {mobileOpen && (
        <>
          <div className="nav-backdrop" onClick={() => setMobileOpen(false)} />
          <aside className="nav-drawer" aria-label="Site menu">
            {([
              { to: "/", tab: "clipper" as Mode, label: "Nova Clipper", Icon: Scissors },
              { to: "/studio", tab: "studio" as Mode, label: "Nova Studio", Icon: Film },
              { to: "/novaedit", tab: "novaedit" as Mode, label: "Nova Edit", Icon: Wand2 },
              { to: "/repurpose", tab: "repurpose" as Mode, label: "Nova Repurpose", Icon: Megaphone },
              { to: "/youtube", tab: "youtube" as Mode, label: "YouTube Studio", Icon: Youtube },
              { to: "/narration", tab: "narrate" as Mode, label: "Narrate", Icon: Mic },
              { to: "/design", tab: "design" as Mode, label: "Design", Icon: Clapperboard },
            ]).map((m) => (
              <Link key={m.tab} to={m.to} onClick={() => setMobileOpen(false)} style={{ ...tabStyle(m.tab), width: "100%", justifyContent: "flex-start", padding: "0.6rem 0.75rem", fontSize: "0.85rem" }}>
                <m.Icon size={16} /> {m.label}
              </Link>
            ))}
            <div className="nav-drawer-divider" />
            <button type="button" className="nav-drawer-action" onClick={() => { setMobileOpen(false); setSettingsOpen(true); }}>
              <Settings size={16} /> Settings
            </button>
            <Link to="/history" onClick={() => setMobileOpen(false)} className="nav-drawer-action" style={{ background: historyActive ? "rgba(255,255,255,0.12)" : undefined, color: historyActive ? "#fff" : undefined }}>
              <History size={16} /> History
            </Link>
            <a href="https://github.com/samolubukun/NovaClip" target="_blank" rel="noopener noreferrer" className="nav-drawer-action">
              <Github size={16} /> GitHub <GitHubStars />
            </a>
          </aside>
        </>
      )}

      <SettingsModal isOpen={settingsOpen} onClose={() => setSettingsOpen(false)} />
    </>
  );
}
