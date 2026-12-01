import { useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { useApp } from "../lib/app-context";

interface ConfirmReq {
  id: number;
  peer: string;
}

export default function ConfirmPrompt() {
  const { t } = useApp();
  const [req, setReq] = useState<ConfirmReq | null>(() => window.__CONFIRM__ ?? null);

  useEffect(() => {
    const unReq = listen<ConfirmReq>("confirm-connection", (e) => setReq(e.payload));
    const unCancel = listen<number>("confirm-cancelled", (e) =>
      setReq((r) => (r && r.id === e.payload ? null : r))
    );
    return () => {
      unReq.then((f) => f());
      unCancel.then((f) => f());
    };
  }, []);

  useEffect(() => {
    if (!req) getCurrentWindow().destroy().catch(() => {});
  }, [req]);

  function reply(accept: boolean) {
    if (!req) return;
    invoke("reply_connection", { id: req.id, accept }).catch(console.error);
    getCurrentWindow().destroy().catch(() => {});
  }

  if (!req) return null;

  return (
    <div className="confirm-prompt">
      <div className="confirm-title">{t("确认连接")}</div>
      <div className="confirm-peer" title={req.peer}>
        {req.peer || "—"}
      </div>
      <div className="confirm-sub">{t("对方请求控制本机")}</div>
      <div className="confirm-actions">
        <button className="btn" onClick={() => reply(false)}>
          {t("拒绝")}
        </button>
        <button className="btn primary" onClick={() => reply(true)}>
          {t("接受")}
        </button>
      </div>
    </div>
  );
}
