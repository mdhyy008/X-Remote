import type { ServerError, Welcome } from "./types";

export interface ClientHandlers {
  onWelcome: (w: Welcome) => void;
  onError: (message: string) => void;
  onClose: () => void;
  onFrame: (data: ArrayBuffer) => void;
  onWaiting?: () => void;
  onNeedCode?: () => void;
  onClipboard?: (text: string) => void;
  onExecResult?: (id: number, output: string) => void;
  onReboot?: (ok: boolean) => void;
  onNotice?: (message: string) => void;
  onTermData?: (data: string) => void;
  onTermExit?: () => void;
  onFsResult?: (id: number, msg: Record<string, unknown>) => void;
  onFsFile?: (id: number, rel: string) => void;
  onFsChunk?: (id: number, data: string) => void;
  onFsDone?: (id: number, ok: boolean, message: string, size: number) => void;
  onFsUploadDone?: (id: number, ok: boolean, message: string) => void;
  onPasteDir?: (id: number, ok: boolean, path: string, message: string) => void;
  onPong?: (ts: number) => void;
}

export type ClientMode = "screen" | "term" | "files";

export class RemoteClient {
  private ws: WebSocket | null = null;
  private closedByUs = false;

  constructor(
    private url: string,
    private password: string,
    private name: string,
    private handlers: ClientHandlers,
    private mode: ClientMode = "screen"
  ) {}

  connect() {
    let ws: WebSocket;
    try {
      ws = new WebSocket(this.url);
    } catch {
      this.handlers.onError("地址无效");
      return;
    }
    ws.binaryType = "arraybuffer";
    this.ws = ws;
    ws.onopen = () => {
      this.send({ t: "hello", password: this.password, name: this.name, mode: this.mode });
    };
    ws.onmessage = (ev) => {
      if (typeof ev.data === "string") {
        let msg: unknown;
        try {
          msg = JSON.parse(ev.data);
        } catch {
          return;
        }
        const m = msg as { t?: string };
        if (m.t === "welcome") this.handlers.onWelcome(msg as Welcome);
        else if (m.t === "error") this.handlers.onError((msg as ServerError).message);
        else if (m.t === "waiting") this.handlers.onWaiting?.();
        else if (m.t === "needCode") this.handlers.onNeedCode?.();
        else if (m.t === "clipboard")
          this.handlers.onClipboard?.((msg as { text: string }).text);
        else if (m.t === "execResult") {
          const r = msg as { id: number; output: string };
          this.handlers.onExecResult?.(r.id, r.output);
        } else if (m.t === "reboot")
          this.handlers.onReboot?.((msg as { ok: boolean }).ok);
        else if (m.t === "notice")
          this.handlers.onNotice?.((msg as { message: string }).message);
        else if (m.t === "termData")
          this.handlers.onTermData?.((msg as { data: string }).data);
        else if (m.t === "termExit") this.handlers.onTermExit?.();
        else if (m.t === "fsResult")
          this.handlers.onFsResult?.(
            (msg as { id: number }).id,
            msg as Record<string, unknown>
          );
        else if (m.t === "fsFile")
          this.handlers.onFsFile?.(
            (msg as { id: number }).id,
            (msg as { rel: string }).rel
          );
        else if (m.t === "fsChunk")
          this.handlers.onFsChunk?.(
            (msg as { id: number }).id,
            (msg as { data: string }).data
          );
        else if (m.t === "fsDone") {
          const r = msg as { id: number; ok: boolean; message?: string; size?: number };
          this.handlers.onFsDone?.(r.id, r.ok, r.message ?? "", r.size ?? 0);
        } else if (m.t === "fsUploadDone") {
          const r = msg as { id: number; ok: boolean; message?: string };
          this.handlers.onFsUploadDone?.(r.id, r.ok, r.message ?? "");
        } else if (m.t === "pasteDir") {
          const r = msg as { id: number; ok: boolean; path?: string; message?: string };
          this.handlers.onPasteDir?.(r.id, r.ok, r.path ?? "", r.message ?? "");
        } else if (m.t === "pong") {
          this.handlers.onPong?.((msg as { ts: number }).ts);
        }
      } else if (ev.data instanceof ArrayBuffer) {
        this.handlers.onFrame(ev.data);
      }
    };
    ws.onclose = () => {
      this.ws = null;
      if (!this.closedByUs) this.handlers.onClose();
    };
    ws.onerror = () => {
      /* onclose 会跟进 */
    };
  }

  private send(obj: unknown) {
    if (this.ws && this.ws.readyState === WebSocket.OPEN) {
      this.ws.send(JSON.stringify(obj));
    }
  }

  verify(code: string) {
    this.send({ t: "verifyCode", code });
  }

  ping(ts: number) {
    this.send({ t: "ping", ts });
  }

  selectMonitor(id: number) {
    this.send({ t: "selectMonitor", id });
  }

  setPreset(preset: string) {
    this.send({ t: "setPreset", preset });
  }

  setCodec(codec: string) {
    this.send({ t: "setCodec", codec });
  }

  move(x: number, y: number) {
    this.send({ t: "input", ev: { k: "move", x, y } });
  }

  down(x: number, y: number, button: number) {
    this.send({ t: "input", ev: { k: "down", x, y, button } });
  }

  up(x: number, y: number, button: number) {
    this.send({ t: "input", ev: { k: "up", x, y, button } });
  }

  wheel(x: number, y: number, delta: number) {
    this.send({ t: "input", ev: { k: "wheel", x, y, delta } });
  }

  key(scan: number, extended: boolean, down: boolean) {
    this.send({ t: "input", ev: { k: "key", scan, extended, down } });
  }

  clipboard(text: string) {
    this.send({ t: "clipboard", text });
  }

  pasteBegin(id: number) {
    this.send({ t: "pasteBegin", id });
  }

  pasteMkdir(paths: string[]) {
    this.send({ t: "pasteMkdir", paths });
  }

  pasteSetClipboard(paths: string[]) {
    this.send({ t: "pasteSetClipboard", paths });
  }

  exec(id: number, cmd: string) {
    this.send({ t: "exec", id, cmd });
  }

  reboot() {
    this.send({ t: "reboot" });
  }

  termInput(data: string) {
    this.send({ t: "termInput", data });
  }

  termResize(cols: number, rows: number) {
    this.send({ t: "termResize", cols, rows });
  }

  fsDrives(id: number) {
    this.send({ t: "fsDrives", id });
  }

  fsQuick(id: number) {
    this.send({ t: "fsQuick", id });
  }

  fsList(id: number, path: string) {
    this.send({ t: "fsList", id, path });
  }

  fsDownload(id: number, path: string) {
    this.send({ t: "fsDownload", id, path });
  }

  fsUploadStart(id: number, path: string) {
    this.send({ t: "fsUploadStart", id, path });
  }

  fsUploadChunk(id: number, data: string) {
    this.send({ t: "fsUploadChunk", id, data });
  }

  fsUploadEnd(id: number) {
    this.send({ t: "fsUploadEnd", id });
  }

  fsMkdir(id: number, path: string) {
    this.send({ t: "fsMkdir", id, path });
  }

  fsDelete(id: number, paths: string[]) {
    this.send({ t: "fsDelete", id, paths });
  }

  fsRename(id: number, path: string, name: string) {
    this.send({ t: "fsRename", id, path, name });
  }

  close() {
    this.closedByUs = true;
    this.ws?.close();
    this.ws = null;
  }
}
