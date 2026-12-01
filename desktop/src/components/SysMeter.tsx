import { useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { useApp } from "../lib/app-context";

interface SysStats {
  cpuTotal: number;
  cpuApp: number;
  memTotal: number;
  memUsed: number;
  memApp: number;
}

const GB = 1073741824;
const MB = 1048576;

function pct(n: number) {
  const v = n >= 10 ? Math.round(n) : Math.round(n * 10) / 10;
  return `${v}%`;
}

export default function SysMeter() {
  const { t } = useApp();
  const [s, setS] = useState<SysStats | null>(null);

  useEffect(() => {
    let alive = true;
    let timer = 0;
    const tick = async () => {
      try {
        const v = await invoke<SysStats>("system_stats");
        if (alive) setS(v);
      } catch {
        /* 采样失败保持上次值 */
      }
      if (alive) timer = window.setTimeout(tick, 2000);
    };
    tick();
    return () => {
      alive = false;
      clearTimeout(timer);
    };
  }, []);

  if (!s) return null;

  const cpuApp = Math.min(s.cpuApp, s.cpuTotal);
  const cpuOther = Math.max(s.cpuTotal - cpuApp, 0);
  const cpuFree = Math.max(100 - cpuApp - cpuOther, 0);
  const memUsedPct = s.memTotal ? (s.memUsed / s.memTotal) * 100 : 0;
  const memAppPct = s.memTotal ? (s.memApp / s.memTotal) * 100 : 0;
  const memOtherPct = Math.max(memUsedPct - memAppPct, 0);
  const memFreePct = Math.max(100 - memAppPct - memOtherPct, 0);

  return (
    <div className="sys-meter">
      <div className="sys-row">
        <span className="sys-label">CPU</span>
        <div className="sys-bar">
          <span className="sys-seg other" style={{ width: `${cpuOther}%` }} />
          <span className="sys-seg app" style={{ width: `${cpuApp}%` }} />
          <span className="sys-seg free" style={{ width: `${cpuFree}%` }} />
        </div>
      </div>
      <div className="sys-row">
        <span className="sys-label">{t("内存")}</span>
        <div className="sys-bar">
          <span className="sys-seg other" style={{ width: `${memOtherPct}%` }} />
          <span className="sys-seg app" style={{ width: `${memAppPct}%` }} />
          <span className="sys-seg free" style={{ width: `${memFreePct}%` }} />
        </div>
      </div>

      <div className="sys-tip">
        <div className="sys-tip-line">
          <span className="sys-tip-key">CPU</span>
          <span>
            {t("总占用")} {pct(s.cpuTotal)}
          </span>
        </div>
        <div className="sys-tip-line">
          <span className="sys-tip-key">{t("本应用")}</span>
          <span>{pct(cpuApp)}</span>
        </div>
        <div className="sys-tip-line">
          <span className="sys-tip-key">{t("其他")}</span>
          <span>{pct(cpuOther)}</span>
        </div>
        <div className="sys-tip-sep" />
        <div className="sys-tip-line">
          <span className="sys-tip-key">{t("内存")}</span>
          <span>
            {(s.memUsed / GB).toFixed(1)} / {(s.memTotal / GB).toFixed(1)} GB ·{" "}
            {pct(memUsedPct)}
          </span>
        </div>
        <div className="sys-tip-line">
          <span className="sys-tip-key">{t("本应用")}</span>
          <span>
            {Math.round(s.memApp / MB)} MB · {pct(memAppPct)}
          </span>
        </div>
      </div>
    </div>
  );
}
