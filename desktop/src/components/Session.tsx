import { forwardRef, useEffect, useImperativeHandle, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import type { MonitorInfo, Target, Welcome } from "../lib/types";
import { RemoteClient } from "../lib/ws";
import { GlRenderer, type Tile } from "../lib/glrender";
import { codeToKey } from "../lib/keymap";
import { useApp } from "../lib/app-context";
import SessionMenu, { type MenuState } from "./SessionMenu";

async function inflate(data: Uint8Array<ArrayBuffer>): Promise<Uint8Array<ArrayBuffer>> {
  const DS = (window as any).DecompressionStream;
  const stream = new Blob([data]).stream().pipeThrough(new DS("deflate"));
  const buf = await new Response(stream).arrayBuffer();
  return new Uint8Array(buf);
}

function clamp01(v: number) {
  return v < 0 ? 0 : v > 1 ? 1 : v;
}

export const PRESET_LABEL: Record<string, string> = {
  smooth: "流畅",
  balance: "均衡",
  hd: "高清",
  ultra: "超高清",
};
export const CODEC_LABEL: Record<string, string> = {
  auto: "自研差分",
  lossless: "无损瓦片差分",
  webp: "WebP",
  h264: "H.264 视频",
  h265: "H.265 硬件",
};

function formatRate(kbps: number) {
  return kbps >= 1000 ? `${(kbps / 1000).toFixed(1)} Mbps` : `${kbps} kbps`;
}

const SCAN_CTRL = 0x1d;
const SCAN_V = 0x2f;
const PASTE_CHUNK = 384 * 1024;

function joinPath(dir: string, name: string) {
  return /[\\/]$/.test(dir) ? dir + name : dir + "\\" + name;
}

type GateIconName = "link" | "lock" | "wait" | "shield" | "warn" | "power" | "pause";

function GateIcon({ name }: { name: GateIconName }) {
  const base = {
    width: 26,
    height: 26,
    viewBox: "0 0 24 24",
    fill: "none",
    stroke: "currentColor",
    strokeWidth: 1.7,
    strokeLinecap: "round" as const,
    strokeLinejoin: "round" as const,
  };
  switch (name) {
    case "lock":
      return (
        <svg {...base}>
          <rect x="5" y="10.5" width="14" height="9.5" rx="2" />
          <path d="M8 10.5V7a4 4 0 0 1 8 0v3.5" />
        </svg>
      );
    case "wait":
      return (
        <svg {...base}>
          <circle cx="12" cy="12" r="8.5" />
          <path d="M12 7.5V12l3 2" />
        </svg>
      );
    case "shield":
      return (
        <svg {...base}>
          <path d="M12 3.5 19 6v5.5c0 4.4-3 7.4-7 9-4-1.6-7-4.6-7-9V6l7-2.5Z" />
          <path d="m9.2 11.8 2 2 3.6-3.8" />
        </svg>
      );
    case "warn":
      return (
        <svg {...base}>
          <path d="M12 4.5 21 20H3L12 4.5Z" />
          <path d="M12 10.5v4" />
          <path d="M12 17.4h.01" />
        </svg>
      );
    case "power":
      return (
        <svg {...base}>
          <path d="M12 3.5v8" />
          <path d="M6.8 6.6a8 8 0 1 0 10.4 0" />
        </svg>
      );
    case "pause":
      return (
        <svg {...base}>
          <circle cx="12" cy="12" r="8.5" />
          <path d="M10.2 9v6M13.8 9v6" />
        </svg>
      );
    default:
      return (
        <svg {...base}>
          <path d="M10.2 13.8a4.2 4.2 0 0 0 5.9 0l2.6-2.6a4.2 4.2 0 0 0-5.9-5.9l-1.4 1.4" />
          <path d="M13.8 10.2a4.2 4.2 0 0 0-5.9 0l-2.6 2.6a4.2 4.2 0 0 0 5.9 5.9l1.4-1.4" />
        </svg>
      );
  }
}

// 把服务端/浏览器给出的原始错误翻译成标题 + 说明
function describeError(msg: string): { title: string; detail: string } {
  if (/密码/.test(msg)) {
    return {
      title: "连接密码错误",
      detail: "密码不正确，请确认后重新输入被控端的连接密码。",
    };
  }
  if (/验证码/.test(msg)) {
    return {
      title: "验证码错误",
      detail: "验证码不正确或已过期，请重新输入。",
    };
  }
  if (/拒绝/.test(msg)) {
    return { title: "对方拒绝了连接", detail: "被控端操作者拒绝了本次连接请求。" };
  }
  if (/握手/.test(msg)) {
    return {
      title: "连接握手失败",
      detail: "与被控端协议不匹配，请确认双方使用同一版本的 X远控。",
    };
  }
  if (/地址无效/.test(msg)) {
    return { title: "地址无效", detail: "请检查设备地址格式，例如 192.168.1.10。" };
  }
  if (msg) return { title: "连接失败", detail: msg };
  return { title: "连接失败", detail: "发生了未知错误，请稍后重试。" };
}

export interface SessionHandle {
  setPreset: (p: string) => void;
  setCodec: (c: string) => void;
  selectMonitor: (id: number) => void;
  toggleFullscreen: () => void;
  toggleClickOnly: () => void;
  toggleHud: () => void;
  openTerminal: () => void;
  openFiles: () => void;
  askReboot: () => void;
}

export interface SessionStats {
  width: number;
  height: number;
  fps: number;
  kbps: number;
  latency: number;
}

interface SessionProps {
  target: Target;
  active: boolean;
  // 有确认弹窗覆盖时，停止向被控端转发鼠标键盘
  blocked?: boolean;
  onClose: () => void;
  onStatus?: (s: MenuState) => void;
  onStats?: (s: SessionStats) => void;
}

type Status = "connecting" | "password" | "waiting" | "verify" | "connected" | "error" | "closed" | "paused";

// 无操作（未动鼠标/键盘/滚轮）超过该时长自动暂停
const IDLE_PAUSE_MS = 60_000;

const Session = forwardRef<SessionHandle, SessionProps>(function Session(
  { target, active, blocked, onClose, onStatus, onStats },
  ref
) {
  const { settings, t } = useApp();
  const textureRender = !!settings?.textureRender;
  const autoPause = !!settings?.autoPause;
  const settingsRef = useRef(settings);
  settingsRef.current = settings;

  const [status, setStatus] = useState<Status>(
    target.askPassword ? "password" : "connecting"
  );
  const [errMsg, setErrMsg] = useState("");
  const [monitors, setMonitors] = useState<MonitorInfo[]>([]);
  const [selected, setSelected] = useState(-1);
  const [preset, setPreset] = useState("hd");
  const [codec, setCodec] = useState("auto");
  const [codecs, setCodecs] = useState<string[]>(["auto", "lossless"]);
  // 编码切换的尝试状态：pending 持续显示，ok/fail 短暂显示后自动消失
  const [codecTry, setCodecTry] = useState<{
    codec: string;
    phase: "pending" | "ok" | "fail";
    msg?: string;
  } | null>(null);
  const [isFs, setIsFs] = useState(false);
  // 隐藏鼠标轨迹（默认开启）：没按住左右键时不转发鼠标轨迹；按住拖动时照常转发
  const [clickOnly, setClickOnly] = useState(true);
  const clickOnlyRef = useRef(false);
  clickOnlyRef.current = clickOnly;
  // 左上角监测信息浮层（与网页端一致）
  const [showHud, setShowHud] = useState(true);
  const [hudData, setHudData] = useState({
    width: 0,
    height: 0,
    fps: 0,
    kbps: 0,
    latency: 0,
  });
  const [code, setCode] = useState("");
  const [pwInput, setPwInput] = useState("");
  const [rebootAsk, setRebootAsk] = useState(false);
  const [notice, setNotice] = useState<string | null>(null);
  // 粘贴文件进度（null 表示不在粘贴）
  const [pasteProgress, setPasteProgress] = useState<{ pct: number; name: string } | null>(null);

  const canvasRef = useRef<HTMLCanvasElement | null>(null);
  const stageRef = useRef<HTMLDivElement | null>(null);
  const clientRef = useRef<RemoteClient | null>(null);
  const glRef = useRef<GlRenderer | null>(null);
  const welcomeRef = useRef<Welcome | null>(null);
  const selectedRef = useRef(-1);
  const pressedRef = useRef<Set<number>>(new Set());
  const downRef = useRef(false);
  const lastMoveRef = useRef(0);
  const chainRef = useRef<Promise<void>>(Promise.resolve());
  const connectRef = useRef<(retry?: boolean) => void>(() => {});
  const passwordRef = useRef(target.password);
  const clipRef = useRef("");
  // 全屏下的右上角菜单展开时同样暂停输入
  const [fsMenuOpen, setFsMenuOpen] = useState(false);
  // 进入控制界面先输密码的会话，提交过一次后就不再拦截自动连接
  const gateDoneRef = useRef(!target.askPassword);
  const blockedRef = useRef(false);
  blockedRef.current = !!blocked || fsMenuOpen;

  // 文件粘贴：暂存目录应答、上传完成等待、防重入
  const pasteBusyRef = useRef(false);  const pasteSuppressVRef = useRef(false);
  const pasteSeqRef = useRef(1);
  const pasteDirResolveRef = useRef<
    ((r: { ok: boolean; path: string; message: string }) => void) | null
  >(null);
  const pasteDoneRef = useRef<Map<number, (ok: boolean, message: string) => void>>(new Map());
  // 本次连接是否成功握手过：区分「连不上」和「连上后断开」
  const connectedOnceRef = useRef(false);
  // 连接超时计时器：10 秒内未建立连接则判定为无法连接
  const connectTimerRef = useRef<number | null>(null);
  // 意外断开自动重连：最多 3 次，退避 2s×n
  const retryRef = useRef(0);
  const retryTimerRef = useRef<number | null>(null);
  const disposedRef = useRef(false);
  const autoPauseRef = useRef(false);
  autoPauseRef.current = autoPause;
  // 最近一次本机操作时间，用于无操作超时自动暂停
  const lastActivityRef = useRef(Date.now());
  // 供 onClose 判断当前状态，避免在 setStatus 更新函数里做副作用
  const statusRef = useRef<Status>(target.askPassword ? "password" : "connecting");
  statusRef.current = status;
  // H.264 视频解码器（WebCodecs VideoDecoder），仅在 codec=h264 时惰性创建
  const decoderRef = useRef<any>(null);
  const decoderKindRef = useRef<"h264" | "h265" | "">("");
  // 视频帧时间戳（微秒），严格递增，WebCodecs 要求
  const videoTsRef = useRef(0);
  // 当前正在尝试切换到的编码（null 表示无切换进行中）
  const codecTryRef = useRef<{ codec: string } | null>(null);
  const codecRef = useRef("auto");
  codecRef.current = codec;
  const codecTryTimeoutRef = useRef(0);
  const codecTryClearRef = useRef(0);
  // 本机无法解码当前视频编码时置位，避免每帧重复重建解码器
  const decFailRef = useRef(false);

  // 弹窗/菜单盖上来时把手上的按键放掉，避免被控端卡住
  useEffect(() => {
    if (!blockedRef.current) return;
    const c = clientRef.current;
    if (c) pressedRef.current.forEach((scan) => c.key(scan, false, false));
    pressedRef.current.clear();
    downRef.current = false;
  }, [blocked, fsMenuOpen]);

  useEffect(() => {
    passwordRef.current = target.password;
  }, [target.id, target.password]);

  useEffect(() => {
    if (!notice) return;
    const timer = window.setTimeout(() => setNotice(null), 3000);
    return () => window.clearTimeout(timer);
  }, [notice]);

  const onStatusRef = useRef(onStatus);
  onStatusRef.current = onStatus;

  const onStatsRef = useRef(onStats);
  onStatsRef.current = onStats;

  const statsAcc = useRef({ frames: 0, bytes: 0, w: 0, h: 0, t0: performance.now() });
  // 网络延迟（ping/pong 往返毫秒）
  const latencyRef = useRef(0);
  const pingSentRef = useRef(0);
  const pingPendingRef = useRef(false);

  useEffect(() => {
    const timer = setInterval(() => {
      const a = statsAcc.current;
      const now = performance.now();
      const dt = Math.max((now - a.t0) / 1000, 0.001);
      // 每秒发一次 ping 测往返延迟（上一次还没回来就跳过，避免堆积）
      const c = clientRef.current;
      if (c && !pingPendingRef.current) {
        pingSentRef.current = Date.now();
        pingPendingRef.current = true;
        c.ping(pingSentRef.current);
      }
      onStatsRef.current?.({
        width: a.w,
        height: a.h,
        fps: Math.round(a.frames / dt),
        kbps: Math.round((a.bytes * 8) / dt / 1000),
        latency: latencyRef.current,
      });
      setHudData({
        width: a.w,
        height: a.h,
        fps: Math.round(a.frames / dt),
        kbps: Math.round((a.bytes * 8) / dt / 1000),
        latency: latencyRef.current,
      });
      a.frames = 0;
      a.bytes = 0;
      a.t0 = now;
    }, 1000);
    return () => clearInterval(timer);
  }, []);

  useEffect(() => {
    onStatusRef.current?.({ preset, monitors, selected, isFs, clickOnly, codec, codecs, hud: showHud });
  }, [preset, monitors, selected, isFs, clickOnly, codec, codecs, showHud]);

  useEffect(() => {
    glRef.current = null;
  }, [textureRender]);

  function currentMonitor(): MonitorInfo | null {
    const w = welcomeRef.current;
    if (!w || w.monitors.length === 0) return null;
    return (
      w.monitors.find((m) => m.id === selectedRef.current) ??
      w.monitors.find((m) => m.primary) ??
      w.monitors[0]
    );
  }

  function toRemote(e: { clientX: number; clientY: number }, clamp: boolean) {
    const c = canvasRef.current;
    const mon = currentMonitor();
    if (!c || !mon) return null;
    const r = c.getBoundingClientRect();
    if (r.width === 0 || r.height === 0) return null;
    let fx = (e.clientX - r.left) / r.width;
    let fy = (e.clientY - r.top) / r.height;
    if (!clamp && (fx < 0 || fx > 1 || fy < 0 || fy > 1)) return null;
    fx = clamp01(fx);
    fy = clamp01(fy);
    return {
      x: Math.round(mon.x + fx * mon.w),
      y: Math.round(mon.y + fy * mon.h),
    };
  }

  function ensureGl(canvas: HTMLCanvasElement): GlRenderer | null {
    if (glRef.current) return glRef.current;
    try {
      glRef.current = new GlRenderer(canvas);
    } catch {
      glRef.current = null;
    }
    return glRef.current;
  }

  function clearCodecTryTimers() {
    if (codecTryTimeoutRef.current) {
      window.clearTimeout(codecTryTimeoutRef.current);
      codecTryTimeoutRef.current = 0;
    }
    if (codecTryClearRef.current) {
      window.clearTimeout(codecTryClearRef.current);
      codecTryClearRef.current = 0;
    }
  }

  // 切换成功：显示「已切换：X」，短暂后自动消失
  function finishCodecOk() {
    const pending = codecTryRef.current;
    if (!pending) return; // 没有进行中的切换（如已在用该编码），不打扰
    codecTryRef.current = null;
    clearCodecTryTimers();
    setCodecTry({ codec: pending.codec, phase: "ok" });
    codecTryClearRef.current = window.setTimeout(() => setCodecTry(null), 2200);
  }

  // 切换失败：显示失败原因；revert 为真时把选项与对端一并改回自研差分
  function finishCodecFail(msg: string, revert: boolean) {
    const pending = codecTryRef.current;
    const codecId = pending?.codec ?? codecRef.current;
    codecTryRef.current = null;
    clearCodecTryTimers();
    setCodecTry({ codec: codecId, phase: "fail", msg });
    codecTryClearRef.current = window.setTimeout(() => setCodecTry(null), 4000);
    if (revert && codecRef.current !== "auto") {
      closeDecoder();
      codecRef.current = "auto";
      setCodec("auto");
      clientRef.current?.setCodec("auto");
      invoke("set_device_codec", { url: target.url, codec: "auto" }).catch(console.error);
    }
  }

  function closeDecoder() {
    const d = decoderRef.current;
    decoderRef.current = null;
    decoderKindRef.current = "";
    decFailRef.current = false;
    videoTsRef.current = 0;
    if (d) {
      try {
        d.close();
      } catch {
        /* ignore */
      }
    }
  }

  function drawVideoFrame(frame: any) {
    const canvas = canvasRef.current;
    if (!canvas) return;
    const vw = frame.displayWidth || frame.codedWidth || 0;
    const vh = frame.displayHeight || frame.codedHeight || 0;
    if (vw && vh) {
      statsAcc.current.w = vw;
      statsAcc.current.h = vh;
      const useGl = !!settingsRef.current?.textureRender;
      if (useGl) {
        const gl = ensureGl(canvas);
        if (gl) gl.drawFull(frame, vw, vh);
      } else {
        const ctx = canvas.getContext("2d", { alpha: false });
        if (ctx) {
          if (canvas.width !== vw || canvas.height !== vh) {
            canvas.width = vw;
            canvas.height = vh;
          }
          ctx.drawImage(frame, 0, 0, vw, vh);
        }
      }
      finishCodecOk();
    }
  }

  // 惰性创建视频解码器（H.264 / H.265）；返回 null 表示当前环境不支持 WebCodecs
  function ensureDecoder(kind: "h264" | "h265"): any | null {
    if (decFailRef.current) return null;
    const cur = decoderRef.current;
    if (cur && decoderKindRef.current === kind) return cur;
    closeDecoder();
    const VD = (window as any).VideoDecoder;
    if (!VD) {
      decFailRef.current = true;
      finishCodecFail(t("本机不支持视频解码，请切换其他编码"), true);
      return null;
    }
    try {
      const dec = new VD({
        output: (frame: any) => {
          try {
            drawVideoFrame(frame);
          } finally {
            frame.close?.();
          }
        },
        error: () => {
          closeDecoder();
          decFailRef.current = true;
          finishCodecFail(t("视频解码失败，请切换其他编码"), true);
        },
      });
      const config =
        kind === "h265"
          ? { codec: "hvc1.1.6.L120.B0", optimizeForLatency: true, hevc: { format: "annexb" } }
          : { codec: "avc1.42E01E", optimizeForLatency: true, avc: { format: "annexb" } };
      dec.configure(config);
      decoderRef.current = dec;
      decoderKindRef.current = kind;
      return dec;
    } catch {
      decoderRef.current = null;
      decoderKindRef.current = "";
      decFailRef.current = true;
      finishCodecFail(t("本机不支持该视频编码，请切换其他编码"), true);
      return null;
    }
  }

  async function handleFrame(buf: ArrayBuffer) {
    if (buf.byteLength < 10) return;
    const dv = new DataView(buf);
    const kind = dv.getUint8(0);
    const flags = dv.getUint8(1);
    const w = dv.getUint16(2, true);
    const h = dv.getUint16(4, true);
    const len = dv.getUint32(6, true);
    const payload = new Uint8Array(buf, 10, Math.min(len, buf.byteLength - 10));
    const canvas = canvasRef.current;
    if (!canvas || w === 0 || h === 0) return;
    statsAcc.current.w = w;
    statsAcc.current.h = h;
    const useGl = !!settingsRef.current?.textureRender;

    if (kind === 1) {
      if ((flags & 4) !== 0 && codecRef.current !== "auto") {
        finishCodecFail(t("该编码方式不可用，已回退到自研差分"), true);
      }
      const bmp = await createImageBitmap(new Blob([payload], { type: "image/jpeg" }));
      if (useGl) {
        ensureGl(canvas)?.drawFull(bmp, w, h);
      } else {
        const ctx = canvas.getContext("2d", { alpha: false });
        if (ctx) {
          if (canvas.width !== w || canvas.height !== h) {
            canvas.width = w;
            canvas.height = h;
          }
          ctx.drawImage(bmp, 0, 0, w, h);
        }
      }
      bmp.close?.();
      return;
    }

    if (kind === 2) {
      const bmp = await createImageBitmap(new Blob([payload], { type: "image/webp" }));
      if (useGl) {
        ensureGl(canvas)?.drawFull(bmp, w, h);
      } else {
        const ctx = canvas.getContext("2d", { alpha: false });
        if (ctx) {
          if (canvas.width !== w || canvas.height !== h) {
            canvas.width = w;
            canvas.height = h;
          }
          ctx.drawImage(bmp, 0, 0, w, h);
        }
      }
      bmp.close?.();
      finishCodecOk();
      return;
    }

    if (kind === 3 || kind === 4) {
      const dec = ensureDecoder(kind === 4 ? "h265" : "h264");
      const Chunk = (window as any).EncodedVideoChunk;
      if (!dec || !Chunk) return;
      try {
        videoTsRef.current += 33333; // 固定步长，严格递增
        dec.decode(
          new Chunk({
            type: (flags & 2) !== 0 ? "key" : "delta",
            timestamp: videoTsRef.current,
            data: payload,
          })
        );
      } catch {
        /* 等待下一个关键帧 */
      }
      return;
    }

    let data = payload;
    if ((flags & 1) !== 0) data = await inflate(payload);
    const tiles: Tile[] = [];
    let off = 2;
    const dirty = data[0] | (data[1] << 8);
    for (let i = 0; i < dirty; i++) {
      if (off + 6 > data.length) break;
      const x = data[off] | (data[off + 1] << 8);
      const y = data[off + 2] | (data[off + 3] << 8);
      const tw = data[off + 4];
      const th = data[off + 5];
      off += 6;
      const bytes = tw * th * 4;
      if (tw === 0 || th === 0 || off + bytes > data.length) break;
      tiles.push({ x, y, w: tw, h: th, data: data.subarray(off, off + bytes) });
      off += bytes;
    }

    if (useGl) {
      ensureGl(canvas)?.drawTiles(tiles, w, h);
      return;
    }

    const ctx = canvas.getContext("2d", { alpha: false });
    if (!ctx) return;
    if (canvas.width !== w || canvas.height !== h) {
      canvas.width = w;
      canvas.height = h;
    }
    for (const tile of tiles) {
      const img = new ImageData(
        new Uint8ClampedArray(tile.data.buffer, tile.data.byteOffset, tile.data.byteLength),
        tile.w,
        tile.h
      );
      ctx.putImageData(img, tile.x, tile.y);
    }
  }

  // 建立连接
  useEffect(() => {
    disposedRef.current = false;
    async function connect(retry = false) {
      if (!retry) retryRef.current = 0;
      if (retryTimerRef.current) {
        window.clearTimeout(retryTimerRef.current);
        retryTimerRef.current = null;
      }
      clientRef.current?.close();
      closeDecoder();
      if (connectTimerRef.current) {
        window.clearTimeout(connectTimerRef.current);
        connectTimerRef.current = null;
      }
      const clearTimer = () => {
        if (connectTimerRef.current) {
          window.clearTimeout(connectTimerRef.current);
          connectTimerRef.current = null;
        }
      };
      connectedOnceRef.current = false;
      latencyRef.current = 0;
      pingPendingRef.current = false;
      setStatus("connecting");
      setErrMsg("");
      setCode("");
      // 9 位纯数字是中继 ID，由 Rust 侧换成中继的 ws 地址；其余地址原样返回
      let url = target.url;
      try {
        url = await invoke<string>("resolve_target", { url: target.url });
      } catch (e) {
        if (disposedRef.current) return;
        setErrMsg(String(e));
        setStatus("error");
        return;
      }
      if (disposedRef.current) return;
      const client = new RemoteClient(url, passwordRef.current, target.name ?? "", {
        onWelcome: (w) => {
          clearTimer();
          retryRef.current = 0;
          connectedOnceRef.current = true;
          welcomeRef.current = w;
          // 连上之后标签名改用被控设备名
          if (w.name) {
            invoke("rename_session", { id: target.id, name: w.name }).catch(console.error);
          }
          // 记录连接过的设备，供主界面卡片展示
          invoke("remember_device", {
            url: target.url,
            name: w.name || target.label,
            password: passwordRef.current,
            platform: w.os,
          }).catch(console.error);
          setMonitors(w.monitors);
          const prim = w.monitors.find((m) => m.primary) ?? w.monitors[0];
          if (prim) {
            selectedRef.current = prim.id;
            setSelected(prim.id);
          }
          setPreset("hd");
          client.setPreset("hd");
          let list = w.codecs && w.codecs.length ? w.codecs : ["auto", "lossless"];
          // 客户端不支持 WebCodecs 时移除视频编码，避免菜单出现死点
          if (!("VideoDecoder" in window)) {
            list = list.filter((x) => x !== "h264" && x !== "h265");
          }
          setCodecs(list);
          // 优先恢复该设备上次选择的编码方式，失效则沿用对端建议
          const remembered = settingsRef.current?.codecs?.[target.url];
          const c =
            remembered && list.includes(remembered)
              ? remembered
              : w.codec && list.includes(w.codec)
                ? w.codec
                : "auto";
          setCodec(c);
          client.setCodec(c);
          setStatus("connected");
        },
        onWaiting: () => {
          clearTimer();
          setStatus("waiting");
        },
        onNeedCode: () => {
          clearTimer();
          setStatus("verify");
        },
        onError: (message) => {
          clearTimer();
          setErrMsg(message);
          setStatus("error");
        },
        onClose: () => {
          clearTimer();
          if (disposedRef.current) return;
          const s = statusRef.current;
          if (s === "error" || s === "verify") return;
          // 自动暂停且窗口不可见时不重连，等恢复可见后由 visibilitychange 处理
          if (autoPauseRef.current && document.visibilityState === "hidden") {
            setStatus((cur) => (cur === "paused" ? cur : "paused"));
            return;
          }
          // 意外断开自动重连：最多 3 次，2s / 4s / 6s
          if (retryRef.current < 3) {
            retryRef.current += 1;
            setStatus("connecting");
            const wait = 2000 * retryRef.current;
            retryTimerRef.current = window.setTimeout(() => {
              retryTimerRef.current = null;
              if (!disposedRef.current) connectRef.current(true);
            }, wait);
            return;
          }
          setStatus("closed");
        },
        onFrame: (buf) => {
          statsAcc.current.frames += 1;
          statsAcc.current.bytes += buf.byteLength;
          chainRef.current = chainRef.current.then(() => handleFrame(buf)).catch(() => {});
        },
        onClipboard: (text) => {
          if (!text || text === clipRef.current) return;
          clipRef.current = text;
          writeClipboard(text);
        },
        onReboot: (ok) => setNotice(ok ? "重启指令已发送" : "重启失败"),
        onPong: (ts) => {
          if (!pingPendingRef.current) return;
          pingPendingRef.current = false;
          latencyRef.current = Math.max(0, Date.now() - ts);
        },
        onNotice: (message) => setNotice(message),
        onPasteDir: (_id, ok, path, message) => {
          const resolve = pasteDirResolveRef.current;
          if (!resolve) return;
          pasteDirResolveRef.current = null;
          resolve({ ok, path, message });
        },
        onFsResult: (id, msg) => {
          if (msg.kind !== "uploadStart" || msg.ok !== false) return;
          const done = pasteDoneRef.current.get(id);
          if (!done) return;
          pasteDoneRef.current.delete(id);
          done(false, typeof msg.message === "string" ? msg.message : "上传失败");
        },
        onFsUploadDone: (id, ok, message) => {
          const done = pasteDoneRef.current.get(id);
          if (!done) return;
          pasteDoneRef.current.delete(id);
          done(ok, message);
        },
      });
      clientRef.current = client;
      client.connect();
      // 10 秒内未建立连接则判定为无法连接
      connectTimerRef.current = window.setTimeout(() => {
        connectTimerRef.current = null;
        client.close();
        clientRef.current = null;
        setStatus("closed");
      }, 10000);
    }
    connectRef.current = connect;
    // 由主界面连接进来的会话先在控制界面里输密码，再发起连接
    if (gateDoneRef.current) connect();
    return () => {
      disposedRef.current = true;
      if (connectTimerRef.current) {
        window.clearTimeout(connectTimerRef.current);
        connectTimerRef.current = null;
      }
      if (retryTimerRef.current) {
        window.clearTimeout(retryTimerRef.current);
        retryTimerRef.current = null;
      }
      clientRef.current?.close();
      clientRef.current = null;
      closeDecoder();
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [target.id, target.url, target.password, target.name]);

  // 自动暂停不活跃会话：窗口切到后台立即暂停；无操作满 60 秒同样暂停
  useEffect(() => {
    if (!autoPause) return;
    lastActivityRef.current = Date.now();
    function pause() {
      if (clientRef.current) {
        clientRef.current.close();
        clientRef.current = null;
        setStatus("paused");
      }
    }
    function onVis() {
      if (document.visibilityState === "hidden") {
        pause();
      } else if (!clientRef.current) {
        lastActivityRef.current = Date.now();
        connectRef.current();
      }
    }
    function bump() {
      lastActivityRef.current = Date.now();
    }
    const timer = window.setInterval(() => {
      if (
        document.visibilityState === "visible" &&
        clientRef.current &&
        Date.now() - lastActivityRef.current >= IDLE_PAUSE_MS
      ) {
        pause();
      }
    }, 5000);
    document.addEventListener("visibilitychange", onVis);
    window.addEventListener("mousemove", bump, { passive: true });
    window.addEventListener("mousedown", bump, { passive: true });
    window.addEventListener("wheel", bump, { passive: true });
    window.addEventListener("keydown", bump);
    return () => {
      document.removeEventListener("visibilitychange", onVis);
      window.removeEventListener("mousemove", bump);
      window.removeEventListener("mousedown", bump);
      window.removeEventListener("wheel", bump);
      window.removeEventListener("keydown", bump);
      window.clearInterval(timer);
    };
  }, [autoPause]);

  // 本机剪贴板文本与远端双向同步：控制窗口内复制即时发送，
  // 外部程序复制的文字由轮询补上；写入本机剪贴板走 Rust，不受焦点影响。
  useEffect(() => {
    if (!active) return;
    function push(text: string) {
      text = text.slice(0, 1_000_000);
      if (!text || text === clipRef.current) return;
      clipRef.current = text;
      clientRef.current?.clipboard(text);
    }
    function onCopy(e: ClipboardEvent) {
      let text = e.clipboardData?.getData("text/plain") || document.getSelection()?.toString() || "";
      if (!text) {
        const el = document.activeElement;
        if (el instanceof HTMLInputElement || el instanceof HTMLTextAreaElement) {
          const s = el.selectionStart ?? 0;
          const t = el.selectionEnd ?? 0;
          if (t > s) text = el.value.slice(s, t);
        }
      }
      push(text);
    }
    document.addEventListener("copy", onCopy);
    // 首次读取只记录当前剪贴板，不主动同步旧内容；之后检测到变化才发往远端
    let last: string | null = null;
    const timer = window.setInterval(() => {
      if (!clientRef.current) return;
      invoke<string>("read_clipboard_text")
        .then((text) => {
          if (last === null) {
            last = text;
            return;
          }
          if (text === last) return;
          last = text;
          push(text);
        })
        .catch(() => {});
    }, 700);
    return () => {
      document.removeEventListener("copy", onCopy);
      window.clearInterval(timer);
    };
  }, [active]);

  // 鼠标
  useEffect(() => {
    if (!active) return;
    function onMove(e: MouseEvent) {
      if (blockedRef.current) return;
      // 没按住按键时，鼠标停在菜单、工具条等界面元素上不转发轨迹，
      // 否则远端光标会被带跑，导致菜单项点不中
      if (!downRef.current && e.target !== canvasRef.current) return;
      if (clickOnlyRef.current && !downRef.current) return;
      const now = performance.now();
      if (now - lastMoveRef.current < 10) return;
      lastMoveRef.current = now;
      const r = toRemote(e, false);
      if (r) clientRef.current?.move(r.x, r.y);
      else if (downRef.current) {
        const c = toRemote(e, true);
        if (c) clientRef.current?.move(c.x, c.y);
      }
    }
    function onUp(e: MouseEvent) {
      if (blockedRef.current) return;
      if (!downRef.current) return;
      downRef.current = false;
      const r = toRemote(e, true);
      if (r) clientRef.current?.up(r.x, r.y, e.button === 3 ? 3 : e.button === 4 ? 4 : e.button);
    }
    window.addEventListener("mousemove", onMove);
    window.addEventListener("mouseup", onUp);
    return () => {
      window.removeEventListener("mousemove", onMove);
      window.removeEventListener("mouseup", onUp);
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [active]);

  // 键盘
  useEffect(() => {
    if (!active) return;
    function releaseAll() {
      const c = clientRef.current;
      if (!c) return;
      pressedRef.current.forEach((scan) => c.key(scan, false, false));
      pressedRef.current.clear();
      if (downRef.current) {
        downRef.current = false;
      }
    }
    function onDown(e: KeyboardEvent) {
      if (blockedRef.current) return;
      const el = document.activeElement as HTMLElement | null;
      if (el && /^(INPUT|SELECT|TEXTAREA)$/.test(el.tagName)) return;
      // Ctrl/⌘+V：本机剪贴板有文件就传到被控端再按键，否则照常转发
      if (
        (e.ctrlKey || e.metaKey) &&
        !e.shiftKey &&
        !e.altKey &&
        e.code === "KeyV"
      ) {
        e.preventDefault();
        pasteSuppressVRef.current = true;
        if (!e.repeat) void pasteFromClipboard();
        return;
      }
      const k = codeToKey(e.code);
      if (!k) return;
      e.preventDefault();
      if (e.repeat || pressedRef.current.has(k.scan)) return;
      pressedRef.current.add(k.scan);
      clientRef.current?.key(k.scan, k.extended, true);
    }
    function onUp(e: KeyboardEvent) {
      if (pasteSuppressVRef.current && e.code === "KeyV") {
        pasteSuppressVRef.current = false;
        e.preventDefault();
        return;
      }
      if (blockedRef.current) return;
      const k = codeToKey(e.code);
      if (!k) return;
      e.preventDefault();
      if (pressedRef.current.delete(k.scan)) {
        clientRef.current?.key(k.scan, k.extended, false);
      }
    }
    function onBlur() {
      releaseAll();
    }
    window.addEventListener("keydown", onDown);
    window.addEventListener("keyup", onUp);
    window.addEventListener("blur", onBlur);
    return () => {
      window.removeEventListener("keydown", onDown);
      window.removeEventListener("keyup", onUp);
      window.removeEventListener("blur", onBlur);
      releaseAll();
    };
  }, [active]);

  // 全屏状态
  useEffect(() => {
    const handler = () => setIsFs(!!document.fullscreenElement);
    document.addEventListener("fullscreenchange", handler);
    return () => document.removeEventListener("fullscreenchange", handler);
  }, []);

  function onCanvasMouseDown(e: React.MouseEvent) {
    e.preventDefault();
    if (blockedRef.current) return;
    const r = toRemote(e, true);
    if (!r) return;
    downRef.current = true;
    const btn = e.button === 3 ? 3 : e.button === 4 ? 4 : e.button;
    clientRef.current?.down(r.x, r.y, btn);
  }

  function onCanvasWheel(e: React.WheelEvent) {
    e.preventDefault();
    if (blockedRef.current) return;
    const r = toRemote(e, true);
    if (!r) return;
    const delta = -Math.round(e.deltaY);
    if (delta !== 0) clientRef.current?.wheel(r.x, r.y, delta);
  }

  function chooseMonitor(id: number) {
    selectedRef.current = id;
    setSelected(id);
    closeDecoder();
    clientRef.current?.selectMonitor(id);
  }

  function choosePreset(p: string) {
    setPreset(p);
    clientRef.current?.setPreset(p);
    setNotice(`${t("画质")}：${t(PRESET_LABEL[p] || p)}`);
  }

  function chooseCodec(c: string) {
    closeDecoder();
    setCodec(c);
    clientRef.current?.setCodec(c);
    // 与该设备绑定记忆，下次连接同一设备自动用回这个编码方式
    invoke("set_device_codec", { url: target.url, codec: c }).catch(console.error);
    clearCodecTryTimers();
    if (c === "auto" || c === "lossless") {
      // 自研差分/无损不依赖外部编解码器，切换即生效
      codecTryRef.current = null;
      setCodecTry({ codec: c, phase: "ok" });
      codecTryClearRef.current = window.setTimeout(() => setCodecTry(null), 2200);
    } else {
      // WebP/H.264/H.265：进入「尝试中」，等到首帧成功或收到回退/解码失败
      codecTryRef.current = { codec: c };
      setCodecTry({ codec: c, phase: "pending" });
      codecTryTimeoutRef.current = window.setTimeout(() => {
        if (codecTryRef.current?.codec === c) {
          finishCodecFail(t("切换超时，未收到画面"), true);
        }
      }, 6000);
    }
  }

  async function toggleFullscreen() {
    try {
      if (document.fullscreenElement) await document.exitFullscreen();
      else await stageRef.current?.requestFullscreen();
    } catch {
      /* 忽略 */
    }
  }

  function writeClipboard(text: string) {
    // 走 Rust 直接写系统剪贴板，不依赖 webview 是否获得焦点
    invoke("write_clipboard_text", { text }).catch(console.error);
  }

  // 在被控端按一次 Ctrl+V（剪贴板已在被控端设好文件列表）
  function pressCtrlV() {
    const c = clientRef.current;
    if (!c) return;
    const hadCtrl = pressedRef.current.has(SCAN_CTRL);
    if (!hadCtrl) c.key(SCAN_CTRL, false, true);
    c.key(SCAN_V, false, true);
    window.setTimeout(() => {
      c.key(SCAN_V, false, false);
      if (!hadCtrl) c.key(SCAN_CTRL, false, false);
    }, 25);
  }

  async function uploadPasteFile(
    c: RemoteClient,
    local: string,
    dest: string,
    size: number,
    onSent?: (sent: number) => void
  ) {
    const id = pasteSeqRef.current++;
    const done = new Promise<{ ok: boolean; message: string }>((resolve) => {
      pasteDoneRef.current.set(id, (ok, message) => resolve({ ok, message }));
      window.setTimeout(() => {
        if (pasteDoneRef.current.delete(id)) resolve({ ok: false, message: "上传超时" });
      }, 120_000);
    });
    c.fsUploadStart(id, dest);
    let sent = 0;
    for (let off = 0; off < size; off += PASTE_CHUNK) {
      const len = Math.min(PASTE_CHUNK, size - off);
      const b64 = await invoke<string>("local_read_chunk", { path: local, offset: off, len });
      c.fsUploadChunk(id, b64);
      sent += len;
      onSent?.(sent);
    }
    c.fsUploadEnd(id);
    const r = await done;
    if (!r.ok) throw new Error(r.message || "上传失败");
  }

  // 本机剪贴板里有文件/文件夹：上传到被控端暂存目录，设好被控端剪贴板再按 Ctrl+V，
  // 让资源管理器把文件落到焦点所在的目录；没有文件就照常转发 Ctrl+V。
  async function pasteFromClipboard() {
    if (pasteBusyRef.current) return;
    const c = clientRef.current;
    if (!c) return;
    let files: string[] = [];
    try {
      files = await invoke<string[]>("clipboard_files");
    } catch {
      files = [];
    }
    if (!files.length) {
      pressCtrlV();
      return;
    }
    pasteBusyRef.current = true;
    try {
      const id = pasteSeqRef.current++;
      const res = await new Promise<{ ok: boolean; path: string; message: string } | null>(
        (resolve) => {
          pasteDirResolveRef.current = resolve;
          c.pasteBegin(id);
          window.setTimeout(() => {
            if (pasteDirResolveRef.current === resolve) {
              pasteDirResolveRef.current = null;
              resolve(null);
            }
          }, 5000);
        }
      );
      if (!res || !res.ok) {
        setNotice(res?.message || "粘贴失败");
        pressCtrlV();
        return;
      }
      const dirs: string[] = [];
      const uploads: Array<{ local: string; dest: string; size: number }> = [];
      const staged: string[] = [];
      for (const local of files) {
        let meta: { name: string; size: number; isDir: boolean };
        try {
          meta = await invoke("local_file_meta", { path: local });
        } catch {
          continue;
        }
        const dest = joinPath(res.path, meta.name);
        staged.push(dest);
        if (meta.isDir) {
          let tree: { dirs: string[]; files: Array<{ path: string; rel: string; size: number }> };
          try {
            tree = await invoke("local_collect_tree", { path: local });
          } catch {
            setNotice("读取文件夹失败");
            continue;
          }
          for (const d of tree.dirs) dirs.push(d === "." ? dest : joinPath(dest, d));
          for (const f of tree.files) {
            uploads.push({ local: f.path, dest: joinPath(dest, f.rel), size: f.size });
          }
        } else {
          uploads.push({ local, dest, size: meta.size });
        }
      }
      if (!staged.length) {
        setNotice("粘贴失败");
        return;
      }
      if (dirs.length) c.pasteMkdir(dirs);
      const total = uploads.reduce((a, u) => a + u.size, 0);
      const showProgress = total > 0;
      if (showProgress) {
        const firstName = uploads[0].dest.split(/[\\/]/).pop() || "";
        setPasteProgress({ pct: 0, name: firstName });
      }
      let base = 0;
      for (const u of uploads) {
        const name = u.dest.split(/[\\/]/).pop() || "";
        if (showProgress) {
          setPasteProgress({ pct: Math.round((base / total) * 100), name });
        }
        await uploadPasteFile(c, u.local, u.dest, u.size, (sent) => {
          if (total > 0) {
            const pct = Math.min(100, Math.round(((base + sent) / total) * 100));
            setPasteProgress({ pct, name });
          }
        });
        base += u.size;
      }
      if (showProgress) setPasteProgress({ pct: 100, name: "" });
      // 暂存文件已就位，交给被控端设好剪贴板后自行模拟 Ctrl+V 完成粘贴
      c.pasteSetClipboard(staged);
    } catch (e) {
      setNotice("粘贴失败");
      console.error(e);
    } finally {
      pasteBusyRef.current = false;
      window.setTimeout(() => setPasteProgress(null), 450);
    }
  }

  function openTermTab() {
    invoke("open_terminal", {
      url: target.url,
      password: passwordRef.current,
      label: target.label,
      name: target.name,
    }).catch(console.error);
  }

  function openFilesTab() {
    invoke("open_files", {
      url: target.url,
      password: passwordRef.current,
      label: target.label,
      name: target.name,
    }).catch(console.error);
  }

  function doReboot() {
    setRebootAsk(false);
    clientRef.current?.reboot();
  }

  function submitCode() {
    if (!/^\d{6}$/.test(code)) return;
    clientRef.current?.verify(code);
  }

  function submitGate() {
    gateDoneRef.current = true;
    passwordRef.current = pwInput;
    setPwInput("");
    setStatus("connecting");
    connectRef.current();
  }

  function retryPassword() {
    passwordRef.current = pwInput;
    setPwInput("");
    connectRef.current();
  }

  const passwordError = status === "error" && /密码|password/i.test(errMsg);
  const errInfo = describeError(errMsg);
  const gateDevice = target.name || target.label;

  useImperativeHandle(ref, () => ({
    setPreset: choosePreset,
    setCodec: chooseCodec,
    selectMonitor: chooseMonitor,
    toggleFullscreen: () => {
      void toggleFullscreen();
    },
    toggleClickOnly: () => {
      setClickOnly((v) => !v);
    },
    toggleHud: () => {
      setShowHud((v) => !v);
    },
    openTerminal: () => {
      openTermTab();
    },
    openFiles: () => {
      openFilesTab();
    },
    askReboot: () => {
      setRebootAsk(true);
    },
  }));

  return (
    <div
      className={"session" + (isFs ? " fs" : "")}
      ref={stageRef}
      style={{ display: active ? undefined : "none" }}
    >
      <div className="stage">
        <canvas
          key={textureRender ? "gl" : "2d"}
          ref={canvasRef}
          width={1280}
          height={720}
          onMouseDown={onCanvasMouseDown}
          onWheel={onCanvasWheel}
          onContextMenu={(e) => e.preventDefault()}
        />
        {status === "connected" && showHud && (
          <div className="session-hud">
            <div className="tip-row">
              <span>{t("设备名")}</span>
              <span>{target.name || target.label || "--"}</span>
            </div>
            <div className="tip-row">
              <span>{t("地址")}</span>
              <span>{target.url}</span>
            </div>
            <div className="tip-row">
              <span>{t("分辨率")}</span>
              <span>{hudData.width && hudData.height ? `${hudData.width} × ${hudData.height}` : "--"}</span>
            </div>
            <div className="tip-row">
              <span>{t("帧率")}</span>
              <span>{`${hudData.fps} fps`}</span>
            </div>
            <div className="tip-row">
              <span>{t("码率")}</span>
              <span>{formatRate(hudData.kbps)}</span>
            </div>
            <div className="tip-row">
              <span>{t("画质")}</span>
              <span>{t(PRESET_LABEL[preset] || preset)}</span>
            </div>
            <div className="tip-row">
              <span>{t("编码方式")}</span>
              <span>{t(CODEC_LABEL[codec] || codec)}</span>
            </div>
            <div className="tip-row">
              <span>{t("网络延迟")}</span>
              <span>{hudData.latency > 0 ? `${hudData.latency} ms` : "--"}</span>
            </div>
          </div>
        )}
        {status === "password" && (
          <div className="stage-gate">
            <div className="gate-panel">
              <div className="gate-icon">
                <GateIcon name="lock" />
              </div>
              <div className="gate-title">{t("输入连接密码")}</div>
              <div className="gate-sub">{t("该设备设置了连接密码，请输入后继续。")}</div>
              <div className="gate-device">{gateDevice}</div>
              <input
                className="gate-input"
                type="password"
                autoFocus
                value={pwInput}
                placeholder={t("被控端密码，无密码可留空")}
                onChange={(e) => setPwInput(e.target.value)}
                onKeyDown={(e) => {
                  if (e.key === "Enter") submitGate();
                }}
              />
              <div className="gate-actions">
                <button className="btn primary" onClick={submitGate}>
                  {t("连接")}
                </button>
                <button className="btn" onClick={onClose}>
                  {t("取消")}
                </button>
              </div>
            </div>
          </div>
        )}
        {status === "connecting" && (
          <div className="stage-gate">
            <div className="gate-panel">
              <div className="gate-icon">
                <span className="gate-spinner" />
              </div>
              <div className="gate-title">{t("正在连接")}</div>
              <div className="gate-sub">{t("正在与被控端建立连接，请稍候。")}</div>
              <div className="gate-device">{gateDevice}</div>
              <div className="gate-actions">
                <button className="btn" onClick={onClose}>
                  {t("取消")}
                </button>
              </div>
            </div>
          </div>
        )}
        {status === "waiting" && (
          <div className="stage-gate">
            <div className="gate-panel">
              <div className="gate-icon">
                <GateIcon name="wait" />
              </div>
              <div className="gate-title">{t("等待对方确认")}</div>
              <div className="gate-sub">{t("连接请求已发送，请在被控端点击接受。")}</div>
              <div className="gate-device">{gateDevice}</div>
              <div className="gate-actions">
                <button className="btn" onClick={onClose}>
                  {t("取消")}
                </button>
              </div>
            </div>
          </div>
        )}
        {status === "verify" && (
          <div className="stage-gate">
            <div className="gate-panel">
              <div className="gate-icon">
                <GateIcon name="shield" />
              </div>
              <div className="gate-title">{t("验证码校验")}</div>
              <div className="gate-sub">{t("被控端已显示 6 位验证码，输入以继续连接。")}</div>
              <input
                className="gate-input code"
                inputMode="numeric"
                maxLength={6}
                autoFocus
                value={code}
                onChange={(e) => setCode(e.target.value.replace(/\D/g, ""))}
                onKeyDown={(e) => {
                  if (e.key === "Enter") submitCode();
                }}
              />
              <div className="gate-actions">
                <button className="btn primary" onClick={submitCode}>
                  {t("确认")}
                </button>
                <button className="btn" onClick={onClose}>
                  {t("取消")}
                </button>
              </div>
            </div>
          </div>
        )}
        {status === "paused" && (
          <div className="stage-gate clickable" onClick={() => connectRef.current()}>
            <div className="gate-panel">
              <div className="gate-icon">
                <GateIcon name="pause" />
              </div>
              <div className="gate-title">{t("已暂停")}</div>
              <div className="gate-sub">{t("会话已暂停以节省资源，点击任意位置恢复连接。")}</div>
            </div>
          </div>
        )}
        {status === "error" && (
          <div className="stage-gate">
            <div className="gate-panel">
              <div className="gate-icon warn">
                <GateIcon name="warn" />
              </div>
              <div className="gate-title">{t(errInfo.title)}</div>
              <div className="gate-sub">{t(errInfo.detail)}</div>
              {passwordError && (
                <input
                  className="gate-input"
                  type="password"
                  autoFocus
                  value={pwInput}
                  placeholder={t("输入连接密码")}
                  onChange={(e) => setPwInput(e.target.value)}
                  onKeyDown={(e) => {
                    if (e.key === "Enter") retryPassword();
                  }}
                />
              )}
              <div className="gate-actions">
                <button
                  className="btn primary"
                  onClick={passwordError ? retryPassword : () => connectRef.current()}
                >
                  {t("重新连接")}
                </button>
                <button className="btn" onClick={onClose}>
                  {t("返回")}
                </button>
              </div>
            </div>
          </div>
        )}
        {status === "closed" && (
          <div className="stage-gate">
            <div className="gate-panel">
              <div className={"gate-icon" + (connectedOnceRef.current ? "" : " warn")}>
                <GateIcon name={connectedOnceRef.current ? "power" : "warn"} />
              </div>
              <div className="gate-title">
                {t(connectedOnceRef.current ? "连接已断开" : "无法连接到设备")}
              </div>
              <div className="gate-sub">
                {t(
                  connectedOnceRef.current
                    ? "与设备的连接已中断，可能是网络波动或被控端关闭了会话。"
                    : "请确认设备已开机并运行 X远控，两台设备在同一局域网，被控端端口正确（默认 41050），且防火墙未拦截。"
                )}
              </div>
              <div className="gate-device">{gateDevice}</div>
              <div className="gate-actions">
                <button className="btn primary" onClick={() => connectRef.current()}>
                  {t("重新连接")}
                </button>
                <button className="btn" onClick={onClose}>
                  {t("返回")}
                </button>
              </div>
            </div>
          </div>
        )}

        {pasteProgress && (
          <div className="paste-progress">
            <div className="pp-top">
              <span className="pp-name">
                {t("粘贴中")}
                {pasteProgress.name ? " " + pasteProgress.name : ""}
              </span>
              <span className="pp-pct">{pasteProgress.pct}%</span>
            </div>
            <div className="pp-track">
              <div className="pp-fill" style={{ width: pasteProgress.pct + "%" }} />
            </div>
          </div>
        )}

        {notice && <div className="session-notice">{t(notice)}</div>}

        {codecTry && (
          <div
            className={
              "codec-status " +
              codecTry.phase +
              (codecTry.phase !== "pending" ? " clickable" : "")
            }
            onClick={() => {
              if (codecTry.phase !== "pending") setCodecTry(null);
            }}
          >
            {codecTry.phase === "pending" && <span className="codec-spin" />}
            <span className="codec-status-text">
              {codecTry.phase === "pending" &&
                `${t("正在切换")}：${t(CODEC_LABEL[codecTry.codec] || codecTry.codec)}`}
              {codecTry.phase === "ok" &&
                `${t("已切换")}：${t(CODEC_LABEL[codecTry.codec] || codecTry.codec)}`}
              {codecTry.phase === "fail" && (codecTry.msg ? t(codecTry.msg) : "")}
            </span>
          </div>
        )}

        {rebootAsk && (
          <div className="modal-mask">
            <div className="modal">
              <h3>{t("确认远程重启")}</h3>
              <div className="modal-actions">
                <button className="btn" onClick={() => setRebootAsk(false)}>
                  {t("取消")}
                </button>
                <button className="btn primary" onClick={doReboot}>
                  {t("确认")}
                </button>
              </div>
            </div>
          </div>
        )}

        {isFs && (
          <div className="session-menu-anchor">
            <SessionMenu
              state={{ preset, monitors, selected, isFs, clickOnly, codec, codecs, hud: showHud }}
              onPreset={choosePreset}
              onCodec={chooseCodec}
              onMonitor={chooseMonitor}
              onClickOnly={() => setClickOnly((v) => !v)}
              onHud={() => setShowHud((v) => !v)}
              onOpenChange={setFsMenuOpen}
              onFullscreen={() => {
                void toggleFullscreen();
              }}
              onTerminal={openTermTab}
              onFiles={openFilesTab}
              onReboot={() => setRebootAsk(true)}
              onClose={onClose}
            />
          </div>
        )}
      </div>
    </div>
  );
});

export default Session;
