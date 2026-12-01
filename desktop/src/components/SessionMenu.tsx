import { useEffect, useRef, useState } from "react";
import type { MonitorInfo } from "../lib/types";
import { useApp } from "../lib/app-context";

const PRESETS = [
  { v: "smooth", l: "流畅", fps: 60 },
  { v: "balance", l: "均衡", fps: 30 },
  { v: "hd", l: "高清", fps: 30 },
  { v: "ultra", l: "超高清", fps: 60 },
];

export interface MenuState {
  preset: string;
  monitors: MonitorInfo[];
  selected: number;
  isFs: boolean;
  clickOnly: boolean;
}

function DotsIcon() {
  return (
    <svg width="18" height="18" viewBox="0 0 24 24" fill="currentColor">
      <circle cx="5" cy="12" r="1.9" />
      <circle cx="12" cy="12" r="1.9" />
      <circle cx="19" cy="12" r="1.9" />
    </svg>
  );
}

function CaretIcon() {
  return (
    <svg width="12" height="12" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2.2" strokeLinecap="round" strokeLinejoin="round">
      <path d="M9 6l6 6-6 6" />
    </svg>
  );
}

function CheckIcon() {
  return (
    <svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2.4" strokeLinecap="round" strokeLinejoin="round">
      <path d="M5 12l5 5L19 7" />
    </svg>
  );
}

export default function SessionMenu({
  state,
  onPreset,
  onMonitor,
  onClickOnly,
  onFullscreen,
  onTerminal,
  onFiles,
  onReboot,
  onClose,
  onOpenChange,
}: {
  state: MenuState;
  onPreset: (p: string) => void;
  onMonitor: (id: number) => void;
  onClickOnly: () => void;
  onFullscreen: () => void;
  onTerminal: () => void;
  onFiles: () => void;
  onReboot: () => void;
  onClose: () => void;
  onOpenChange?: (open: boolean) => void;
}) {
  const [open, setOpen] = useState(false);
  const [sub, setSub] = useState<"quality" | "monitor" | null>(null);
  const ref = useRef<HTMLDivElement | null>(null);
  const { t } = useApp();

  // 菜单展开期间通知外层暂停远控输入，收起或卸载时恢复
  useEffect(() => {
    onOpenChange?.(open);
    return () => onOpenChange?.(false);
  }, [open, onOpenChange]);

  useEffect(() => {
    if (!open) return;
    function onDown(e: MouseEvent) {
      if (ref.current && ref.current.contains(e.target as Node)) return;
      setOpen(false);
      setSub(null);
    }
    function onKey(e: KeyboardEvent) {
      if (e.key === "Escape") {
        setOpen(false);
        setSub(null);
      }
    }
    window.addEventListener("mousedown", onDown);
    window.addEventListener("keydown", onKey);
    return () => {
      window.removeEventListener("mousedown", onDown);
      window.removeEventListener("keydown", onKey);
    };
  }, [open]);

  return (
    <div className="menu-wrap" ref={ref}>
      <button
        className="menu-btn"
        onClick={() => {
          setOpen((v) => !v);
          setSub(null);
        }}
      >
        <DotsIcon />
      </button>
      {open && (
        <div className="ctx-menu" onMouseLeave={() => setSub(null)}>
          <div
            className={"ctx-item has-sub" + (sub === "quality" ? " open" : "")}
            onMouseEnter={() => setSub("quality")}
            onClick={() => setSub((s) => (s === "quality" ? null : "quality"))}
          >
            <span>{t("画质")}</span>
            <span className="caret">
              <CaretIcon />
            </span>
            {sub === "quality" && (
              <div className="ctx-sub">
                {PRESETS.map((p) => (
                  <button
                    key={p.v}
                    className={"ctx-item" + (state.preset === p.v ? " active" : "")}
                    onClick={(e) => {
                      e.stopPropagation();
                      onPreset(p.v);
                      setOpen(false);
                      setSub(null);
                    }}
                  >
                    <span>
                      {t(p.l)}
                      <em className="ctx-fps">{p.fps} FPS</em>
                    </span>
                    {state.preset === p.v && (
                      <span className="ctx-check">
                        <CheckIcon />
                      </span>
                    )}
                  </button>
                ))}
              </div>
            )}
          </div>

          {state.monitors.length > 1 && (
            <div
              className={"ctx-item has-sub" + (sub === "monitor" ? " open" : "")}
              onMouseEnter={() => setSub("monitor")}
              onClick={() => setSub((s) => (s === "monitor" ? null : "monitor"))}
            >
              <span>{t("显示器")}</span>
              <span className="caret">
                <CaretIcon />
              </span>
              {sub === "monitor" && (
                <div className="ctx-sub">
                  {state.monitors.map((m) => (
                    <button
                      key={m.id}
                      className={"ctx-item" + (state.selected === m.id ? " active" : "")}
                      onClick={(e) => {
                        e.stopPropagation();
                        onMonitor(m.id);
                        setOpen(false);
                        setSub(null);
                      }}
                    >
                      <span>
                        {m.name || `显示器 ${m.id + 1}`}
                        {m.primary ? `（${t("主")}）` : ""}
                      </span>
                      {state.selected === m.id && (
                        <span className="ctx-check">
                          <CheckIcon />
                        </span>
                      )}
                    </button>
                  ))}
                </div>
              )}
            </div>
          )}

          <div className="ctx-sep" />
          <button
            className={"ctx-item" + (state.clickOnly ? " active" : "")}
            onClick={() => {
              setOpen(false);
              onClickOnly();
            }}
          >
            <span>{t("隐藏鼠标轨迹")}</span>
            {state.clickOnly && (
              <span className="ctx-check">
                <CheckIcon />
              </span>
            )}
          </button>
          <button
            className="ctx-item"
            onClick={() => {
              setOpen(false);
              onFullscreen();
            }}
          >
            <span>{state.isFs ? t("还原") : t("全屏")}</span>
          </button>
          <button
            className="ctx-item"
            onClick={() => {
              setOpen(false);
              onTerminal();
            }}
          >
            <span>{t("终端")}</span>
          </button>
          <button
            className="ctx-item"
            onClick={() => {
              setOpen(false);
              onFiles();
            }}
          >
            <span>{t("文件管理")}</span>
          </button>
          <button
            className="ctx-item danger"
            onClick={() => {
              setOpen(false);
              onReboot();
            }}
          >
            <span>{t("远程重启")}</span>
          </button>
          <div className="ctx-sep" />
          <button
            className="ctx-item danger"
            onClick={() => {
              setOpen(false);
              onClose();
            }}
          >
            <span>{t("断开")}</span>
          </button>
        </div>
      )}
    </div>
  );
}
