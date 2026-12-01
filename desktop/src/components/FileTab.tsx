import { useCallback, useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { getCurrentWebview } from "@tauri-apps/api/webview";
import type { Target } from "../lib/types";
import { RemoteClient } from "../lib/ws";
import { useApp } from "../lib/app-context";

interface FsEntry {
  name: string;
  dir: boolean;
  size: number;
  mtime: number;
}

interface FsDrive {
  path: string;
  name: string;
  letter: string;
}

interface FsMsg {
  id: number;
  ok: boolean;
  kind: string;
  path?: string;
  entries?: FsEntry[];
  drives?: FsDrive[];
  message?: string;
}

interface MenuPos {
  x: number;
  y: number;
  entry: FsEntry | null;
}

type DialogState =
  | { kind: "mkdir"; value: string }
  | { kind: "rename"; value: string; entry: FsEntry }
  | { kind: "delete"; entries: FsEntry[] }
  | null;

interface Sink {
  result: (m: FsMsg) => void;
  file: (id: number, rel: string) => void;
  chunk: (id: number, data: string) => void;
  done: (id: number, ok: boolean, message: string, size: number) => void;
  uploadDone: (id: number, ok: boolean, message: string) => void;
}

interface PaneApi {
  refresh: () => void;
  getPath: () => string | null;
  getSelected: () => FsEntry[];
  clearSelection: () => void;
  setStatus: (s: string) => void;
  setError: (s: string) => void;
}

function FolderIcon() {
  return (
    <svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.8" strokeLinejoin="round">
      <path d="M3 7a2 2 0 0 1 2-2h4l2 2h8a2 2 0 0 1 2 2v9a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2z" />
    </svg>
  );
}

function FileIcon() {
  return (
    <svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.8" strokeLinejoin="round">
      <path d="M6 3h8l4 4v14H6z" />
      <path d="M14 3v4h4" />
    </svg>
  );
}

function DriveIcon() {
  return (
    <svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.8" strokeLinejoin="round">
      <rect x="3" y="5" width="18" height="8" rx="2" />
      <rect x="3" y="13" width="18" height="6" rx="2" />
      <circle cx="7" cy="16" r="1" />
    </svg>
  );
}

function ArrowLeft() {
  return (
    <svg width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2" strokeLinecap="round" strokeLinejoin="round">
      <path d="M15 5l-7 7 7 7" />
    </svg>
  );
}

function ArrowUp() {
  return (
    <svg width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2" strokeLinecap="round" strokeLinejoin="round">
      <path d="M6 14l6-6 6 6" />
      <path d="M12 8v11" />
    </svg>
  );
}

function RefreshIcon() {
  return (
    <svg width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.9" strokeLinecap="round" strokeLinejoin="round">
      <path d="M20 12a8 8 0 1 1-2.3-5.6" />
      <path d="M20 4v4h-4" />
    </svg>
  );
}

function NewFolderIcon() {
  return (
    <svg width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.8" strokeLinecap="round" strokeLinejoin="round">
      <path d="M3 7a2 2 0 0 1 2-2h4l2 2h8a2 2 0 0 1 2 2v9a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2z" />
      <path d="M12 11v6M9 14h6" />
    </svg>
  );
}

function UploadIcon() {
  return (
    <svg width="26" height="26" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.8" strokeLinecap="round" strokeLinejoin="round">
      <path d="M12 16V5" />
      <path d="M7 10l5-5 5 5" />
      <path d="M5 19h14" />
    </svg>
  );
}

function SendArrow() {
  return (
    <svg width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2" strokeLinecap="round" strokeLinejoin="round">
      <path d="M5 12h13" />
      <path d="M13 6l6 6-6 6" />
    </svg>
  );
}

function ReceiveArrow() {
  return (
    <svg width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2" strokeLinecap="round" strokeLinejoin="round">
      <path d="M19 12H6" />
      <path d="M11 6l-6 6 6 6" />
    </svg>
  );
}

function formatSize(n: number) {
  if (n >= 1024 ** 3) return `${(n / 1024 ** 3).toFixed(2)} GB`;
  if (n >= 1024 ** 2) return `${(n / 1024 ** 2).toFixed(2)} MB`;
  if (n >= 1024) return `${(n / 1024).toFixed(1)} KB`;
  return `${n} B`;
}

function formatTime(sec: number) {
  if (!sec) return "";
  const d = new Date(sec * 1000);
  const p = (v: number) => String(v).padStart(2, "0");
  return `${d.getFullYear()}-${p(d.getMonth() + 1)}-${p(d.getDate())} ${p(d.getHours())}:${p(d.getMinutes())}`;
}

function joinPath(dir: string, name: string) {
  return dir.endsWith("\\") ? dir + name : dir + "\\" + name;
}

function parentPath(dir: string) {
  const t = dir.replace(/\\+$/, "");
  const i = t.lastIndexOf("\\");
  if (i < 0) return null;
  return t.slice(0, i + 1);
}

const CHUNK = 384 * 1024;
const LOCAL_PANE = 0;
const REMOTE_PANE = 1;

export default function FileTab({
  target,
  active,
  blocked,
}: {
  target: Target;
  active: boolean;
  blocked?: boolean;
}) {
  const { t, settings } = useApp();
  // 单/双栏：双栏时左为本机、右为远程
  const [dual, setDual] = useState(false);
  const [focused, setFocused] = useState(REMOTE_PANE);
  const [needPw, setNeedPw] = useState(!!target.askPassword);
  const [gatePw, setGatePw] = useState("");
  const [closed, setClosed] = useState(false);
  const [connError, setConnError] = useState("");
  const [selCount, setSelCount] = useState({ local: 0, remote: 0 });

  const passwordRef = useRef(target.password);
  const gateDoneRef = useRef(!target.askPassword);
  const clientRef = useRef<RemoteClient | null>(null);
  const idRef = useRef(1);
  const sinksRef = useRef<Map<number, Sink>>(new Map());
  const paneApis = useRef<Record<number, PaneApi>>({});
  const connectRef = useRef<() => void>(() => {});

  const getClient = useCallback(() => clientRef.current, []);
  const nextId = useCallback(() => idRef.current++, []);
  const register = useCallback((id: number, sink: Sink) => {
    sinksRef.current.set(id, sink);
  }, []);
  const focusPane = useCallback((id: number) => setFocused(id), []);
  const toggleDual = useCallback(() => {
    const next = !dual;
    setDual(next);
    setFocused(REMOTE_PANE);
    invoke("set_file_dual", { dual: next }).catch(console.error);
  }, [dual]);

  const onLocalSel = useCallback((n: number) => {
    setSelCount((s) => (s.local === n ? s : { ...s, local: n }));
  }, []);
  const onRemoteSel = useCallback((n: number) => {
    setSelCount((s) => (s.remote === n ? s : { ...s, remote: n }));
  }, []);

  useEffect(() => {
    if (settings) setDual(!!settings.fileDual);
  }, [settings?.fileDual]);

  useEffect(() => {
    passwordRef.current = target.password;
    function connect() {
      clientRef.current?.close();
      sinksRef.current.clear();
      setClosed(false);
      setConnError("");
      const client = new RemoteClient(
        target.url,
        passwordRef.current,
        target.name ?? "",
        {
          onWelcome: (w) => {
            invoke("remember_device", {
              url: target.url,
              name: w.name || target.label,
              password: passwordRef.current,
              platform: w.os,
            }).catch(console.error);
            setClosed(false);
            setConnError("");
            paneApis.current[LOCAL_PANE]?.refresh();
            paneApis.current[REMOTE_PANE]?.refresh();
          },
          onError: (message) => setConnError(message),
          onWaiting: () => {},
          onNeedCode: () => {
            const code = window.prompt(t("输入验证码")) ?? "";
            if (code) client.verify(code.trim());
            else client.close();
          },
          onClose: () => setClosed(true),
          onFrame: () => {},
          onFsResult: (id, msg) => {
            const m = msg as unknown as FsMsg;
            sinksRef.current.get(id)?.result(m);
            // uploadStart 之后还有分片与结束消息，需保留路由
            if (m.kind !== "uploadStart") sinksRef.current.delete(id);
          },
          onFsFile: (id, rel) => sinksRef.current.get(id)?.file(id, rel),
          onFsChunk: (id, data) => sinksRef.current.get(id)?.chunk(id, data),
          onFsDone: (id, ok, message, size) => {
            sinksRef.current.get(id)?.done(id, ok, message, size);
            sinksRef.current.delete(id);
          },
          onFsUploadDone: (id, ok, message) => {
            sinksRef.current.get(id)?.uploadDone(id, ok, message);
            sinksRef.current.delete(id);
          },
        },
        "files"
      );
      clientRef.current = client;
      client.connect();
    }
    connectRef.current = connect;
    if (gateDoneRef.current) connect();
    return () => {
      clientRef.current?.close();
      clientRef.current = null;
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [target.id, target.url, target.password]);

  function submitGate() {
    passwordRef.current = gatePw;
    gateDoneRef.current = true;
    setGatePw("");
    setNeedPw(false);
    setConnError("");
    connectRef.current();
  }

  // 上传单个文件：读本机分片，发送到被控端指定目录
  function uploadOneFile(
    client: RemoteClient,
    localPath: string,
    remoteDest: string,
    size: number,
    label: string,
    onProgress: (label: string, off: number, size: number) => void
  ): Promise<void> {
    return new Promise<void>((resolve, reject) => {
      const id = nextId();
      let settled = false;
      register(id, {
        result: (m) => {
          if (m.kind === "uploadStart" && !m.ok) {
            settled = true;
            reject(new Error(m.message || "上传失败"));
          }
        },
        file: () => {},
        chunk: () => {},
        done: () => {},
        uploadDone: (_id, ok, message) => {
          if (settled) return;
          settled = true;
          if (ok) resolve();
          else reject(new Error(message || "上传失败"));
        },
      });
      client.fsUploadStart(id, remoteDest);
      (async () => {
        try {
          for (let off = 0; off < size; off += CHUNK) {
            if (settled) return;
            const len = Math.min(CHUNK, size - off);
            onProgress(label, off, size);
            const b64 = await invoke<string>("local_read_chunk", { path: localPath, offset: off, len });
            client.fsUploadChunk(id, b64);
          }
          client.fsUploadEnd(id);
        } catch (e) {
          if (!settled) {
            settled = true;
            reject(e);
          }
        }
      })();
    });
  }

  // 上传本机路径（文件或目录）到被控端目录
  async function uploadLocalPath(
    client: RemoteClient,
    localAbs: string,
    remoteDestDir: string,
    onProgress: (label: string, off: number, size: number) => void
  ) {
    const meta = await invoke<{ name: string; size: number; isDir: boolean }>("local_file_meta", {
      path: localAbs,
    });
    if (meta.isDir) {
      const tree = await invoke<{
        dirs: string[];
        files: Array<{ path: string; rel: string; size: number }>;
      }>("local_collect_tree", { path: localAbs });
      const destRoot = joinPath(remoteDestDir, meta.name);
      for (const d of tree.dirs) {
        const id = nextId();
        register(id, {
          result: () => {},
          file: () => {},
          chunk: () => {},
          done: () => {},
          uploadDone: () => {},
        });
        client.fsMkdir(id, d === "." ? destRoot : joinPath(destRoot, d));
      }
      for (const f of tree.files) {
        await uploadOneFile(client, f.path, joinPath(destRoot, f.rel), f.size, f.rel, onProgress);
      }
    } else {
      await uploadOneFile(client, localAbs, joinPath(remoteDestDir, meta.name), meta.size, meta.name, onProgress);
    }
  }

  // 下载被控端一个条目到本机目录
  function downloadOneTo(
    client: RemoteClient,
    remoteSrcDir: string,
    entry: FsEntry,
    destDir: string
  ): Promise<void> {
    return new Promise<void>((resolve, reject) => {
      const id = nextId();
      let dirRoot: string | null = null;
      let fileTarget: string | null = null;
      let filePathPromise: Promise<string> | null = null;
      let writeChain: Promise<unknown> = Promise.resolve();
      let settled = false;
      const fail = (msg: string) => {
        if (settled) return;
        settled = true;
        reject(new Error(msg));
      };
      register(id, {
        result: () => {},
        file: (_rid, rel) => {
          if (!dirRoot) return;
          const save = invoke<string>("fs_download_save", { root: dirRoot, rel }).catch((e) => {
            fail(String(e));
            return "";
          });
          filePathPromise = save;
          writeChain = writeChain.then(() => save);
        },
        chunk: (_rid, data) => {
          if (fileTarget) {
            const target = fileTarget;
            writeChain = writeChain.then(() =>
              invoke("fs_download_chunk", { path: target, data }).catch((e) => fail(String(e)))
            );
            return;
          }
          if (filePathPromise) {
            const fp = filePathPromise;
            writeChain = writeChain.then(async () => {
              const local = await fp;
              if (!local) return;
              await invoke("fs_download_chunk", { path: local, data }).catch((e) => fail(String(e)));
            });
          }
        },
        done: (_rid, ok, message) => {
          if (settled) return;
          if (!ok) {
            fail(message);
            return;
          }
          void writeChain
            .then(() => {
              const target = dirRoot ?? fileTarget;
              if (target) {
                invoke("fs_download_end", { path: target, reveal: false }).catch(console.error);
              }
              settled = true;
              resolve();
            })
            .catch(() => {});
        },
        uploadDone: () => {},
      });
      (async () => {
        try {
          if (entry.dir) {
            dirRoot = await invoke<string>("fs_download_dir_begin", { name: entry.name, dir: destDir });
          } else {
            fileTarget = await invoke<string>("fs_download_begin", { name: entry.name, dir: destDir });
          }
          client.fsDownload(id, joinPath(remoteSrcDir, entry.name));
        } catch (e) {
          fail(String(e));
        }
      })();
    });
  }

  async function doUpload() {
    const client = clientRef.current;
    const localApi = paneApis.current[LOCAL_PANE];
    const remoteApi = paneApis.current[REMOTE_PANE];
    if (!dual || !client || !localApi || !remoteApi) return;
    const dest = remoteApi.getPath();
    const src = localApi.getPath();
    const items = localApi.getSelected();
    if (!dest || !src || items.length === 0) return;
    remoteApi.setError("");
    remoteApi.setStatus(t("发送中"));
    try {
      for (const en of items) {
        await uploadLocalPath(client, joinPath(src, en.name), dest, (label, off, size) => {
          remoteApi.setStatus(`${t("发送")} ${label} ${Math.round((off / Math.max(size, 1)) * 100)}%`);
        });
      }
      remoteApi.setStatus(t("发送完成"));
      localApi.clearSelection();
      remoteApi.refresh();
    } catch (e) {
      remoteApi.setError(String(e instanceof Error ? e.message : e));
      remoteApi.setStatus("");
    }
  }

  async function doDownload() {
    const client = clientRef.current;
    const localApi = paneApis.current[LOCAL_PANE];
    const remoteApi = paneApis.current[REMOTE_PANE];
    if (!dual || !client || !localApi || !remoteApi) return;
    const dest = localApi.getPath();
    const src = remoteApi.getPath();
    const items = remoteApi.getSelected();
    if (!dest || !src || items.length === 0) return;
    localApi.setError("");
    localApi.setStatus(t("接收中"));
    try {
      for (const en of items) {
        localApi.setStatus(`${t("接收")} ${en.name}`);
        await downloadOneTo(client, src, en, dest);
      }
      localApi.setStatus(t("接收完成"));
      remoteApi.clearSelection();
      localApi.refresh();
    } catch (e) {
      localApi.setError(String(e instanceof Error ? e.message : e));
      localApi.setStatus("");
    }
  }

  return (
    <div className="files-tab" style={{ display: active ? undefined : "none" }}>
      {dual && (
        <div className="fm-actions">
          <button
            className="btn primary fm-action-btn"
            onClick={doUpload}
            disabled={selCount.local === 0}
          >
            <SendArrow />
            <span>{t("发送")}</span>
          </button>
          <button
            className="btn fm-action-btn"
            onClick={doDownload}
            disabled={selCount.remote === 0}
          >
            <ReceiveArrow />
            <span>{t("接收")}</span>
          </button>
        </div>
      )}

      <div className={"fm-panes" + (dual ? " dual" : "")}>
        {dual && (
          <LocalPane
            key="local"
            paneId={LOCAL_PANE}
            title={t("我的电脑文件")}
            active={active}
            focused={focused === LOCAL_PANE}
            t={t}
            paneApis={paneApis}
            onFocus={focusPane}
            onToggleDual={toggleDual}
            onSend={() => void doUpload()}
            onSelectionChange={onLocalSel}
          />
        )}
        <FilePane
          key="remote"
          paneId={REMOTE_PANE}
          dual={dual}
          title={dual ? t("远程电脑的文件") : undefined}
          focused={dual ? focused === REMOTE_PANE : true}
          active={active}
          blocked={!!blocked}
          t={t}
          getClient={getClient}
          nextId={nextId}
          register={register}
          paneApis={paneApis}
          onFocus={focusPane}
          onToggleDual={toggleDual}
          onReceive={() => void doDownload()}
          onSelectionChange={onRemoteSel}
        />
      </div>

      {needPw && (
        <div className="overlay" style={{ background: "rgba(0,0,0,0.55)" }}>
          <div className="overlay-msg">{t("请输入被控端密码")}</div>
          <div className="code-row">
            <input
              className="pw-input"
              type="password"
              autoFocus
              value={gatePw}
              placeholder={t("被控端密码，无密码可留空")}
              onChange={(e) => setGatePw(e.target.value)}
              onKeyDown={(e) => {
                if (e.key === "Enter") submitGate();
              }}
            />
            <button className="btn primary" onClick={submitGate}>
              {t("连接")}
            </button>
          </div>
        </div>
      )}

      {closed && (
        <div className="overlay" style={{ background: "rgba(0,0,0,0.55)" }}>
          <div className="overlay-msg">{t("连接已断开")}</div>
          <button className="btn" onClick={() => connectRef.current()}>
            {t("重新连接")}
          </button>
        </div>
      )}

      {connError && !closed && (
        <div className="overlay" style={{ background: "rgba(0,0,0,0.55)" }}>
          <div className="overlay-msg">{connError}</div>
          <button className="btn" onClick={() => connectRef.current()}>
            {t("重新连接")}
          </button>
        </div>
      )}
    </div>
  );
}

// ---------------- 远程栏 ----------------

function FilePane({
  paneId,
  dual,
  title,
  focused,
  active,
  blocked,
  t,
  getClient,
  nextId,
  register,
  paneApis,
  onFocus,
  onToggleDual,
  onReceive,
  onSelectionChange,
}: {
  paneId: number;
  dual: boolean;
  title?: string;
  focused: boolean;
  active: boolean;
  blocked: boolean;
  t: (s: string) => string;
  getClient: () => RemoteClient | null;
  nextId: () => number;
  register: (id: number, sink: Sink) => void;
  paneApis: React.MutableRefObject<Record<number, PaneApi>>;
  onFocus: (id: number) => void;
  onToggleDual: () => void;
  onReceive: () => void;
  onSelectionChange?: (count: number) => void;
}) {
  const [drives, setDrives] = useState<FsDrive[]>([]);
  const [quick, setQuick] = useState<FsDrive[]>([]);
  const [path, setPath] = useState<string | null>(null);
  const [entries, setEntries] = useState<FsEntry[]>([]);
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState("");
  const [status, setStatus] = useState("");
  const [selected, setSelected] = useState<string[]>([]);
  const [menu, setMenu] = useState<MenuPos | null>(null);
  const [dialog, setDialog] = useState<DialogState>(null);
  const [dragOver, setDragOver] = useState(false);

  const pathRef = useRef<string | null>(null);
  const entriesRef = useRef<FsEntry[]>([]);
  const selectedRef = useRef<string[]>([]);
  const anchorRef = useRef<string | null>(null);
  const historyRef = useRef<string[]>([]);
  const downloadsRef = useRef<Record<number, string>>({});
  const dirRootsRef = useRef<Record<number, string>>({});
  const filePathRef = useRef<Record<number, Promise<string>>>({});
  const writesRef = useRef<Promise<unknown>>(Promise.resolve());
  const activeRef = useRef(false);
  const blockedRef = useRef(false);
  const focusedRef = useRef(false);
  const initedRef = useRef(false);
  const sinkRef = useRef<Sink | null>(null);

  pathRef.current = path;
  entriesRef.current = entries;
  selectedRef.current = selected;
  activeRef.current = active;
  blockedRef.current = blocked;
  focusedRef.current = focused;

  function refresh() {
    const client = getClient();
    if (!client) return;
    setLoading(true);
    setError("");
    const id = nextId();
    register(id, sinkRef.current!);
    if (pathRef.current === null) client.fsDrives(id);
    else client.fsList(id, pathRef.current);
    const qid = nextId();
    register(qid, sinkRef.current!);
    client.fsQuick(qid);
  }

  sinkRef.current = {
    result: (m) => {
      if (m.kind === "quick") {
        setQuick(m.ok ? m.drives ?? [] : []);
      } else if (m.kind === "drives") {
        setLoading(false);
        if (!m.ok) {
          setDrives([]);
          setEntries([]);
          setError(m.message ?? "");
          return;
        }
        setPath(null);
        pathRef.current = null;
        setEntries([]);
        setDrives(m.drives ?? []);
      } else if (m.kind === "list") {
        setLoading(false);
        if (m.ok) {
          setEntries(m.entries ?? []);
          setPath(m.path ?? null);
        } else {
          setError(m.message ?? "");
        }
      } else if (m.kind === "uploadStart") {
        if (!m.ok) {
          setError(m.message ?? "");
          setStatus("");
        }
      } else if (m.kind === "op") {
        if (m.ok) {
          setStatus(t("完成"));
          refresh();
        } else {
          setError(m.message ?? "");
          setStatus("");
        }
      }
    },
    file: (id, rel) => {
      const root = dirRootsRef.current[id];
      if (!root) return;
      const save = invoke<string>("fs_download_save", { root, rel }).catch((e) => {
        setError(String(e));
        return "";
      });
      filePathRef.current[id] = save;
      writesRef.current = writesRef.current.then(() => save);
    },
    chunk: (id, data) => {
      const file = downloadsRef.current[id];
      if (file) {
        writesRef.current = writesRef.current.then(() =>
          invoke("fs_download_chunk", { path: file, data }).catch((e) => {
            setError(String(e));
          })
        );
        return;
      }
      const save = filePathRef.current[id];
      if (!save) return;
      writesRef.current = writesRef.current.then(async () => {
        const local = await save;
        if (!local) return;
        await invoke("fs_download_chunk", { path: local, data }).catch((e) => {
          setError(String(e));
        });
      });
    },
    done: (id, ok, message, size) => {
      const dirRoot = dirRootsRef.current[id];
      if (dirRoot) {
        delete dirRootsRef.current[id];
        delete filePathRef.current[id];
        if (!ok) {
          setError(message);
          setStatus("");
          return;
        }
        writesRef.current = writesRef.current.then(() => {
          invoke("fs_download_end", { path: dirRoot }).catch(console.error);
        });
        setStatus(`${t("下载完成")} ${formatSize(size)}`);
        return;
      }
      const file = downloadsRef.current[id];
      if (!file) {
        if (!ok) setError(message);
        return;
      }
      delete downloadsRef.current[id];
      if (!ok) {
        setError(message);
        setStatus("");
        return;
      }
      writesRef.current = writesRef.current.then(() => {
        invoke("fs_download_end", { path: file }).catch(console.error);
      });
      setStatus(`${t("下载完成")} ${formatSize(size)}`);
    },
    uploadDone: (_id, ok, message) => {
      if (!ok) {
        setError(message);
        setStatus("");
        return;
      }
      setStatus(t("上传完成"));
      refresh();
    },
  };

  useEffect(() => {
    if (initedRef.current) return;
    initedRef.current = true;
    if (getClient()) refresh();
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  useEffect(() => {
    paneApis.current[paneId] = {
      refresh: () => refresh(),
      getPath: () => pathRef.current,
      getSelected: () => entriesRef.current.filter((e) => selectedRef.current.includes(e.name)),
      clearSelection: () => setSelected([]),
      setStatus: (s) => setStatus(s),
      setError: (s) => setError(s),
    };
    return () => {
      delete paneApis.current[paneId];
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  });

  useEffect(() => {
    onSelectionChange?.(selected.length);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [selected.length]);

  // Delete / F2 / Enter 快捷键（仅当前聚焦栏，且不在输入框或弹窗中）
  useEffect(() => {
    if (!active) return;
    function onKey(e: KeyboardEvent) {
      if (!focusedRef.current) return;
      const el = document.activeElement as HTMLElement | null;
      if (el && /^(INPUT|SELECT|TEXTAREA)$/.test(el.tagName)) return;
      if (!activeRef.current || blockedRef.current || dialog) return;
      if (e.key === "Delete") {
        if (selectedRef.current.length === 0) return;
        e.preventDefault();
        const targets = entriesRef.current.filter((x) => selectedRef.current.includes(x.name));
        if (targets.length) setDialog({ kind: "delete", entries: targets });
      } else if (e.key === "F2") {
        if (selectedRef.current.length !== 1) return;
        const en = entriesRef.current.find((x) => x.name === selectedRef.current[0]);
        if (!en) return;
        e.preventDefault();
        setDialog({ kind: "rename", value: en.name, entry: en });
      } else if (e.key === "Enter") {
        const sel = entriesRef.current.filter((x) => selectedRef.current.includes(x.name));
        if (sel.length !== 1) return;
        e.preventDefault();
        openEntry(sel[0]);
      }
    }
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [active, focused, dialog]);

  useEffect(() => {
    if (!menu) return;
    function onDown(e: MouseEvent) {
      const el = document.querySelector(".context-menu");
      if (el && el.contains(e.target as Node)) return;
      setMenu(null);
    }
    window.addEventListener("mousedown", onDown);
    return () => window.removeEventListener("mousedown", onDown);
  }, [menu]);

  useEffect(() => {
    if (!dragOver) return;
    const timer = window.setTimeout(() => setDragOver(false), 1600);
    return () => window.clearTimeout(timer);
  }, [dragOver]);

  // 鼠标侧键（后退键 = button 3）返回上一级（仅当前聚焦栏）
  useEffect(() => {
    if (!active) return;
    function onMouseDown(e: MouseEvent) {
      if (e.button !== 3) return;
      if (!focusedRef.current) return;
      e.preventDefault();
      if (!activeRef.current || blockedRef.current) return;
      if (dialog) return;
      goBack();
    }
    function onAuxClick(e: MouseEvent) {
      if (e.button === 3 && focusedRef.current) e.preventDefault();
    }
    window.addEventListener("mousedown", onMouseDown);
    window.addEventListener("auxclick", onAuxClick);
    return () => {
      window.removeEventListener("mousedown", onMouseDown);
      window.removeEventListener("auxclick", onAuxClick);
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [active, focused, dialog]);

  // Ctrl+V 把本机剪贴板里的文件上传到当前聚焦栏目录
  useEffect(() => {
    if (!active) return;
    function onKey(e: KeyboardEvent) {
      if (e.code !== "KeyV" || e.shiftKey || e.altKey) return;
      if (!(e.ctrlKey || e.metaKey)) return;
      if (!focusedRef.current) return;
      const el = document.activeElement as HTMLElement | null;
      if (el && /^(INPUT|SELECT|TEXTAREA)$/.test(el.tagName)) return;
      if (!activeRef.current || blockedRef.current || dialog) return;
      if (pathRef.current === null) return;
      e.preventDefault();
      if (e.repeat) return;
      void pasteUpload();
    }
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [active, focused, dialog]);

  // 拖入上传（只处理当前激活且聚焦的栏）
  useEffect(() => {
    if (!active) return;
    const un = getCurrentWebview().onDragDropEvent((e) => {
      if (!activeRef.current || blockedRef.current || !focusedRef.current) return;
      if (pathRef.current === null) return;
      if (e.payload.type === "enter" || e.payload.type === "over") {
        setDragOver(true);
      } else if (e.payload.type === "leave") {
        setDragOver(false);
      } else if (e.payload.type === "drop") {
        setDragOver(false);
        const paths = e.payload.paths ?? [];
        if (paths.length) void uploadAll(paths);
      }
    });
    return () => {
      un.then((f) => f()).catch(() => {});
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [active]);

  async function pasteUpload() {
    let files: string[] = [];
    try {
      files = await invoke<string[]>("clipboard_files");
    } catch {
      files = [];
    }
    if (files.length) await uploadAll(files);
  }

  async function uploadAll(localPaths: string[]) {
    const dir = pathRef.current;
    if (!dir) return;
    let done = 0;
    for (const local of localPaths) {
      try {
        await uploadOne(local, dir, () => {
          done += 1;
          setStatus(`${t("上传")} ${done}/${localPaths.length}`);
        });
      } catch (e) {
        setError(String(e));
        setStatus("");
        return;
      }
    }
    done = 0;
  }

  async function uploadFile(
    client: RemoteClient,
    local: string,
    dest: string,
    size: number,
    label: string
  ) {
    const id = nextId();
    register(id, sinkRef.current!);
    client.fsUploadStart(id, dest);
    for (let off = 0; off < size; off += CHUNK) {
      const len = Math.min(CHUNK, size - off);
      setStatus(`${t("上传")} ${label} ${Math.round((off / Math.max(size, 1)) * 100)}%`);
      const b64 = await invoke<string>("local_read_chunk", { path: local, offset: off, len });
      client.fsUploadChunk(id, b64);
    }
    client.fsUploadEnd(id);
  }

  async function uploadOne(local: string, dir: string, onEach: () => void) {
    const meta = await invoke<{ name: string; size: number; isDir: boolean }>("local_file_meta", {
      path: local,
    });
    const client = getClient();
    if (!client) throw new Error(t("连接已断开"));
    if (meta.isDir) {
      const tree = await invoke<{
        dirs: string[];
        files: Array<{ path: string; rel: string; size: number }>;
      }>("local_collect_tree", { path: local });
      const destRoot = joinPath(dir, meta.name);
      for (const d of tree.dirs) {
        const id = nextId();
        register(id, {
          result: () => {},
          file: () => {},
          chunk: () => {},
          done: () => {},
          uploadDone: () => {},
        });
        client.fsMkdir(id, d === "." ? destRoot : joinPath(destRoot, d));
      }
      for (const f of tree.files) {
        await uploadFile(client, f.path, joinPath(destRoot, f.rel), f.size, f.rel);
      }
    } else {
      await uploadFile(client, local, joinPath(dir, meta.name), meta.size, meta.name);
    }
    onEach();
  }

  async function downloadMany(list: FsEntry[]) {
    const dest = await invoke<string | null>("pick_folder", { title: t("选择下载目录") });
    if (!dest) return;
    for (const en of list) await download(en, dest);
  }

  async function download(entry: FsEntry, destDir?: string) {
    const dir = pathRef.current;
    const client = getClient();
    if (!dir || !client) return;
    const id = nextId();
    try {
      if (entry.dir) {
        const root = await invoke<string>("fs_download_dir_begin", { name: entry.name, dir: destDir });
        dirRootsRef.current[id] = root;
        setStatus(`${t("下载")} ${entry.name}`);
        register(id, sinkRef.current!);
        client.fsDownload(id, joinPath(dir, entry.name));
        return;
      }
      const file = await invoke<string>("fs_download_begin", { name: entry.name, dir: destDir });
      downloadsRef.current[id] = file;
      setStatus(`${t("下载")} ${entry.name}`);
      register(id, sinkRef.current!);
      client.fsDownload(id, joinPath(dir, entry.name));
    } catch (e) {
      setError(String(e));
    }
  }

  function navigate(next: string | null, push = true) {
    setMenu(null);
    setSelected([]);
    setError("");
    const client = getClient();
    if (!client) return;
    if (push) {
      if (pathRef.current !== null) historyRef.current.push(pathRef.current);
      else historyRef.current.push("");
    }
    setLoading(true);
    const id = nextId();
    register(id, sinkRef.current!);
    if (next === null) client.fsDrives(id);
    else client.fsList(id, next);
  }

  function goBack() {
    const h = historyRef.current;
    if (!h.length) return;
    const prev = h.pop() ?? "";
    setMenu(null);
    setSelected([]);
    const client = getClient();
    if (!client) return;
    setLoading(true);
    const id = nextId();
    register(id, sinkRef.current!);
    if (!prev) client.fsDrives(id);
    else client.fsList(id, prev);
  }

  function goUp() {
    if (pathRef.current === null) return;
    const parent = parentPath(pathRef.current);
    setMenu(null);
    setSelected([]);
    setLoading(true);
    setError("");
    const client = getClient();
    if (!client) return;
    const id = nextId();
    register(id, sinkRef.current!);
    if (parent === null) client.fsDrives(id);
    else client.fsList(id, parent);
  }

  function openEntry(entry: FsEntry) {
    const dir = pathRef.current;
    if (!dir) return;
    if (entry.dir) navigate(joinPath(dir, entry.name));
    else if (!dual) void download(entry);
  }

  function entryMenu(e: React.MouseEvent, entry: FsEntry) {
    e.preventDefault();
    e.stopPropagation();
    setSelected((prev) => (prev.includes(entry.name) ? prev : [entry.name]));
    anchorRef.current = entry.name;
    setMenu({ x: e.clientX, y: e.clientY, entry });
  }

  function blankMenu(e: React.MouseEvent) {
    e.preventDefault();
    setSelected([]);
    setMenu({ x: e.clientX, y: e.clientY, entry: null });
  }

  function doMkdir(value: string) {
    const dir = pathRef.current;
    const client = getClient();
    if (!dir || !client) return;
    const id = nextId();
    register(id, sinkRef.current!);
    client.fsMkdir(id, joinPath(dir, value));
    setDialog(null);
  }

  function doRename(value: string, entry: FsEntry) {
    const dir = pathRef.current;
    const client = getClient();
    if (!dir || !client) return;
    const id = nextId();
    register(id, sinkRef.current!);
    client.fsRename(id, joinPath(dir, entry.name), value);
    setDialog(null);
  }

  function doDelete(targets: FsEntry[]) {
    const dir = pathRef.current;
    const client = getClient();
    if (!dir || !client) return;
    const id = nextId();
    register(id, sinkRef.current!);
    client.fsDelete(id, targets.map((e) => joinPath(dir, e.name)));
    setDialog(null);
    setSelected([]);
  }

  const selectedEntries = entries.filter((e) => selected.includes(e.name));
  const singleSel = selectedEntries.length === 1 ? selectedEntries[0] : null;

  const list: Array<{ entry: FsEntry | null; drive?: FsDrive }> =
    path === null ? drives.map((d) => ({ entry: null, drive: d })) : entries.map((e) => ({ entry: e }));

  return (
    <div className="fm-pane" onMouseDown={() => !focused && onFocus(paneId)}>
      <div className="fm-bar">
        {title && <span className="fm-title">{title}</span>}
        <button className="fm-nav" onClick={goBack} disabled={!historyRef.current.length}>
          <ArrowLeft />
        </button>
        <button className="fm-nav" onClick={goUp} disabled={path === null}>
          <ArrowUp />
        </button>
        <button className="fm-nav" onClick={refresh}>
          <RefreshIcon />
        </button>
        <div className="fm-path">{path ?? ""}</div>
        <button
          className="fm-nav"
          disabled={path === null}
          onClick={() => setDialog({ kind: "mkdir", value: "" })}
          title={t("新建文件夹")}
        >
          <NewFolderIcon />
        </button>
      </div>

      {quick.length > 0 && (
        <div className="fm-quick">
          {quick.map((d) => (
            <button key={d.path} className="fm-chip" onClick={() => navigate(d.path)}>
              {t(d.name)}
            </button>
          ))}
        </div>
      )}

      <div
        className="fm-body"
        onContextMenu={blankMenu}
        onClick={() => {
          setSelected([]);
          setMenu(null);
        }}
      >
        {loading && <div className="fm-empty">{t("加载中")}</div>}
        {!loading && list.length === 0 && <div className="fm-empty">—</div>}
        {!loading &&
          list.map((item) => {
            const key = item.entry ? item.entry.name : item.drive!.path;
            const isSel = item.entry ? selected.includes(item.entry.name) : false;
            return (
              <div
                key={key}
                className={"fm-row" + (isSel ? " sel" : "")}
                onClick={(e) => {
                  e.stopPropagation();
                  setMenu(null);
                  if (!item.entry) return;
                  const name = item.entry.name;
                  if (e.shiftKey && anchorRef.current) {
                    const names = entries.map((x) => x.name);
                    const a = names.indexOf(anchorRef.current);
                    const b = names.indexOf(name);
                    if (a >= 0 && b >= 0) {
                      const [lo, hi] = a < b ? [a, b] : [b, a];
                      setSelected(names.slice(lo, hi + 1));
                      return;
                    }
                  }
                  anchorRef.current = name;
                  if (e.ctrlKey || e.metaKey) {
                    setSelected((prev) =>
                      prev.includes(name) ? prev.filter((n) => n !== name) : [...prev, name]
                    );
                  } else {
                    setSelected([name]);
                  }
                }}
                onDoubleClick={() => {
                  if (item.drive) navigate(item.drive.path);
                  else if (item.entry) openEntry(item.entry);
                }}
                onContextMenu={(e) => {
                  if (item.entry) entryMenu(e, item.entry);
                  else blankMenu(e);
                }}
              >
                <span className="fm-icon dir">
                  {item.drive ? <DriveIcon /> : item.entry!.dir ? <FolderIcon /> : <FileIcon />}
                </span>
                <span className="fm-name">{item.drive ? item.drive.name : item.entry!.name}</span>
                <span className="fm-time">
                  {item.entry ? formatTime(item.entry.mtime) : ""}
                </span>
                <span className="fm-size">
                  {item.entry && !item.entry.dir ? formatSize(item.entry.size) : ""}
                </span>
              </div>
            );
          })}
      </div>

      <div className="fm-status">{error || status}</div>

      {dragOver && (
        <div className="fm-drop">
          <UploadIcon />
          <span>{t("上传")}</span>
        </div>
      )}

      {menu && (
        <div
          className="context-menu"
          style={{
            left: Math.min(menu.x, window.innerWidth - 160),
            top: Math.min(menu.y, window.innerHeight - 280),
          }}
        >
          {menu.entry && dual && (
            <button className="menu-item" onClick={() => { setMenu(null); onReceive(); }}>
              {t("接收")}
            </button>
          )}
          {menu.entry && singleSel?.dir && (
            <button className="menu-item" onClick={() => { setMenu(null); openEntry(singleSel); }}>
              {t("打开")}
            </button>
          )}
          {menu.entry && !dual && (
            <button className="menu-item" onClick={() => { const list = selectedEntries; setMenu(null); void downloadMany(list); }}>
              {t("下载")}
            </button>
          )}
          {!menu.entry && (
            <button
              className="menu-item"
              onClick={() => {
                setMenu(null);
                setDialog({ kind: "mkdir", value: "" });
              }}
            >
              {t("新建文件夹")}
            </button>
          )}
          {menu.entry && singleSel && (
            <button
              className="menu-item"
              onClick={() => {
                setDialog({ kind: "rename", value: singleSel.name, entry: singleSel });
                setMenu(null);
              }}
            >
              {t("重命名")}
            </button>
          )}
          {menu.entry && (
            <button
              className="menu-item"
              onClick={() => {
                setDialog({ kind: "delete", entries: selectedEntries });
                setMenu(null);
              }}
            >
              {t("删除")}
            </button>
          )}
          <button className="menu-item" onClick={() => { setMenu(null); refresh(); }}>
            {t("刷新")}
          </button>
          {!menu.entry && (
            <button className="menu-item" onClick={() => { setMenu(null); onToggleDual(); }}>
              {dual ? t("单栏管理") : t("双栏管理")}
            </button>
          )}
        </div>
      )}

      {(dialog?.kind === "mkdir" || dialog?.kind === "rename") && (
        <div className="modal-mask">
          <div className="modal">
            <h3>{dialog.kind === "mkdir" ? t("新建文件夹") : t("重命名")}</h3>
            <input
              className="fm-dialog-input"
              autoFocus
              value={dialog.value}
              onChange={(e) => setDialog({ ...dialog, value: e.target.value })}
              onKeyDown={(e) => {
                if (e.key === "Enter") {
                  const v = dialog.value.trim();
                  if (!v) return;
                  if (dialog.kind === "mkdir") doMkdir(v);
                  else doRename(v, dialog.entry);
                } else if (e.key === "Escape") setDialog(null);
              }}
            />
            <div className="modal-actions">
              <button className="btn" onClick={() => setDialog(null)}>
                {t("取消")}
              </button>
              <button
                className="btn primary"
                onClick={() => {
                  const v = dialog.value.trim();
                  if (!v) return;
                  if (dialog.kind === "mkdir") doMkdir(v);
                  else doRename(v, dialog.entry);
                }}
              >
                {t("确认")}
              </button>
            </div>
          </div>
        </div>
      )}

      {dialog?.kind === "delete" && (
        <div className="modal-mask">
          <div className="modal">
            <h3>{t("删除")}</h3>
            <div className="hint">
              {dialog.entries.length === 1
                ? dialog.entries[0].name
                : `${dialog.entries.length} ${t("项")}`}
            </div>
            <div className="modal-actions">
              <button className="btn" onClick={() => setDialog(null)}>
                {t("取消")}
              </button>
              <button className="btn primary" onClick={() => doDelete(dialog.entries)}>
                {t("确认")}
              </button>
            </div>
          </div>
        </div>
      )}
    </div>
  );
}

// ---------------- 本机栏 ----------------

function LocalPane({
  paneId,
  title,
  active,
  focused,
  t,
  paneApis,
  onFocus,
  onToggleDual,
  onSend,
  onSelectionChange,
}: {
  paneId: number;
  title: string;
  active: boolean;
  focused: boolean;
  t: (s: string) => string;
  paneApis: React.MutableRefObject<Record<number, PaneApi>>;
  onFocus: (id: number) => void;
  onToggleDual: () => void;
  onSend: () => void;
  onSelectionChange?: (count: number) => void;
}) {
  const [drives, setDrives] = useState<FsDrive[]>([]);
  const [quick, setQuick] = useState<FsDrive[]>([]);
  const [path, setPath] = useState<string | null>(null);
  const [entries, setEntries] = useState<FsEntry[]>([]);
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState("");
  const [status, setStatus] = useState("");
  const [selected, setSelected] = useState<string[]>([]);
  const [menu, setMenu] = useState<MenuPos | null>(null);
  const [dialog, setDialog] = useState<DialogState>(null);

  const pathRef = useRef<string | null>(null);
  const entriesRef = useRef<FsEntry[]>([]);
  const selectedRef = useRef<string[]>([]);
  const anchorRef = useRef<string | null>(null);
  const historyRef = useRef<string[]>([]);
  const initedRef = useRef(false);
  const activeRef = useRef(false);
  const focusedRef = useRef(false);

  pathRef.current = path;
  entriesRef.current = entries;
  selectedRef.current = selected;
  activeRef.current = active;
  focusedRef.current = focused;

  async function load(next: string | null) {
    setLoading(true);
    setError("");
    try {
      if (next === null) {
        const ds = await invoke<FsDrive[]>("local_drives");
        setDrives(ds);
        setEntries([]);
        setPath(null);
        pathRef.current = null;
      } else {
        const es = await invoke<FsEntry[]>("local_list", { path: next });
        setEntries(es);
        setPath(next);
        pathRef.current = next;
      }
    } catch (e) {
      setError(String(e));
    } finally {
      setLoading(false);
    }
  }

  function refresh() {
    void load(pathRef.current);
  }

  useEffect(() => {
    if (initedRef.current) return;
    initedRef.current = true;
    void load(null);
    invoke<FsDrive[]>("local_quick_dirs")
      .then((ds) => setQuick(ds))
      .catch(() => setQuick([]));
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  useEffect(() => {
    paneApis.current[paneId] = {
      refresh: () => refresh(),
      getPath: () => pathRef.current,
      getSelected: () => entriesRef.current.filter((e) => selectedRef.current.includes(e.name)),
      clearSelection: () => setSelected([]),
      setStatus: (s) => setStatus(s),
      setError: (s) => setError(s),
    };
    return () => {
      delete paneApis.current[paneId];
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  });

  useEffect(() => {
    onSelectionChange?.(selected.length);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [selected.length]);

  // Delete / F2 / Enter 快捷键（仅当前聚焦栏，且不在输入框或弹窗中）
  useEffect(() => {
    if (!active) return;
    function onKey(e: KeyboardEvent) {
      if (!focusedRef.current) return;
      const el = document.activeElement as HTMLElement | null;
      if (el && /^(INPUT|SELECT|TEXTAREA)$/.test(el.tagName)) return;
      if (!activeRef.current || dialog) return;
      if (e.key === "Delete") {
        if (selectedRef.current.length === 0) return;
        e.preventDefault();
        const targets = entriesRef.current.filter((x) => selectedRef.current.includes(x.name));
        if (targets.length) setDialog({ kind: "delete", entries: targets });
      } else if (e.key === "F2") {
        if (selectedRef.current.length !== 1) return;
        const en = entriesRef.current.find((x) => x.name === selectedRef.current[0]);
        if (!en) return;
        e.preventDefault();
        setDialog({ kind: "rename", value: en.name, entry: en });
      } else if (e.key === "Enter") {
        const sel = entriesRef.current.filter((x) => selectedRef.current.includes(x.name));
        if (sel.length !== 1) return;
        e.preventDefault();
        openEntry(sel[0]);
      }
    }
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [active, focused, dialog]);

  useEffect(() => {
    if (!menu) return;
    function onDown(e: MouseEvent) {
      const el = document.querySelector(".context-menu");
      if (el && el.contains(e.target as Node)) return;
      setMenu(null);
    }
    window.addEventListener("mousedown", onDown);
    return () => window.removeEventListener("mousedown", onDown);
  }, [menu]);

  // 鼠标侧键（后退键 = button 3）返回上一级（仅当前聚焦栏）
  useEffect(() => {
    if (!active) return;
    function onMouseDown(e: MouseEvent) {
      if (e.button !== 3) return;
      if (!focusedRef.current) return;
      e.preventDefault();
      if (!activeRef.current || dialog) return;
      goBack();
    }
    function onAuxClick(e: MouseEvent) {
      if (e.button === 3 && focusedRef.current) e.preventDefault();
    }
    window.addEventListener("mousedown", onMouseDown);
    window.addEventListener("auxclick", onAuxClick);
    return () => {
      window.removeEventListener("mousedown", onMouseDown);
      window.removeEventListener("auxclick", onAuxClick);
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [active, focused, dialog]);

  function navigate(next: string | null, push = true) {
    setMenu(null);
    setSelected([]);
    if (push) historyRef.current.push(pathRef.current ?? "");
    void load(next);
  }

  function goBack() {
    const h = historyRef.current;
    if (!h.length) return;
    const prev = h.pop() ?? "";
    setMenu(null);
    setSelected([]);
    void load(prev || null);
  }

  function goUp() {
    if (pathRef.current === null) return;
    const parent = parentPath(pathRef.current);
    setMenu(null);
    setSelected([]);
    void load(parent);
  }

  function openEntry(entry: FsEntry) {
    const dir = pathRef.current;
    if (!dir) return;
    if (entry.dir) navigate(joinPath(dir, entry.name));
  }

  function entryMenu(e: React.MouseEvent, entry: FsEntry) {
    e.preventDefault();
    e.stopPropagation();
    setSelected((prev) => (prev.includes(entry.name) ? prev : [entry.name]));
    anchorRef.current = entry.name;
    setMenu({ x: e.clientX, y: e.clientY, entry });
  }

  function blankMenu(e: React.MouseEvent) {
    e.preventDefault();
    setSelected([]);
    setMenu({ x: e.clientX, y: e.clientY, entry: null });
  }

  async function doMkdir(value: string) {
    const dir = pathRef.current;
    if (!dir) return;
    setDialog(null);
    try {
      await invoke("local_mkdir", { path: joinPath(dir, value) });
      refresh();
    } catch (e) {
      setError(String(e));
    }
  }

  async function doRename(value: string, entry: FsEntry) {
    const dir = pathRef.current;
    if (!dir) return;
    setDialog(null);
    try {
      await invoke("local_rename", { path: joinPath(dir, entry.name), name: value });
      refresh();
    } catch (e) {
      setError(String(e));
    }
  }

  async function doDelete(targets: FsEntry[]) {
    const dir = pathRef.current;
    if (!dir) return;
    setDialog(null);
    setSelected([]);
    try {
      await invoke("local_delete", { paths: targets.map((e) => joinPath(dir, e.name)) });
      refresh();
    } catch (e) {
      setError(String(e));
    }
  }

  const selectedEntries = entries.filter((e) => selected.includes(e.name));
  const singleSel = selectedEntries.length === 1 ? selectedEntries[0] : null;

  const list: Array<{ entry: FsEntry | null; drive?: FsDrive }> =
    path === null ? drives.map((d) => ({ entry: null, drive: d })) : entries.map((e) => ({ entry: e }));

  return (
    <div className="fm-pane" onMouseDown={() => !focused && onFocus(paneId)}>
      <div className="fm-bar">
        <span className="fm-title">{title}</span>
        <button className="fm-nav" onClick={goBack} disabled={!historyRef.current.length}>
          <ArrowLeft />
        </button>
        <button className="fm-nav" onClick={goUp} disabled={path === null}>
          <ArrowUp />
        </button>
        <button className="fm-nav" onClick={refresh}>
          <RefreshIcon />
        </button>
        <div className="fm-path">{path ?? ""}</div>
        <button
          className="fm-nav"
          disabled={path === null}
          onClick={() => setDialog({ kind: "mkdir", value: "" })}
          title={t("新建文件夹")}
        >
          <NewFolderIcon />
        </button>
      </div>

      {quick.length > 0 && (
        <div className="fm-quick">
          {quick.map((d) => (
            <button key={d.path} className="fm-chip" onClick={() => navigate(d.path)}>
              {t(d.name)}
            </button>
          ))}
        </div>
      )}

      <div
        className="fm-body"
        onContextMenu={blankMenu}
        onClick={() => {
          setSelected([]);
          setMenu(null);
        }}
      >
        {loading && <div className="fm-empty">{t("加载中")}</div>}
        {!loading && list.length === 0 && <div className="fm-empty">—</div>}
        {!loading &&
          list.map((item) => {
            const key = item.entry ? item.entry.name : item.drive!.path;
            const isSel = item.entry ? selected.includes(item.entry.name) : false;
            return (
              <div
                key={key}
                className={"fm-row" + (isSel ? " sel" : "")}
                onClick={(e) => {
                  e.stopPropagation();
                  setMenu(null);
                  if (!item.entry) return;
                  const name = item.entry.name;
                  if (e.shiftKey && anchorRef.current) {
                    const names = entries.map((x) => x.name);
                    const a = names.indexOf(anchorRef.current);
                    const b = names.indexOf(name);
                    if (a >= 0 && b >= 0) {
                      const [lo, hi] = a < b ? [a, b] : [b, a];
                      setSelected(names.slice(lo, hi + 1));
                      return;
                    }
                  }
                  anchorRef.current = name;
                  if (e.ctrlKey || e.metaKey) {
                    setSelected((prev) =>
                      prev.includes(name) ? prev.filter((n) => n !== name) : [...prev, name]
                    );
                  } else {
                    setSelected([name]);
                  }
                }}
                onDoubleClick={() => {
                  if (item.drive) navigate(item.drive.path);
                  else if (item.entry) openEntry(item.entry);
                }}
                onContextMenu={(e) => {
                  if (item.entry) entryMenu(e, item.entry);
                  else blankMenu(e);
                }}
              >
                <span className="fm-icon dir">
                  {item.drive ? <DriveIcon /> : item.entry!.dir ? <FolderIcon /> : <FileIcon />}
                </span>
                <span className="fm-name">{item.drive ? item.drive.name : item.entry!.name}</span>
                <span className="fm-time">
                  {item.entry ? formatTime(item.entry.mtime) : ""}
                </span>
                <span className="fm-size">
                  {item.entry && !item.entry.dir ? formatSize(item.entry.size) : ""}
                </span>
              </div>
            );
          })}
      </div>

      <div className="fm-status">{error || status}</div>

      {menu && (
        <div
          className="context-menu"
          style={{
            left: Math.min(menu.x, window.innerWidth - 160),
            top: Math.min(menu.y, window.innerHeight - 240),
          }}
        >
          {menu.entry && (
            <button className="menu-item" onClick={() => { setMenu(null); onSend(); }}>
              {t("发送")}
            </button>
          )}
          {menu.entry && singleSel?.dir && (
            <button className="menu-item" onClick={() => { setMenu(null); openEntry(singleSel); }}>
              {t("打开")}
            </button>
          )}
          {!menu.entry && (
            <button
              className="menu-item"
              onClick={() => {
                setMenu(null);
                setDialog({ kind: "mkdir", value: "" });
              }}
            >
              {t("新建文件夹")}
            </button>
          )}
          {menu.entry && singleSel && (
            <button
              className="menu-item"
              onClick={() => {
                setDialog({ kind: "rename", value: singleSel.name, entry: singleSel });
                setMenu(null);
              }}
            >
              {t("重命名")}
            </button>
          )}
          {menu.entry && (
            <button
              className="menu-item"
              onClick={() => {
                setDialog({ kind: "delete", entries: selectedEntries });
                setMenu(null);
              }}
            >
              {t("删除")}
            </button>
          )}
          <button className="menu-item" onClick={() => { setMenu(null); refresh(); }}>
            {t("刷新")}
          </button>
          {!menu.entry && (
            <button className="menu-item" onClick={() => { setMenu(null); onToggleDual(); }}>
              {t("单栏管理")}
            </button>
          )}
        </div>
      )}

      {(dialog?.kind === "mkdir" || dialog?.kind === "rename") && (
        <div className="modal-mask">
          <div className="modal">
            <h3>{dialog.kind === "mkdir" ? t("新建文件夹") : t("重命名")}</h3>
            <input
              className="fm-dialog-input"
              autoFocus
              value={dialog.value}
              onChange={(e) => setDialog({ ...dialog, value: e.target.value })}
              onKeyDown={(e) => {
                if (e.key === "Enter") {
                  const v = dialog.value.trim();
                  if (!v) return;
                  if (dialog.kind === "mkdir") void doMkdir(v);
                  else void doRename(v, dialog.entry);
                } else if (e.key === "Escape") setDialog(null);
              }}
            />
            <div className="modal-actions">
              <button className="btn" onClick={() => setDialog(null)}>
                {t("取消")}
              </button>
              <button
                className="btn primary"
                onClick={() => {
                  const v = dialog.value.trim();
                  if (!v) return;
                  if (dialog.kind === "mkdir") void doMkdir(v);
                  else void doRename(v, dialog.entry);
                }}
              >
                {t("确认")}
              </button>
            </div>
          </div>
        </div>
      )}

      {dialog?.kind === "delete" && (
        <div className="modal-mask">
          <div className="modal">
            <h3>{t("删除")}</h3>
            <div className="hint">
              {dialog.entries.length === 1
                ? dialog.entries[0].name
                : `${dialog.entries.length} ${t("项")}`}
            </div>
            <div className="modal-actions">
              <button className="btn" onClick={() => setDialog(null)}>
                {t("取消")}
              </button>
              <button className="btn primary" onClick={() => doDelete(dialog.entries)}>
                {t("确认")}
              </button>
            </div>
          </div>
        </div>
      )}
    </div>
  );
}
