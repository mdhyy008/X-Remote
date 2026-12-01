import { useCallback, useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import type { LocalInfo, Peer, RecentDevice, RelayDevice } from "../lib/types";
import { useApp } from "../lib/app-context";

type MenuState = { x: number; y: number; peer: Peer } | null;
type DeviceMenuState = { x: number; y: number; device: RecentDevice } | null;
type Parsed = { url: string; host: string; port: string };

const LAST_ADDR_KEY = "xremote.lastAddr";

function isIPv4(s: string): boolean {
  const parts = s.split(".");
  return parts.length === 4 && parts.every((p) => /^\d{1,3}$/.test(p) && Number(p) <= 255);
}

function isIPv6(s: string): boolean {
  if (!s.includes(":")) return false;
  const halves = s.split("::");
  if (halves.length > 2) return false;
  const groups = s.split(":").filter((g) => g !== "");
  if (groups.some((g) => !/^[0-9a-fA-F]{1,4}$/.test(g))) return false;
  if (halves.length === 2) return groups.length <= 7;
  return groups.length === 8;
}

function isValidHost(s: string): boolean {
  if (!s) return false;
  if (s.includes(":")) return isIPv6(s);
  if (/^[0-9.]+$/.test(s)) return isIPv4(s);
  return /^[a-zA-Z0-9]([a-zA-Z0-9-]{0,61}[a-zA-Z0-9])?(\.[a-zA-Z0-9]([a-zA-Z0-9-]{0,61}[a-zA-Z0-9])?)*$/.test(
    s
  );
}

function parseTarget(rawInput: string, portInput: string): Parsed | { error: "addr" | "port" } {
  const raw = rawInput
    .trim()
    .replace(/^wss?:\/\//i, "")
    .replace(/\/.*$/, "");
  if (!raw) return { error: "addr" };
  let host = raw;
  let port = portInput.trim();
  const bracketed = raw.match(/^\[([^\]]+)\](?::(\d+))?$/);
  if (bracketed) {
    host = bracketed[1];
    if (bracketed[2]) port = bracketed[2];
  } else if (raw.startsWith("[")) {
    return { error: "addr" };
  } else if (raw.includes(":")) {
    const parts = raw.split(":");
    if (parts.length === 2 && parts[0] && /^\d+$/.test(parts[1])) {
      host = parts[0];
      port = parts[1];
    } else if (isIPv6(raw)) {
      host = raw;
    } else {
      return { error: "addr" };
    }
  }
  if (!isValidHost(host)) return { error: "addr" };
  if (!/^\d+$/.test(port)) return { error: "port" };
  const pn = Number(port);
  if (pn < 1 || pn > 65535) return { error: "port" };
  const hostPart = host.includes(":") ? `[${host}]` : host;
  return { url: `ws://${hostPart}:${pn}`, host, port: String(pn) };
}

function urlToHostPort(url: string): { host: string; port: string } | null {
  const m = url.match(/^wss?:\/\/(\[[^\]]+\]|[^:/]+):(\d+)\/?$/);
  if (!m) return null;
  return { host: m[1].replace(/^\[|\]$/g, ""), port: m[2] };
}

function shortenIpv6(ip: string): string {
  const groups = ip.split(":");
  if (groups.length <= 4) return ip;
  return `${groups.slice(0, 2).join(":")}…${groups.slice(-2).join(":")}`;
}

/** 9 位纯数字（可夹空格）即中继设备 ID。 */
function isRelayId(s: string): boolean {
  return /^\d{9}$/.test(s.replace(/\s/g, ""));
}

function EyeIcon() {
  return (
    <svg width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.8" strokeLinecap="round" strokeLinejoin="round">
      <path d="M2 12s3.6-6 10-6 10 6 10 6-3.6 6-10 6-10-6-10-6z" />
      <circle cx="12" cy="12" r="2.6" />
    </svg>
  );
}

function EyeOffIcon() {
  return (
    <svg width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.8" strokeLinecap="round" strokeLinejoin="round">
      <path d="M2 12s3.6-6 10-6 10 6 10 6-3.6 6-10 6-10-6-10-6z" />
      <circle cx="12" cy="12" r="2.6" />
      <path d="M4 4l16 16" />
    </svg>
  );
}

function DeviceIcon({ os }: { os?: string }) {
  const o = (os ?? "").toLowerCase();
  if (o === "windows") {
    return (
      <svg className="dev-icon" viewBox="0 0 24 24" aria-hidden="true">
        <path
          fill="#0078D4"
          d="M3 5.6 10.6 4.4v7H3zM11.7 4.2 21 2.9v8.5h-9.3zM3 12.6h7.6v7L3 18.4zM11.7 12.6H21v8.5l-9.3-1.3z"
        />
      </svg>
    );
  }
  if (o === "android") {
    return (
      <svg className="dev-icon" viewBox="0 0 24 24" aria-hidden="true">
        <path
          fill="#3DDC84"
          d="M17.6 9.48l1.84-3.18c.16-.31.04-.69-.26-.85-.29-.15-.65-.06-.83.22l-1.88 3.24a11.46 11.46 0 0 0-8.94 0L5.65 5.67c-.19-.29-.58-.38-.87-.2-.28.18-.37.54-.22.83L6.4 9.48A10.78 10.78 0 0 0 1 18h22a10.78 10.78 0 0 0-5.4-8.52zM7 15.25a1.25 1.25 0 1 1 0-2.5 1.25 1.25 0 0 1 0 2.5zm10 0a1.25 1.25 0 1 1 0-2.5 1.25 1.25 0 0 1 0 2.5z"
        />
      </svg>
    );
  }
  if (o === "macos") {
    return (
      <svg className="dev-icon" viewBox="0 0 384 512" aria-hidden="true">
        <path
          fill="currentColor"
          d="M318.7 268.7c-.2-36.7 16.4-64.4 50-84.8-18.8-26.9-47.2-41.7-84.7-44.6-35.5-2.8-74.3 20.7-88.5 20.7-15 0-49.4-19.7-76.4-19.7C63.3 140.3 4 183.9 4 272.6q0 39.3 14.4 81.2c12.8 36.7 59 126.7 107.2 125.2 25.2-.6 43-17.9 75.8-17.9 31.8 0 48.3 17.9 76.4 17.9 48.6-.7 90.4-82.5 102.6-119.3-65.2-30.7-61.7-90-61.7-91zM241.4 104.3c21.4-25.3 19.4-48.3 18.8-56.5-18.9 1.1-40.8 12.8-53.3 27.3-13.7 15.5-21.8 34.6-20 56.1 20.4 1.6 39-8.9 54.5-26.9z"
        />
      </svg>
    );
  }
  return (
    <svg
      className="dev-icon"
      viewBox="0 0 24 24"
      fill="none"
      stroke="currentColor"
      strokeWidth="1.7"
      strokeLinecap="round"
      strokeLinejoin="round"
      aria-hidden="true"
    >
      <rect x="3" y="4.5" width="18" height="12" rx="1.6" />
      <path d="M8 20h8M12 16.5V20" />
    </svg>
  );
}

function loadLast(): { addr: string; port: string } | null {
  try {
    const saved = JSON.parse(localStorage.getItem(LAST_ADDR_KEY) || "null");
    if (saved && typeof saved.addr === "string") {
      return {
        addr: saved.addr,
        port: saved.port != null ? String(saved.port) : "41050",
      };
    }
  } catch {
    /* 忽略 */
  }
  return null;
}

export default function ConnectionPage({ code }: { code?: string | null }) {
  const { t, settings } = useApp();
  const [local, setLocal] = useState<LocalInfo | null>(null);
  const [addr, setAddr] = useState(() => loadLast()?.addr ?? "");
  const [port, setPort] = useState(() => loadLast()?.port ?? "41050");
  const [err, setErr] = useState<string | null>(null);
  const [peers, setPeers] = useState<Peer[]>([]);
  const [scanning, setScanning] = useState(false);
  const [menu, setMenu] = useState<MenuState>(null);
  const [deviceMenu, setDeviceMenu] = useState<DeviceMenuState>(null);
  const [copied, setCopied] = useState("");
  // 本机密码默认隐藏，点小眼睛切换
  const [showPw, setShowPw] = useState(false);
  const [renameDev, setRenameDev] = useState<{ url: string; value: string } | null>(null);
  const [delDev, setDelDev] = useState<RecentDevice | null>(null);
  // 局域网 / 中继 两种设备视图
  const [peerView, setPeerView] = useState<"lan" | "relay">("lan");
  const [relayDevs, setRelayDevs] = useState<RelayDevice[]>([]);
  const [relayLoading, setRelayLoading] = useState(false);
  const [relayErr, setRelayErr] = useState<string | null>(null);

  const recent = settings?.recent ?? [];
  const recentUrls = recent.map((d) => d.url).join("|");
  const [online, setOnline] = useState<Record<string, boolean>>({});
  const pwValue = local?.authMode === "otp" ? local?.otp || "" : settings?.password || "";

  // 连接过的设备每隔 10 秒探测一次端口，卡片上亮红绿灯
  useEffect(() => {
    let alive = true;
    async function probe() {
      const urls = recentUrls
        ? recentUrls.split("|").filter((u) => !isRelayId(u))
        : [];
      if (!urls.length) {
        setOnline({});
        return;
      }
      try {
        const res = await invoke<boolean[]>("probe_devices", { urls });
        if (!alive) return;
        const map: Record<string, boolean> = {};
        urls.forEach((u, i) => {
          map[u] = !!res[i];
        });
        setOnline(map);
      } catch (e) {
        console.error(e);
      }
    }
    void probe();
    const timer = window.setInterval(probe, 10000);
    return () => {
      alive = false;
      window.clearInterval(timer);
    };
  }, [recentUrls]);

  async function copyIp(ip: string) {
    try {
      await navigator.clipboard.writeText(ip);
    } catch {
      const ta = document.createElement("textarea");
      ta.value = ip;
      ta.style.position = "fixed";
      ta.style.left = "0";
      ta.style.top = "0";
      ta.style.width = "2px";
      ta.style.height = "2px";
      document.body.appendChild(ta);
      ta.focus();
      ta.select();
      document.execCommand("copy");
      ta.remove();
    }
    setCopied(ip);
    window.setTimeout(() => setCopied((c) => (c === ip ? "" : c)), 1200);
  }

  const runScan = useCallback(async () => {
    setScanning(true);
    try {
      setPeers(await invoke<Peer[]>("discover"));
    } catch (e) {
      console.error(e);
    } finally {
      setScanning(false);
    }
  }, []);

  useEffect(() => {
    runScan();
  }, [runScan]);

  // 中继设备视图：切过去拉一次，之后每 10 秒刷新
  const runRelay = useCallback(async () => {
    if (!settings?.relay?.trim()) {
      setRelayDevs([]);
      setRelayErr(null);
      return;
    }
    setRelayLoading(true);
    try {
      setRelayDevs(await invoke<RelayDevice[]>("relay_devices"));
      setRelayErr(null);
    } catch (e) {
      setRelayDevs([]);
      setRelayErr(String(e));
    } finally {
      setRelayLoading(false);
    }
  }, [settings?.relay]);

  useEffect(() => {
    if (peerView !== "relay") return;
    void runRelay();
    const timer = window.setInterval(() => void runRelay(), 10000);
    return () => window.clearInterval(timer);
  }, [peerView, runRelay]);

  useEffect(() => {
    invoke<LocalInfo>("get_local_info").then(setLocal).catch(console.error);
    const un = listen("settings-changed", () => {
      invoke<LocalInfo>("get_local_info").then(setLocal).catch(console.error);
    });
    const un2 = listen("host-state-changed", () => {
      invoke<LocalInfo>("get_local_info").then(setLocal).catch(console.error);
    });
    const un3 = listen("relay-state-changed", () => {
      invoke<LocalInfo>("get_local_info").then(setLocal).catch(console.error);
    });
    return () => {
      un.then((f) => f());
      un2.then((f) => f());
      un3.then((f) => f());
    };
  }, []);

  useEffect(() => {
    if (!menu && !deviceMenu) return;
    function close() {
      setMenu(null);
      setDeviceMenu(null);
    }
    function onDown(e: MouseEvent) {
      const el = document.querySelector(".context-menu");
      if (el && el.contains(e.target as Node)) return;
      close();
    }
    function onKey(e: KeyboardEvent) {
      if (e.key === "Escape") close();
    }
    window.addEventListener("mousedown", onDown);
    window.addEventListener("keydown", onKey);
    return () => {
      window.removeEventListener("mousedown", onDown);
      window.removeEventListener("keydown", onKey);
    };
  }, [menu, deviceMenu]);

  function saveLast(host: string, p: string) {
    try {
      localStorage.setItem(LAST_ADDR_KEY, JSON.stringify({ addr: host, port: p }));
    } catch {
      /* 忽略 */
    }
  }

  async function openSession(url: string, pw: string, label: string, askPassword = false) {
    try {
      await invoke("open_session", {
        url,
        password: pw,
        label,
        name: local?.name ?? "",
        askPassword,
      });
    } catch (e) {
      console.error(e);
    }
  }

  async function openTerminal(d: RecentDevice) {
    try {
      await invoke("open_terminal", {
        url: d.url,
        password: d.password,
        label: d.name || d.url,
        name: local?.name ?? "",
        askPassword: isRelayId(d.url),
      });
    } catch (e) {
      console.error(e);
    }
  }

  async function openFiles(url: string, pw: string, label: string, askPassword = false) {
    try {
      await invoke("open_files", {
        url,
        password: pw,
        label,
        name: local?.name ?? "",
        askPassword,
      });
    } catch (e) {
      console.error(e);
    }
  }

  function connectFiles() {
    const raw = addr.trim();
    if (isRelayId(raw)) {
      if (!settings?.relay?.trim()) {
        setErr(t("未配置中继服务器"));
        return;
      }
      const id = raw.replace(/\s/g, "");
      setErr(null);
      setAddr(id);
      saveLast(id, port);
      const known = recent.find((d) => d.url === id);
      openFiles(id, known?.password ?? "", known?.name || id, true);
      return;
    }
    const res = parseTarget(addr, port);
    if ("error" in res) {
      setErr(t(res.error === "addr" ? "地址无效" : "端口无效"));
      return;
    }
    setErr(null);
    setAddr(res.host);
    setPort(res.port);
    saveLast(res.host, res.port);
    const known = recent.find((d) => d.url.toLowerCase() === res.url.toLowerCase());
    openFiles(res.url, known?.password ?? "", known?.name || `${res.host}:${res.port}`, !known);
  }

  function connectManual() {
    const raw = addr.trim();
    if (isRelayId(raw)) {
      if (!settings?.relay?.trim()) {
        setErr(t("未配置中继服务器"));
        return;
      }
      const id = raw.replace(/\s/g, "");
      setErr(null);
      setAddr(id);
      saveLast(id, port);
      const known = recent.find((d) => d.url === id);
      openSession(id, known?.password ?? "", known?.name || id, true);
      return;
    }
    const res = parseTarget(addr, port);
    if ("error" in res) {
      setErr(t(res.error === "addr" ? "地址无效" : "端口无效"));
      return;
    }
    setErr(null);
    setAddr(res.host);
    setPort(res.port);
    saveLast(res.host, res.port);
    // 连接过的地址直接用记住的密码，没连接过才弹密码框
    const known = recent.find((d) => d.url.toLowerCase() === res.url.toLowerCase());
    openSession(res.url, known?.password ?? "", known?.name || `${res.host}:${res.port}`, !known);
  }

  function connectPeer(p: Peer) {
    setMenu(null);
    setErr(null);
    setAddr(p.ip);
    setPort(String(p.port));
    saveLast(p.ip, String(p.port));
    openSession(`ws://${p.ip}:${p.port}`, "", p.name || `${p.ip}:${p.port}`, p.locked);
  }

  function connectRecent(d: RecentDevice) {
    const hp = urlToHostPort(d.url);
    if (hp) {
      setAddr(hp.host);
      setPort(hp.port);
      saveLast(hp.host, hp.port);
    } else if (isRelayId(d.url)) {
      setAddr(d.url);
      saveLast(d.url, port);
    }
    setErr(null);
    openSession(d.url, d.password, d.name || d.url, isRelayId(d.url));
  }

  function connectRelay(d: RelayDevice) {
    if (!settings?.relay?.trim()) {
      setErr(t("未配置中继服务器"));
      return;
    }
    setErr(null);
    openSession(d.id, "", d.name || d.id, true);
  }

  function relayToRecent(d: RelayDevice): RecentDevice {
    return { url: d.id, name: d.name, password: "", last: 0, platform: d.os };
  }

  return (
    <div className="page-grid page-columns">
      <div className="col">
        <section className="card">
          <h2>{t("本机")}</h2>
          <div className="rows">
            <div className="row">
              <span className="row-label">{t("名称")}</span>
              <span className="row-value">{local?.name ?? "—"}</span>
            </div>
            <div className="info-group">
              {local?.ips?.length ? (
                local.ips.map((ip, i) => (
                  <div className="row" key={ip}>
                    <span className="row-label">{i === 0 ? t("地址") : ""}</span>
                    <span
                      className="row-value copyable"
                      title={`${t("复制")}：${ip}`}
                      onClick={() => copyIp(ip)}
                    >
                      {copied === ip ? t("已复制") : ip}
                    </span>
                  </div>
                ))
              ) : (
                <div className="row">
                  <span className="row-label">{t("地址")}</span>
                  <span className="row-value">—</span>
                </div>
              )}
              {settings?.ipv6 &&
                (local?.ipv6?.length ? (
                  local.ipv6.map((ip, i) => (
                    <div className="row" key={ip}>
                      <span className="row-label">{i === 0 ? t("IPv6") : ""}</span>
                      <span
                        className="row-value copyable"
                        title={`${t("复制")}：${ip}`}
                        onClick={() => copyIp(ip)}
                      >
                        {copied === ip ? t("已复制") : shortenIpv6(ip)}
                      </span>
                    </div>
                  ))
                ) : (
                  <div className="row">
                    <span className="row-label">{t("IPv6")}</span>
                    <span className="row-value">—</span>
                  </div>
                ))}
              <div className="row">
                <span className="row-label">{t("当前密码")}</span>
                <span className="row-value">
                  {local?.authMode === "none" ? (
                    t("无密码")
                  ) : local?.authMode === "confirm" ? (
                    t("弹窗确认")
                  ) : pwValue ? (
                    <span className="pw-cell">
                      <span className="pw-text">{showPw ? pwValue : "••••••"}</span>
                      <button
                        type="button"
                        className="eye-btn"
                        onClick={() => setShowPw((v) => !v)}
                        title={t(showPw ? "隐藏密码" : "显示密码")}
                      >
                        {showPw ? <EyeOffIcon /> : <EyeIcon />}
                      </button>
                    </span>
                  ) : (
                    "—"
                  )}
                </span>
              </div>
            </div>
            <div className="row">
              <span className="row-label">{t("被控状态")}</span>
              <span className="row-value">
                {local?.controlling
                  ? t("正在被控制")
                  : local?.hostRunning
                    ? t("被控服务监听中")
                    : t("被控服务未启动")}
              </span>
            </div>
            <div className="row">
              <span className="row-label">{t("二次验证码")}</span>
              <span className="row-value">
                {settings?.twoFactor ? code || "—" : t("未启用")}
              </span>
            </div>
            {settings?.relay?.trim() && local?.relayId && (
              <div className="row">
                <span className="row-label">{t("中继 ID")}</span>
                <span
                  className="row-value copyable"
                  title={`${t("复制")}：${local.relayId}`}
                  onClick={() => copyIp(local.relayId)}
                >
                  <span
                    className={"device-dot " + (local.relayState === "online" ? "on" : "idle")}
                    style={{ marginRight: 6 }}
                  />
                  {copied === local.relayId ? t("已复制") : local.relayId}
                </span>
              </div>
            )}
            {local?.webUrl && (
              <div className="row">
                <span className="row-label">{t("网页控制地址")}</span>
                <span
                  className="row-value copyable"
                  title={`${t("复制")}：${local.webUrl}`}
                  onClick={() => copyIp(local.webUrl)}
                >
                  {copied === local.webUrl ? t("已复制") : local.webUrl}
                </span>
              </div>
            )}
          </div>
        </section>

        <section className="card">
          <div className="card-head">
            <h2>{t("局域网设备")}</h2>
            <div className="seg" style={{ flex: "none", width: 128 }}>
              <button
                className={"seg-item" + (peerView === "lan" ? " active" : "")}
                onClick={() => setPeerView("lan")}
              >
                {t("局域网")}
              </button>
              <button
                className={"seg-item" + (peerView === "relay" ? " active" : "")}
                onClick={() => setPeerView("relay")}
              >
                {t("中继")}
              </button>
            </div>
            <button
              className="btn ghost"
              onClick={peerView === "relay" ? runRelay : runScan}
              disabled={peerView === "relay" ? relayLoading : scanning}
            >
              {(peerView === "relay" ? relayLoading : scanning) ? t("扫描中") : t("刷新")}
            </button>
          </div>
          {peerView === "lan" ? (
            <ul className="peers">
              {peers.length === 0 && <li className="peer empty">—</li>}
              {peers.map((p) => (
                <li
                  key={p.ip + ":" + p.port}
                  className="peer"
                  onContextMenu={(e) => {
                    e.preventDefault();
                    setMenu({ x: e.clientX, y: e.clientY, peer: p });
                  }}
                >
                  <DeviceIcon os={p.os} />
                  <div className="peer-info">
                    <span className="peer-name">{p.name}</span>
                    <span className="peer-addr">
                      {p.ip}:{p.port}
                    </span>
                  </div>
                  <span className="peer-lock">{p.locked ? t("有密码") : t("开放")}</span>
                </li>
              ))}
            </ul>
          ) : (
            <>
              {relayErr && <div className="hint warn">{relayErr}</div>}
              <ul className="peers">
                {relayDevs.length === 0 && <li className="peer empty">—</li>}
                {relayDevs.map((d) => (
                  <li
                    key={d.id}
                    className="peer"
                    onClick={() => connectRelay(d)}
                    onContextMenu={(e) => {
                      e.preventDefault();
                      setMenu(null);
                      setDeviceMenu({ x: e.clientX, y: e.clientY, device: relayToRecent(d) });
                    }}
                  >
                    <DeviceIcon os={d.os} />
                    <div className="peer-info">
                      <span className="peer-name">{d.name || d.id}</span>
                      <span className="peer-addr">{d.id}</span>
                    </div>
                    <span className="peer-lock">{t("在线")}</span>
                  </li>
                ))}
              </ul>
            </>
          )}
        </section>
      </div>

      <div className="col">
        <section className="card">
          <h2>{t("远程连接")}</h2>
          <div className="form">
            <label className="field">
              <span>{t("地址")}</span>
              <input
                type="text"
                value={addr}
                placeholder={t("被控端地址，如 192.168.1.10")}
                onChange={(e) => {
                  setErr(null);
                  setAddr(e.target.value);
                }}
                spellCheck={false}
              />
            </label>
            <label className="field">
              <span>{t("端口")}</span>
              <input
                type="number"
                value={port}
                placeholder={t("默认 41050")}
                onChange={(e) => {
                  setErr(null);
                  setPort(e.target.value);
                }}
              />
            </label>
            {err && <div className="hint warn">{err}</div>}
            <div className="btn-row">
              <button className="btn primary" onClick={connectManual}>
                {t("连接")}
              </button>
              <button className="btn small" onClick={connectFiles}>
                {t("文件管理")}
              </button>
            </div>
          </div>
        </section>

        <section className="card">
          <h2>{t("连接过的设备")}</h2>
          {recent.length ? (
            <div className="device-grid">
              {recent.map((d) => {
                const hp = urlToHostPort(d.url);
                const full = hp ? `${hp.host}:${hp.port}` : d.url;
                const shown = hp
                  ? `${shortenIpv6(hp.host)}:${hp.port}`
                  : isRelayId(d.url)
                    ? `${t("中继")} ${d.url}`
                    : d.url;
                return (
                  <button
                    type="button"
                    className="device-card"
                    key={d.url}
                    title={full}
                    onClick={() => connectRecent(d)}
                    onContextMenu={(e) => {
                      e.preventDefault();
                      setMenu(null);
                      setDeviceMenu({ x: e.clientX, y: e.clientY, device: d });
                    }}
                  >
                    <span className="device-top">
                      <DeviceIcon os={d.platform} />
                      <span
                        className={
                          "device-dot " +
                          (d.url in online ? (online[d.url] ? "on" : "off") : "idle")
                        }
                      />
                      <span className="device-name">{d.name || shown}</span>
                    </span>
                    <span className="device-addr">{shown}</span>
                  </button>
                );
              })}
            </div>
          ) : (
            <div className="hint">—</div>
          )}
        </section>
      </div>

      {deviceMenu && (
        <div
          className="context-menu"
          style={{
            left: Math.min(deviceMenu.x, window.innerWidth - 150),
            top: Math.min(deviceMenu.y, window.innerHeight - 200),
          }}
        >
          <button
            className="menu-item"
            onClick={() => {
              const d = deviceMenu.device;
              setDeviceMenu(null);
              connectRecent(d);
            }}
          >
            {t("屏幕控制")}
          </button>
          <button
            className="menu-item"
            onClick={() => {
              const d = deviceMenu.device;
              setDeviceMenu(null);
              openFiles(d.url, d.password, d.name || d.url, isRelayId(d.url));
            }}
          >
            {t("文件管理")}
          </button>
          <button
            className="menu-item"
            onClick={() => {
              const d = deviceMenu.device;
              setDeviceMenu(null);
              void openTerminal(d);
            }}
          >
            {t("终端")}
          </button>
          <button
            className="menu-item"
            onClick={() => {
              const d = deviceMenu.device;
              setDeviceMenu(null);
              setRenameDev({ url: d.url, value: d.name });
            }}
          >
            {t("重命名")}
          </button>
          <button
            className="menu-item"
            onClick={() => {
              const d = deviceMenu.device;
              setDeviceMenu(null);
              setDelDev(d);
            }}
          >
            {t("删除")}
          </button>
        </div>
      )}

      {menu && (
        <div
          className="context-menu"
          style={{
            left: Math.min(menu.x, window.innerWidth - 150),
            top: Math.min(menu.y, window.innerHeight - 100),
          }}
        >
          <button className="menu-item" onClick={() => connectPeer(menu.peer)}>
            {t("连接")}
          </button>
          <button
            className="menu-item"
            onClick={() => {
              const p = menu.peer;
              setMenu(null);
              openFiles(`ws://${p.ip}:${p.port}`, "", p.name || `${p.ip}:${p.port}`, p.locked);
            }}
          >
            {t("文件管理")}
          </button>
        </div>
      )}

      {renameDev && (
        <div className="modal-mask">
          <div className="modal">
            <h3>{t("重命名")}</h3>
            <input
              className="fm-dialog-input"
              autoFocus
              value={renameDev.value}
              onChange={(e) => setRenameDev({ ...renameDev, value: e.target.value })}
              onKeyDown={(e) => {
                if (e.key === "Enter") {
                  const v = renameDev.value.trim();
                  if (!v) return;
                  const dv = renameDev;
                  setRenameDev(null);
                  invoke("rename_device", { url: dv.url, name: v }).catch(console.error);
                } else if (e.key === "Escape") {
                  setRenameDev(null);
                }
              }}
            />
            <div className="modal-actions">
              <button className="btn" onClick={() => setRenameDev(null)}>
                {t("取消")}
              </button>
              <button
                className="btn primary"
                onClick={() => {
                  const v = renameDev.value.trim();
                  if (!v) return;
                  const dv = renameDev;
                  setRenameDev(null);
                  invoke("rename_device", { url: dv.url, name: v }).catch(console.error);
                }}
              >
                {t("确认")}
              </button>
            </div>
          </div>
        </div>
      )}

      {delDev && (
        <div className="modal-mask">
          <div className="modal">
            <h3>{t("删除")}</h3>
            <div className="hint">{delDev.name || delDev.url}</div>
            <div className="modal-actions">
              <button className="btn" onClick={() => setDelDev(null)}>
                {t("取消")}
              </button>
              <button
                className="btn primary"
                onClick={() => {
                  const url = delDev.url;
                  setDelDev(null);
                  invoke("forget_device", { url }).catch(console.error);
                }}
              >
                {t("确认")}
              </button>
            </div>
          </div>
        </div>
      )}
    </div>
  );
}
