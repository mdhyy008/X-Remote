import { useEffect, useRef } from "react";
import { invoke } from "@tauri-apps/api/core";
import { Terminal } from "@xterm/xterm";
import { FitAddon } from "@xterm/addon-fit";
import "@xterm/xterm/css/xterm.css";
import type { Target } from "../lib/types";
import { RemoteClient } from "../lib/ws";

export default function TermTab({
  target,
  active,
  blocked,
}: {
  target: Target;
  active: boolean;
  blocked?: boolean;
}) {
  const hostRef = useRef<HTMLDivElement | null>(null);
  const termRef = useRef<Terminal | null>(null);
  const fitRef = useRef<FitAddon | null>(null);
  const clientRef = useRef<RemoteClient | null>(null);
  const blockedRef = useRef(false);
  blockedRef.current = !!blocked;

  useEffect(() => {
    const host = hostRef.current;
    if (!host) return;
    const term = new Terminal({
      fontFamily: "'Cascadia Mono', Consolas, 'Courier New', monospace",
      fontSize: 14,
      lineHeight: 1.2,
      cursorBlink: true,
      scrollback: 4000,
      theme: { background: "#0b0f14", foreground: "#d7dbe0" },
    });
    const fit = new FitAddon();
    term.loadAddon(fit);
    term.open(host);
    termRef.current = term;
    fitRef.current = fit;

    let disposed = false;
    const syncSize = () => {
      try {
        fit.fit();
        if (!disposed) clientRef.current?.termResize(term.cols, term.rows);
      } catch {
        /* 尺寸尚未就绪 */
      }
    };

    const client = new RemoteClient(
      target.url,
      target.password,
      target.name ?? "",
      {
        onWelcome: (w) => {
          invoke("remember_device", {
            url: target.url,
            name: w.name || target.label,
            password: target.password,
            platform: w.os,
          }).catch(console.error);
          syncSize();
          term.focus();
        },
        onError: (message) => term.writeln(`\x1b[31m${message}\x1b[0m`),
        onClose: () => {
          if (!disposed) term.writeln("\r\n\x1b[90m连接已断开\x1b[0m");
        },
        onFrame: () => {},
        onTermData: (data) => term.write(data),
        onTermExit: () => term.writeln("\r\n\x1b[90m终端会话已结束\x1b[0m"),
      },
      "term"
    );
    clientRef.current = client;
    client.connect();

    const copySelection = () => {
      const sel = term.getSelection();
      if (sel) invoke("write_clipboard_text", { text: sel }).catch(console.error);
    };
    const pasteClipboard = async () => {
      if (blockedRef.current) return;
      try {
        const text = await invoke<string>("read_clipboard_text");
        if (text) term.paste(text);
      } catch {
        /* 剪贴板不可用 */
      }
    };
    // 标准快捷键：有选中时 Ctrl+C 复制，否则交给终端发中断；Ctrl+V 粘贴
    term.attachCustomKeyEventHandler((ev) => {
      if (ev.type !== "keydown") return true;
      const mod = ev.ctrlKey || ev.metaKey;
      if (mod && !ev.shiftKey && ev.code === "KeyC") {
        if (!term.hasSelection()) return true;
        copySelection();
        return false;
      }
      if (mod && !ev.shiftKey && ev.code === "KeyV") {
        void pasteClipboard();
        return false;
      }
      return true;
    });
    // 右键粘贴
    const termEl = term.element;
    const onContextMenu = (ev: MouseEvent) => {
      ev.preventDefault();
      void pasteClipboard();
    };
    termEl?.addEventListener("contextmenu", onContextMenu);

    const dataSub = term.onData((d) => {
      if (!blockedRef.current) client.termInput(d);
    });
    const firstFit = window.setTimeout(syncSize, 60);
    window.addEventListener("resize", syncSize);
    const ro = new ResizeObserver(syncSize);
    ro.observe(host);

    return () => {
      disposed = true;
      window.clearTimeout(firstFit);
      window.removeEventListener("resize", syncSize);
      ro.disconnect();
      termEl?.removeEventListener("contextmenu", onContextMenu);
      dataSub.dispose();
      client.close();
      term.dispose();
      termRef.current = null;
      fitRef.current = null;
      clientRef.current = null;
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [target.id, target.url, target.password]);

  useEffect(() => {
    if (!active) return;
    const timer = window.setTimeout(() => {
      try {
        fitRef.current?.fit();
        const term = termRef.current;
        if (term && clientRef.current) clientRef.current.termResize(term.cols, term.rows);
        term?.focus();
      } catch {
        /* 忽略 */
      }
    }, 40);
    return () => window.clearTimeout(timer);
  }, [active]);

  return (
    <div className="term-tab" style={{ display: active ? undefined : "none" }}>
      <div className="term-host" ref={hostRef} />
    </div>
  );
}
