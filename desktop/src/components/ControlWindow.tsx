import { useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { getCurrentWindow } from "@tauri-apps/api/window";
import type { Target } from "../lib/types";
import { useApp } from "../lib/app-context";
import Session, {
  type SessionHandle,
  type SessionStats,
  PRESET_LABEL,
  CODEC_LABEL,
} from "./Session";
import SessionMenu, { type MenuState } from "./SessionMenu";
import TermTab from "./TermTab";
import FileTab from "./FileTab";

function TermIcon() {
  return (
    <svg width="12" height="12" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2.2" strokeLinecap="round" strokeLinejoin="round">
      <path d="M5 7l4 5-4 5" />
      <path d="M12 17h7" />
    </svg>
  );
}

function FolderIcon() {
  return (
    <svg width="12" height="12" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2" strokeLinejoin="round">
      <path d="M3 7a2 2 0 0 1 2-2h4l2 2h8a2 2 0 0 1 2 2v9a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2z" />
    </svg>
  );
}

function CloseIcon() {
  return (
    <svg width="12" height="12" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2.4" strokeLinecap="round">
      <path d="M6 6l12 12M18 6L6 18" />
    </svg>
  );
}

function formatRate(kbps: number) {
  return kbps >= 1000 ? `${(kbps / 1000).toFixed(1)} Mbps` : `${kbps} kbps`;
}

type Confirm =
  | { kind: "tab"; id: number }
  | { kind: "window" }
  | null;

export default function ControlWindow() {
  const { settings, t } = useApp();
  const settingsRef = useRef(settings);
  settingsRef.current = settings;

  const [sessions, setSessions] = useState<Target[]>(() => window.__XREMOTE_SESSIONS__ ?? []);
  const [activeId, setActiveId] = useState<number | null>(
    () => window.__XREMOTE_SESSIONS__?.[0]?.id ?? null
  );
  const [statuses, setStatuses] = useState<Record<number, MenuState>>({});
  const [stats, setStats] = useState<Record<number, SessionStats>>({});
  const [hover, setHover] = useState<{ id: number; left: number; top: number } | null>(null);
  const [confirm, setConfirm] = useState<Confirm>(null);
  const [menuOpen, setMenuOpen] = useState(false);
  const [maximized, setMaximized] = useState(false);
  // 确认弹窗或右上角菜单展开时，暂停向被控端转发输入
  const inputBlocked = confirm !== null || menuOpen;
  const refs = useRef<Record<number, SessionHandle>>({});
  const wrapRef = useRef<HTMLDivElement | null>(null);

  useEffect(() => {
    const unChanged = listen<Target[]>("sessions-changed", (e) => {
      setSessions(e.payload);
      setActiveId((cur) =>
        cur != null && e.payload.some((s) => s.id === cur) ? cur : e.payload[0]?.id ?? null
      );
    });
    const unFocus = listen<number>("focus-session", (e) => {
      setActiveId(e.payload);
    });
    return () => {
      unChanged.then((f) => f());
      unFocus.then((f) => f());
    };
  }, []);

  useEffect(() => {
    let un: (() => void) | undefined;
    getCurrentWindow()
      .onCloseRequested((event) => {
        if (settingsRef.current?.confirmClose) {
          event.preventDefault();
          setConfirm({ kind: "window" });
        }
      })
      .then((f) => {
        un = f;
      })
      .catch(() => {});
    return () => {
      un?.();
    };
  }, []);

  useEffect(() => {
    const win = getCurrentWindow();
    win.isMaximized().then(setMaximized).catch(() => {});
    const un = win.onResized(() => {
      win.isMaximized().then(setMaximized).catch(() => {});
    });
    return () => {
      un.then((f) => f()).catch(() => {});
    };
  }, []);

  useEffect(() => {
    const s = sessions.find((x) => x.id === activeId);
    getCurrentWindow()
      .setTitle(s ? `${s.label} - X远控` : "X远控")
      .catch(() => {});
  }, [sessions, activeId]);

  function openFiles(s: Target) {
    invoke("open_files", {
      url: s.url,
      password: s.password,
      label: s.label,
      name: s.name,
    }).catch(console.error);
  }

  function doRemove(id: number) {
    invoke("remove_session", { id }).catch(console.error);
  }

  function closeSession(id: number) {
    // 还有别的标签页时直接关闭；关闭最后一个标签页才二次确认
    const lastOne = sessions.length <= 1;
    if (settingsRef.current?.confirmClose && lastOne) {
      setConfirm({ kind: "tab", id });
      return;
    }
    doRemove(id);
  }

  function confirmYes() {
    const c = confirm;
    setConfirm(null);
    if (!c) return;
    if (c.kind === "window") getCurrentWindow().destroy();
    else doRemove(c.id);
  }

  function handleStatus(id: number, st: MenuState) {
    setStatuses((m) => (m[id] === st ? m : { ...m, [id]: st }));
  }

  function onTabEnter(id: number, e: React.MouseEvent<HTMLDivElement>) {
    const wr = wrapRef.current?.getBoundingClientRect();
    if (!wr) return;
    const tr = e.currentTarget.getBoundingClientRect();
    const left = Math.max(0, Math.min(tr.left - wr.left, wr.width - 190));
    setHover({ id, left, top: tr.bottom - wr.top + 5 });
  }

  const tip = hover ? stats[hover.id] : null;
  const hovered = hover ? sessions.find((s) => s.id === hover.id) ?? null : null;
  const activeLabel = sessions.find((s) => s.id === activeId)?.label;

  return (
    <div className="control">
      <header className="titlebar" data-tauri-drag-region>
        <span className="titlebar-title" data-tauri-drag-region>
          {activeLabel ? `${activeLabel} - X远控` : "X远控"}
        </span>
        <div className="titlebar-btns">
          <button
            className="tb-btn"
            title={t("最小化")}
            onClick={() => getCurrentWindow().minimize().catch(console.error)}
          >
            <svg width="14" height="14" viewBox="0 0 10 10" fill="none">
              <path d="M1.5 5h7" stroke="currentColor" strokeWidth="1.2" strokeLinecap="round" />
            </svg>
          </button>
          <button
            className="tb-btn"
            title={t("最大化")}
            onClick={() => getCurrentWindow().toggleMaximize().catch(console.error)}
          >
            {maximized ? (
              <svg width="14" height="14" viewBox="0 0 10 10" fill="none">
                <path
                  d="M3 3h5v5H3zM2 2h5v1M2 2v5h1"
                  stroke="currentColor"
                  strokeWidth="1.1"
                  strokeLinejoin="round"
                />
              </svg>
            ) : (
              <svg width="14" height="14" viewBox="0 0 10 10" fill="none">
                <rect x="2" y="2" width="6" height="6" rx="1" stroke="currentColor" strokeWidth="1.1" />
              </svg>
            )}
          </button>
          <button
            className="tb-btn close"
            title={t("关闭")}
            onClick={() => getCurrentWindow().close().catch(console.error)}
          >
            <svg width="14" height="14" viewBox="0 0 10 10" fill="none">
              <path
                d="M1.8 1.8l6.4 6.4M8.2 1.8L1.8 8.2"
                stroke="currentColor"
                strokeWidth="1.2"
                strokeLinecap="round"
              />
            </svg>
          </button>
        </div>
      </header>
      <div className="tabbar-wrap" ref={wrapRef}>
        <div className="tabbar">
          {sessions.map((s) => (
            <div
              key={s.id}
              className={"tab" + (s.id === activeId ? " active" : "")}
              onClick={() => setActiveId(s.id)}
              onMouseEnter={(e) => onTabEnter(s.id, e)}
              onMouseLeave={() => setHover(null)}
            >
              {s.kind === "term" ? (
                <span className="tab-kind">
                  <TermIcon />
                </span>
              ) : s.kind === "files" ? (
                <span className="tab-kind">
                  <FolderIcon />
                </span>
              ) : (
                <span className="tab-dot" />
              )}
              <span className="tab-label">{s.label}</span>
              <button
                className="tab-close"
                onClick={(e) => {
                  e.stopPropagation();
                  closeSession(s.id);
                }}
              >
                <CloseIcon />
              </button>
            </div>
          ))}
        </div>
        {hover && (
          <div className="tab-tip" style={{ left: hover.left, top: hover.top }}>
            <div className="tip-row">
              <span>{t("设备名")}</span>
              <span>{hovered?.label || "--"}</span>
            </div>
            <div className="tip-row">
              <span>{t("地址")}</span>
              <span>{hovered?.url || "--"}</span>
            </div>
            <div className="tip-row">
              <span>{t("分辨率")}</span>
              <span>{tip && tip.width ? `${tip.width} × ${tip.height}` : "--"}</span>
            </div>
            <div className="tip-row">
              <span>{t("帧率")}</span>
              <span>{tip ? `${tip.fps} fps` : "--"}</span>
            </div>
            <div className="tip-row">
              <span>{t("码率")}</span>
              <span>{tip ? formatRate(tip.kbps) : "--"}</span>
            </div>
            <div className="tip-row">
              <span>{t("网络延迟")}</span>
              <span>{tip && tip.latency > 0 ? `${tip.latency} ms` : "--"}</span>
            </div>
            <div className="tip-row">
              <span>{t("画质")}</span>
              <span>
                {statuses[hover.id]
                  ? t(PRESET_LABEL[statuses[hover.id].preset] || statuses[hover.id].preset)
                  : "--"}
              </span>
            </div>
            <div className="tip-row">
              <span>{t("编码方式")}</span>
              <span>
                {statuses[hover.id]
                  ? t(CODEC_LABEL[statuses[hover.id].codec] || statuses[hover.id].codec)
                  : "--"}
              </span>
            </div>
          </div>
        )}
        {activeId != null &&
          statuses[activeId] &&
          sessions.find((s) => s.id === activeId)?.kind !== "term" &&
          sessions.find((s) => s.id === activeId)?.kind !== "files" && (
          <div className="tabbar-menu">
            <SessionMenu
              state={statuses[activeId]}
              onPreset={(p) => refs.current[activeId]?.setPreset(p)}
              onCodec={(c) => refs.current[activeId]?.setCodec(c)}
              onMonitor={(id) => refs.current[activeId]?.selectMonitor(id)}
              onClickOnly={() => refs.current[activeId]?.toggleClickOnly()}
              onHud={() => refs.current[activeId]?.toggleHud()}
              onFullscreen={() => refs.current[activeId]?.toggleFullscreen()}
              onTerminal={() => refs.current[activeId]?.openTerminal()}
              onFiles={() => {
                const s = sessions.find((x) => x.id === activeId);
                if (s) openFiles(s);
              }}
              onReboot={() => refs.current[activeId]?.askReboot()}
              onClose={() => closeSession(activeId)}
              onOpenChange={setMenuOpen}
            />
          </div>
        )}
      </div>
      <div className="tab-body">
        {sessions.map((s) =>
          s.kind === "term" ? (
            <TermTab key={s.id} target={s} active={s.id === activeId} blocked={inputBlocked} />
          ) : s.kind === "files" ? (
            <FileTab key={s.id} target={s} active={s.id === activeId} blocked={inputBlocked} />
          ) : (
            <Session
              key={s.id}
              ref={(h) => {
                if (h) refs.current[s.id] = h;
                else delete refs.current[s.id];
              }}
              target={s}
              active={s.id === activeId}
              blocked={inputBlocked}
              onClose={() => closeSession(s.id)}
              onStatus={(st) => handleStatus(s.id, st)}
              onStats={(st) => setStats((m) => ({ ...m, [s.id]: st }))}
            />
          )
        )}
      </div>

      {confirm && (
        <div className="modal-mask">
          <div className="modal">
            <h3>{t("确认关闭远控窗口")}</h3>
            <div className="hint" style={{ textAlign: "center" }}>
              {t("关闭后当前会话将断开")}
            </div>
            <div className="modal-actions">
              <button className="btn" onClick={() => setConfirm(null)}>
                {t("取消")}
              </button>
              <button className="btn primary" onClick={confirmYes}>
                {t("确认")}
              </button>
            </div>
          </div>
        </div>
      )}
    </div>
  );
}
