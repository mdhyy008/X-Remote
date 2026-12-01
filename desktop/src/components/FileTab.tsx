import { useEffect, useRef, useState } from "react";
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
  | { kind: "delete"; entry: FsEntry }
  | null;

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

export default function FileTab({
  target,
  active,
  blocked,
}: {
  target: Target;
  active: boolean;
  blocked?: boolean;
}) {
  const { t } = useApp();
  const [drives, setDrives] = useState<FsDrive[]>([]);
  const [path, setPath] = useState<string | null>(null);
  const [entries, setEntries] = useState<FsEntry[]>([]);
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState("");
  const [status, setStatus] = useState("");
  const [selected, setSelected] = useState<string | null>(null);
  const [menu, setMenu] = useState<MenuPos | null>(null);
  const [dialog, setDialog] = useState<DialogState>(null);
  const [dragOver, setDragOver] = useState(false);
  const [closed, setClosed] = useState(false);
  // 从主界面进来时先输密码再连接
  const [needPw, setNeedPw] = useState(!!target.askPassword);
  const [gatePw, setGatePw] = useState("");

  const passwordRef = useRef(target.password);
  const gateDoneRef = useRef(!target.askPassword);
  const clientRef = useRef<RemoteClient | null>(null);
  const seqRef = useRef(1);
  const pathRef = useRef<string | null>(null);
  const historyRef = useRef<string[]>([]);
  const downloadsRef = useRef<Record<number, string>>({});
  const dirRootsRef = useRef<Record<number, string>>({});
  const filePathRef = useRef<Record<number, Promise<string>>>({});
  const writesRef = useRef<Promise<unknown>>(Promise.resolve());
  const connectRef = useRef<() => void>(() => {});
  const activeRef = useRef(false);
  const blockedRef = useRef(false);

  pathRef.current = path;
  activeRef.current = active;
  blockedRef.current = !!blocked;

  function refresh() {
    const client = clientRef.current;
    if (!client) return;
    setLoading(true);
    setError("");
    if (pathRef.current === null) client.fsDrives(seqRef.current++);
    else client.fsList(seqRef.current++, pathRef.current);
  }

  useEffect(() => {
    passwordRef.current = target.password;
    function connect() {
      clientRef.current?.close();
      setClosed(false);
      setError("");
      setLoading(true);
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
            refresh();
          },
          onError: (message) => {
            setError(message);
            setLoading(false);
          },
          onWaiting: () => setStatus(t("等待被控端确认")),
          onNeedCode: () => {
            const code = window.prompt(t("输入验证码")) ?? "";
            if (code) client.verify(code.trim());
            else client.close();
          },
          onClose: () => {
            setLoading(false);
            setClosed(true);
          },
          onFrame: () => {},
          onFsResult: (_id, msg) => {
            const m = msg as unknown as FsMsg;
            if (m.kind === "drives") {
              // 回到盘符选择页：清掉当前目录，列表才会切回盘符
              setPath(null);
              pathRef.current = null;
              setEntries([]);
              setDrives(m.drives ?? []);
              setLoading(false);
            } else if (m.kind === "list") {
              setLoading(false);
              if (m.ok) {
                setEntries(m.entries ?? []);
                setPath(m.path ?? null);
              } else {
                setError(m.message ?? "");
              }
            } else if (m.kind === "uploadStart" && !m.ok) {
              setError(m.message ?? "");
              setStatus("");
            }
          },
          onFsFile: (id, rel) => {
            const root = dirRootsRef.current[id];
            if (!root) return;
            const save = invoke<string>("fs_download_save", { root, rel }).catch((e) => {
              setError(String(e));
              return "";
            });
            filePathRef.current[id] = save;
            writesRef.current = writesRef.current.then(() => save);
          },
          onFsChunk: (id, data) => {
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
          onFsDone: (id, ok, message, size) => {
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
          onFsUploadDone: (_id, ok, message) => {
            if (!ok) {
              setError(message);
              setStatus("");
              return;
            }
            setStatus(t("上传完成"));
            refresh();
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

  // 鼠标侧键（后退键 = button 3）返回上一级
  useEffect(() => {
    if (!active) return;
    function onMouseDown(e: MouseEvent) {
      if (e.button !== 3) return;
      e.preventDefault();
      if (!activeRef.current || blockedRef.current) return;
      if (needPw || closed || dialog) return;
      goBack();
    }
    function onAuxClick(e: MouseEvent) {
      if (e.button === 3) e.preventDefault();
    }
    window.addEventListener("mousedown", onMouseDown);
    window.addEventListener("auxclick", onAuxClick);
    return () => {
      window.removeEventListener("mousedown", onMouseDown);
      window.removeEventListener("auxclick", onAuxClick);
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [active, needPw, closed, dialog]);

  // Ctrl+V 把本机剪贴板里的文件上传到当前目录
  useEffect(() => {
    if (!active) return;
    function onKey(e: KeyboardEvent) {
      if (e.code !== "KeyV" || e.shiftKey || e.altKey) return;
      if (!(e.ctrlKey || e.metaKey)) return;
      const el = document.activeElement as HTMLElement | null;
      if (el && /^(INPUT|SELECT|TEXTAREA)$/.test(el.tagName)) return;
      if (!activeRef.current || blockedRef.current || needPw || closed || dialog) return;
      if (pathRef.current === null) return;
      e.preventDefault();
      if (e.repeat) return;
      void pasteUpload();
    }
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [active, needPw, closed, dialog]);

  // 拖入上传（只处理当前激活的标签页）
  useEffect(() => {
    if (!active) return;
    const un = getCurrentWebview().onDragDropEvent((e) => {
      if (!activeRef.current || blockedRef.current || pathRef.current === null) return;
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
    const id = seqRef.current++;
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
    const client = clientRef.current;
    if (!client) throw new Error(t("连接已断开"));
    if (meta.isDir) {
      const tree = await invoke<{
        dirs: string[];
        files: Array<{ path: string; rel: string; size: number }>;
      }>("local_collect_tree", { path: local });
      const destRoot = joinPath(dir, meta.name);
      for (const d of tree.dirs) {
        client.fsMkdir(seqRef.current++, d === "." ? destRoot : joinPath(destRoot, d));
      }
      for (const f of tree.files) {
        await uploadFile(client, f.path, joinPath(destRoot, f.rel), f.size, f.rel);
      }
    } else {
      await uploadFile(client, local, joinPath(dir, meta.name), meta.size, meta.name);
    }
    onEach();
  }

  async function download(entry: FsEntry) {
    const dir = pathRef.current;
    const client = clientRef.current;
    if (!dir || !client) return;
    const id = seqRef.current++;
    try {
      if (entry.dir) {
        const root = await invoke<string>("fs_download_dir_begin", { name: entry.name });
        dirRootsRef.current[id] = root;
        setStatus(`${t("下载")} ${entry.name}`);
        client.fsDownload(id, joinPath(dir, entry.name));
        return;
      }
      const file = await invoke<string>("fs_download_begin", { name: entry.name });
      downloadsRef.current[id] = file;
      setStatus(`${t("下载")} ${entry.name}`);
      client.fsDownload(id, joinPath(dir, entry.name));
    } catch (e) {
      setError(String(e));
    }
  }

  function navigate(next: string | null, push = true) {
    setMenu(null);
    setSelected(null);
    setError("");
    const client = clientRef.current;
    if (!client) return;
    if (push) {
      if (pathRef.current !== null) historyRef.current.push(pathRef.current);
      else historyRef.current.push("");
    }
    setLoading(true);
    if (next === null) client.fsDrives(seqRef.current++);
    else client.fsList(seqRef.current++, next);
  }

  function goBack() {
    const h = historyRef.current;
    if (!h.length) return;
    const prev = h.pop() ?? "";
    setMenu(null);
    setSelected(null);
    const client = clientRef.current;
    if (!client) return;
    setLoading(true);
    if (!prev) client.fsDrives(seqRef.current++);
    else client.fsList(seqRef.current++, prev);
  }

  function goUp() {
    if (pathRef.current === null) return;
    const parent = parentPath(pathRef.current);
    setMenu(null);
    setSelected(null);
    setLoading(true);
    setError("");
    const client = clientRef.current;
    if (!client) return;
    if (parent === null) client.fsDrives(seqRef.current++);
    else client.fsList(seqRef.current++, parent);
  }

  function openEntry(entry: FsEntry) {
    const dir = pathRef.current;
    if (!dir) return;
    if (entry.dir) navigate(joinPath(dir, entry.name));
    else void download(entry);
  }

  function entryMenu(e: React.MouseEvent, entry: FsEntry) {
    e.preventDefault();
    e.stopPropagation();
    setSelected(entry.name);
    setMenu({ x: e.clientX, y: e.clientY, entry });
  }

  function blankMenu(e: React.MouseEvent) {
    e.preventDefault();
    setSelected(null);
    setMenu({ x: e.clientX, y: e.clientY, entry: null });
  }

  function doMkdir(value: string) {
    const dir = pathRef.current;
    const client = clientRef.current;
    if (!dir || !client) return;
    client.fsMkdir(seqRef.current++, joinPath(dir, value));
    setDialog(null);
    window.setTimeout(refresh, 120);
  }

  function doRename(value: string, entry: FsEntry) {
    const dir = pathRef.current;
    const client = clientRef.current;
    if (!dir || !client) return;
    client.fsRename(seqRef.current++, joinPath(dir, entry.name), value);
    setDialog(null);
    window.setTimeout(refresh, 120);
  }

  function doDelete(entry: FsEntry) {
    const dir = pathRef.current;
    const client = clientRef.current;
    if (!dir || !client) return;
    client.fsDelete(seqRef.current++, [joinPath(dir, entry.name)]);
    setDialog(null);
    window.setTimeout(refresh, 120);
  }

  function submitGate() {
    passwordRef.current = gatePw;
    gateDoneRef.current = true;
    setGatePw("");
    setNeedPw(false);
    setError("");
    connectRef.current();
  }

  const list: Array<{ entry: FsEntry | null; drive?: FsDrive }> =
    path === null ? drives.map((d) => ({ entry: null, drive: d })) : entries.map((e) => ({ entry: e }));

  return (
    <div className="files-tab" style={{ display: active ? undefined : "none" }}>
      <div className="fm-bar">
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

      <div
        className="fm-body"
        onContextMenu={blankMenu}
        onClick={() => {
          setSelected(null);
          setMenu(null);
        }}
      >
        {loading && <div className="fm-empty">{t("加载中")}</div>}
        {!loading && list.length === 0 && <div className="fm-empty">—</div>}
        {!loading &&
          list.map((item) => {
            const key = item.entry ? item.entry.name : item.drive!.path;
            const isSel = item.entry ? selected === item.entry.name : false;
            return (
              <div
                key={key}
                className={"fm-row" + (isSel ? " sel" : "")}
                onClick={(e) => {
                  e.stopPropagation();
                  setMenu(null);
                  if (item.entry) setSelected(item.entry.name);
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

      {menu && (
        <div
          className="context-menu"
          style={{
            left: Math.min(menu.x, window.innerWidth - 160),
            top: Math.min(menu.y, window.innerHeight - 200),
          }}
        >
          {menu.entry?.dir && (
            <button className="menu-item" onClick={() => { const en = menu.entry!; setMenu(null); openEntry(en); }}>
              {t("打开")}
            </button>
          )}
          {menu.entry && (
            <button className="menu-item" onClick={() => { const en = menu.entry!; setMenu(null); void download(en); }}>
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
          {menu.entry && (
            <button
              className="menu-item"
              onClick={() => {
                setDialog({ kind: "rename", value: menu.entry!.name, entry: menu.entry! });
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
                setDialog({ kind: "delete", entry: menu.entry! });
                setMenu(null);
              }}
            >
              {t("删除")}
            </button>
          )}
          <button className="menu-item" onClick={() => { setMenu(null); refresh(); }}>
            {t("刷新")}
          </button>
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
            <div className="hint">{dialog.entry.name}</div>
            <div className="modal-actions">
              <button className="btn" onClick={() => setDialog(null)}>
                {t("取消")}
              </button>
              <button className="btn primary" onClick={() => doDelete((dialog as { kind: "delete"; entry: FsEntry }).entry)}>
                {t("确认")}
              </button>
            </div>
          </div>
        </div>
      )}
    </div>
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
