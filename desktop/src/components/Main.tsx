import { useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { getVersion } from "@tauri-apps/api/app";
import type { LocalInfo } from "../lib/types";
import { useApp } from "../lib/app-context";
import { hashPin } from "../lib/pin";
import ConnectionPage from "./ConnectionPage";
import SettingsPage from "./SettingsPage";
import SysMeter from "./SysMeter";

type Tab = "connection" | "settings";

function TabIcon({ id }: { id: Tab }) {
  const base = {
    width: 17,
    height: 17,
    viewBox: "0 0 24 24",
    fill: "none",
    stroke: "currentColor",
    strokeWidth: 1.7,
    strokeLinecap: "round" as const,
    strokeLinejoin: "round" as const,
  };
  if (id === "connection") {
    return (
      <svg {...base}>
        <path d="M10.2 13.8a4.2 4.2 0 0 0 5.9 0l2.6-2.6a4.2 4.2 0 0 0-5.9-5.9l-1.4 1.4" />
        <path d="M13.8 10.2a4.2 4.2 0 0 0-5.9 0l-2.6 2.6a4.2 4.2 0 0 0 5.9 5.9l1.4-1.4" />
      </svg>
    );
  }
  return (
    <svg {...base}>
      <path d="M4 7.5h8.1M17 7.5h3" />
      <path d="M4 16.5h3M11.5 16.5H20" />
      <circle cx="14.6" cy="7.5" r="2.2" />
      <circle cx="9" cy="16.5" r="2.2" />
    </svg>
  );
}

export default function Main() {
  const { settings, t } = useApp();
  const [tab, setTab] = useState<Tab>("connection");
  const [local, setLocal] = useState<LocalInfo | null>(null);
  const [unlocked, setUnlocked] = useState(false);
  const [pinOpen, setPinOpen] = useState(false);
  const [pinInput, setPinInput] = useState("");
  const [pinErr, setPinErr] = useState(false);
  const [codeMsg, setCodeMsg] = useState<string | null>(null);
  const [latestCode, setLatestCode] = useState<string | null>(null);
  const [version, setVersion] = useState("");

  useEffect(() => {
    invoke<LocalInfo>("get_local_info").then(setLocal).catch(console.error);
    getVersion().then(setVersion).catch(console.error);
  }, []);

  useEffect(() => {
    const unCode = listen<{ code: string }>("two-factor-code", (e) => {
      setLatestCode(e.payload.code);
      setCodeMsg(e.payload.code);
    });
    // 对方通过验证后关闭验证码弹窗
    const unConnected = listen("connection-established", () => setCodeMsg(null));
    const unHost = listen("host-state-changed", () => {
      invoke<LocalInfo>("get_local_info").then(setLocal).catch(console.error);
    });
    const unRelay = listen("relay-state-changed", () => {
      invoke<LocalInfo>("get_local_info").then(setLocal).catch(console.error);
    });
    return () => {
      unCode.then((f) => f());
      unConnected.then((f) => f());
      unHost.then((f) => f());
      unRelay.then((f) => f());
    };
  }, []);

  function openSettings() {
    if (settings?.pinHash && !unlocked) {
      setPinInput("");
      setPinErr(false);
      setPinOpen(true);
      return;
    }
    setTab("settings");
  }

  function submitPin() {
    if (pinInput && hashPin(pinInput) === settings?.pinHash) {
      setUnlocked(true);
      setPinOpen(false);
      setTab("settings");
    } else {
      setPinErr(true);
    }
  }

  return (
    <div className="app-shell">
      <header className="titlebar" data-tauri-drag-region>
        <span className="titlebar-title" data-tauri-drag-region>
          X远控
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

      <div className="app-body">
        <aside className="sidebar">
          <div className="side-brand">
            <span className="brand-name">X远控</span>
          </div>
          <nav className="nav">
          <button
            className={"nav-item" + (tab === "connection" ? " active" : "")}
            onClick={() => setTab("connection")}
          >
            <TabIcon id="connection" />
            <span>{t("连接")}</span>
          </button>
          <button
            className={"nav-item" + (tab === "settings" ? " active" : "")}
            onClick={openSettings}
          >
            <TabIcon id="settings" />
            <span>{t("设置")}</span>
          </button>
        </nav>
        <div className="side-foot">
          <SysMeter />
          {local?.relayState && local.relayState !== "off" && (
            <span className={"status " + (local.relayState === "online" ? "on" : "wait")}>
              {local.relayState === "online" ? t("中继已连接") : t("中继连接中")}
            </span>
          )}
          <span className={"status " + (local?.hostRunning ? "on" : "off")}>
            {local?.controlling
              ? t("正在被控制")
              : local?.hostRunning
                ? t("被控服务监听中")
                : t("被控服务未启动")}
          </span>
        </div>
      </aside>

      <div className="main-pane">
        <div className="page">
          {tab === "connection" && <ConnectionPage code={latestCode} />}
          {tab === "settings" && <SettingsPage />}
        </div>
        <footer className="foot">{version && `${t("版本")} v${version}`}</footer>
      </div>
      </div>

      {pinOpen && (
        <div className="modal-mask" onClick={() => setPinOpen(false)}>
          <div className="modal" onClick={(e) => e.stopPropagation()}>
            <h3>{t("输入PIN码")}</h3>
            <input
              className="modal-input"
              type="password"
              inputMode="numeric"
              maxLength={6}
              autoFocus
              value={pinInput}
              onChange={(e) => {
                setPinErr(false);
                setPinInput(e.target.value.replace(/\D/g, ""));
              }}
              onKeyDown={(e) => {
                if (e.key === "Enter") submitPin();
              }}
            />
            {pinErr && <div className="hint warn">{t("PIN码错误")}</div>}
            <div className="modal-actions">
              <button className="btn" onClick={() => setPinOpen(false)}>
                {t("取消")}
              </button>
              <button className="btn primary" onClick={submitPin}>
                {t("确认")}
              </button>
            </div>
          </div>
        </div>
      )}

      {codeMsg && (
        <div className="modal-mask" onClick={() => setCodeMsg(null)}>
          <div className="modal" onClick={(e) => e.stopPropagation()}>
            <h3>{t("双重认证")}</h3>
            <div className="modal-code">{codeMsg}</div>
            <div className="hint" style={{ textAlign: "center" }}>
              {t("请将验证码告知控制方")}
            </div>
            <div className="modal-actions">
              <button className="btn primary" onClick={() => setCodeMsg(null)}>
                {t("关闭")}
              </button>
            </div>
          </div>
        </div>
      )}
    </div>
  );
}
