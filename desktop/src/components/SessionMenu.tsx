import { useEffect, useRef, useState } from "react";
import type { MonitorInfo } from "../lib/types";
import { useApp } from "../lib/app-context";

const PRESETS = [
  { v: "smooth", l: "流畅", fps: 60, d: "60 FPS · 低画质 · 细节柔化，省带宽" },
  { v: "balance", l: "均衡", fps: 30, d: "30 FPS · 中等画质，默认推荐" },
  { v: "hd", l: "高清", fps: 30, d: "30 FPS · 高画质，细节清晰" },
  { v: "ultra", l: "超高清", fps: 60, d: "60 FPS · 最高画质，带宽最高" },
];

const CODECS = [
  { v: "auto", l: "自研差分", d: "瓦片差分 + 整帧 JPEG 混合，默认" },
  { v: "lossless", l: "无损瓦片差分", d: "逐像素无损，仅传变化块，带宽略高" },
  { v: "webp", l: "WebP", d: "有损整帧，压缩率高于 JPEG" },
  { v: "h264", l: "H.264 视频", d: "视频流编码，动态画面更流畅" },
  { v: "h265", l: "H.265 硬件", d: "硬件编码省带宽，需显卡与解码支持" },
];

export interface MenuState {
  preset: string;
  monitors: MonitorInfo[];
  selected: number;
  isFs: boolean;
  clickOnly: boolean;
  codec: string;
  codecs: string[];
  hud: boolean;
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
  onCodec,
  onMonitor,
  onClickOnly,
  onHud,
  onFullscreen,
  onTerminal,
  onFiles,
  onReboot,
  onClose,
  onOpenChange,
}: {
  state: MenuState;
  onPreset: (p: string) => void;
  onCodec: (c: string) => void;
  onMonitor: (id: number) => void;
  onClickOnly: () => void;
  onHud: () => void;
  onFullscreen: () => void;
  onTerminal: () => void;
  onFiles: () => void;
  onReboot: () => void;
  onClose: () => void;
  onOpenChange?: (open: boolean) => void;
}) {
  const [open, setOpen] = useState(false);
  const [sub, setSub] = useState<"quality" | "codec" | "monitor" | null>(null);
  const ref = useRef<HTMLDivElement | null>(null);
  const { t } = useApp();

  // 菜单展开期间通知外层暂停远控输入，收起或卸载时恢复
  useEffect(() => {
    onOpenChange?.(open);
    return () => onOpenChange?.(false);
  }, [open, onOpenChange]);

  useEffect(() => {
    if (!open) return;
    function close() {
      setOpen(false);
      setSub(null);
    }
    function onDown(e: MouseEvent) {
      if (ref.current && ref.current.contains(e.target as Node)) return;
      close();
    }
    // 菜单打开后，鼠标一旦移到菜单（含按钮与子菜单）之外就自动收起
    function onMove(e: MouseEvent) {
      if (!ref.current) return;
      if (ref.current.contains(e.target as Node)) return;
      const m = ref.current.querySelector(".ctx-menu") as HTMLElement | null;
      if (m) {
        const r = m.getBoundingClientRect();
        const pad = 12;
        if (
          e.clientX >= r.left - pad &&
          e.clientX <= r.right + pad &&
          e.clientY >= r.top - pad &&
          e.clientY <= r.bottom + pad
        )
          return;
      }
      close();
    }
    function onKey(e: KeyboardEvent) {
      if (e.key === "Escape") close();
    }
    window.addEventListener("mousedown", onDown);
    window.addEventListener("mousemove", onMove);
    window.addEventListener("keydown", onKey);
    return () => {
      window.removeEventListener("mousedown", onDown);
      window.removeEventListener("mousemove", onMove);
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
            onClick={() => setSub((s) => (s === "quality" ? null : "quality"))}
          >
            <span>{t("画质")}</span>
            <span className="caret">
              <CaretIcon />
            </span>
            {sub === "quality" && (
              <div className="ctx-sub wide">
                {PRESETS.map((p) => (
                  <button
                    key={p.v}
                    className={"ctx-item mline-item" + (state.preset === p.v ? " active" : "")}
                    onClick={(e) => {
                      e.stopPropagation();
                      onPreset(p.v);
                      setOpen(false);
                      setSub(null);
                    }}
                  >
                    <span className="mline-text">
                      <span className="mline-name">{t(p.l)}</span>
                      <span className="mline-desc">{t(p.d)}</span>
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

          <div
            className={"ctx-item has-sub" + (sub === "codec" ? " open" : "")}
            onClick={() => setSub((s) => (s === "codec" ? null : "codec"))}
          >
            <span>{t("编码方式")}</span>
            <span className="caret">
              <CaretIcon />
            </span>
            {sub === "codec" && (
              <div className="ctx-sub wide">
                {CODECS.map((c) => {
                  const available = state.codecs.includes(c.v);
                  return (
                    <button
                      key={c.v}
                      className={
                        "ctx-item mline-item" +
                        (state.codec === c.v ? " active" : "") +
                        (available ? "" : " disabled")
                      }
                      disabled={!available}
                      onClick={(e) => {
                        e.stopPropagation();
                        if (!available) return;
                        onCodec(c.v);
                        setOpen(false);
                        setSub(null);
                      }}
                    >
                      <span className="mline-text">
                        <span className="mline-name">
                          {t(c.l)}
                          {!available && <em className="ctx-fps">{t("不可用")}</em>}
                        </span>
                        <span className="mline-desc">{t(c.d)}</span>
                      </span>
                      {state.codec === c.v && (
                        <span className="ctx-check">
                          <CheckIcon />
                        </span>
                      )}
                    </button>
                  );
                })}
              </div>
            )}
          </div>

          {state.monitors.length > 1 && (
            <div
              className={"ctx-item has-sub" + (sub === "monitor" ? " open" : "")}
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
            className={"ctx-item" + (state.hud ? " active" : "")}
            onClick={() => {
              setOpen(false);
              onHud();
            }}
          >
            <span>{t("显示监测信息")}</span>
            {state.hud && (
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
