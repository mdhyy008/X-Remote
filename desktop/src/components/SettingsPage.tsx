import { useCallback, useEffect, useRef, useState, type ChangeEvent, type ReactNode } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import type { LocalInfo, Settings } from "../lib/types";
import { useApp } from "../lib/app-context";
import { hashPin } from "../lib/pin";

const THEMES = [
  { v: "light", l: "浅色" },
  { v: "dark", l: "深色" },
  { v: "blue", l: "蓝色" },
  { v: "green", l: "绿色" },
];

const AUTH_MODES = [
  { v: "none", l: "无密码" },
  { v: "fixed", l: "固定密码" },
  { v: "otp", l: "一次性密码" },
  { v: "confirm", l: "弹窗确认" },
];

const LANGS = [
  { v: "zh", l: "中文" },
  { v: "en", l: "英文" },
];

function Row({
  label,
  value,
  multiline,
  href,
}: {
  label: string;
  value: string;
  multiline?: boolean;
  href?: string;
}) {
  return (
    <div className={"row" + (multiline ? " multiline" : "")}>
      <span className="row-label">{label}</span>
      {href ? (
        <button
          className="row-value link"
          title={href}
          onClick={() => invoke("open_url", { url: href }).catch(console.error)}
        >
          {value || href}
        </button>
      ) : (
        <span className="row-value">{value || "—"}</span>
      )}
    </div>
  );
}

function Toggle({
  label,
  desc,
  checked,
  onChange,
  disabled,
}: {
  label: string;
  desc?: string;
  checked: boolean;
  onChange: (v: boolean) => void;
  disabled?: boolean;
}) {
  return (
    <label
      className={
        "switch-row" + (disabled ? " disabled" : "") + (desc ? " has-desc" : "")
      }
    >
      {desc ? (
        <span className="switch-text">
          <span>{label}</span>
          <span className="switch-desc">{desc}</span>
        </span>
      ) : (
        <span>{label}</span>
      )}
      <span className={"switch" + (checked ? " on" : "")}>
        <input
          type="checkbox"
          checked={checked}
          disabled={disabled}
          onChange={(e) => onChange(e.target.checked)}
        />
        <span className="switch-knob" />
      </span>
    </label>
  );
}

function Field({ label, children }: { label: string; children: ReactNode }) {
  return (
    <label className="field">
      <span>{label}</span>
      {children}
    </label>
  );
}

export default function SettingsPage() {
  const { settings, save, t } = useApp();
  const [local, setLocal] = useState<LocalInfo | null>(null);
  const [draft, setDraft] = useState<Settings | null>(settings);
  const [pinOpen, setPinOpen] = useState(false);
  const [pinInput, setPinInput] = useState("");
  const [pinErr, setPinErr] = useState(false);
  const fileRef = useRef<HTMLInputElement | null>(null);
  const saveTimer = useRef<number | null>(null);
  const pendingRef = useRef<Settings | null>(null);

  const refreshLocal = useCallback(() => {
    invoke<LocalInfo>("get_local_info").then(setLocal).catch(console.error);
  }, []);

  useEffect(() => {
    refreshLocal();
  }, [refreshLocal]);

  useEffect(() => {
    if (draft == null && settings) setDraft(settings);
  }, [settings, draft]);

  useEffect(() => {
    const un = listen("settings-changed", () => refreshLocal());
    return () => {
      un.then((f) => f());
    };
  }, [refreshLocal]);

  // 改动即保存：无未保存状态，输入停顿后自动落盘
  useEffect(() => {
    if (!draft || draft === settings) return;
    if (saveTimer.current) window.clearTimeout(saveTimer.current);
    pendingRef.current = draft;
    saveTimer.current = window.setTimeout(() => {
      pendingRef.current = null;
      const body: Settings = { ...draft, port: Number(draft.port) || 41050 };
      save(body)
        .then(refreshLocal)
        .catch(console.error);
    }, 400);
    return () => {
      if (saveTimer.current) window.clearTimeout(saveTimer.current);
    };
    // settings 不参与依赖，避免保存回写后再次触发
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [draft, save, refreshLocal]);

  // 离开设置页时把还在防抖里的改动立即保存
  useEffect(() => {
    return () => {
      const body = pendingRef.current;
      if (!body) return;
      pendingRef.current = null;
      save({ ...body, port: Number(body.port) || 41050 }).catch(console.error);
    };
  }, [save]);

  function update<K extends keyof Settings>(key: K, value: Settings[K]) {
    setDraft((s) => (s ? { ...s, [key]: value } : s));
  }

  function pickBackground() {
    fileRef.current?.click();
  }

  function onFile(e: ChangeEvent<HTMLInputElement>) {
    const f = e.target.files?.[0];
    e.target.value = "";
    if (!f) return;
    const reader = new FileReader();
    reader.onload = () => {
      const src = typeof reader.result === "string" ? reader.result : "";
      if (!src) return;
      // 统一缩到 1920 长边并转 JPEG，避免大图撑爆配置
      const img = new Image();
      img.onload = () => {
        const max = 1920;
        const scale = Math.min(1, max / Math.max(img.width, img.height));
        const w = Math.max(1, Math.round(img.width * scale));
        const h = Math.max(1, Math.round(img.height * scale));
        const canvas = document.createElement("canvas");
        canvas.width = w;
        canvas.height = h;
        const ctx = canvas.getContext("2d");
        if (!ctx) {
          update("background", src);
          return;
        }
        ctx.drawImage(img, 0, 0, w, h);
        let out = src;
        try {
          out = canvas.toDataURL("image/jpeg", 0.82);
        } catch {
          out = src;
        }
        update("background", out.length < src.length ? out : src);
      };
      img.onerror = () => update("background", src);
      img.src = src;
    };
    reader.readAsDataURL(f);
  }

  function applyPin() {
    const pin = pinInput.trim();
    if (!/^\d{4,6}$/.test(pin)) {
      setPinErr(true);
      return;
    }
    update("pinHash", hashPin(pin));
    setPinOpen(false);
    setPinInput("");
    setPinErr(false);
  }

  if (!draft) return null;

  return (
    <div className="settings-page">
      <section className="settings-cat">
        <h1 className="cat-title">{t("被控端")}</h1>
        <div className="page-grid">
          <section className="card">
            <h2>{t("安全验证")}</h2>
            <div className="form">
              <div className="field">
                <span>{t("鉴权方式")}</span>
                <div className="seg">
                  {AUTH_MODES.map((m) => (
                    <button
                      key={m.v}
                      className={"seg-item" + (draft.authMode === m.v ? " active" : "")}
                      onClick={() => update("authMode", m.v)}
                    >
                      {t(m.l)}
                    </button>
                  ))}
                </div>
              </div>
              {draft.authMode === "fixed" && (
                <Field label={t("密码")}>
                  <input
                    type="text"
                    value={draft.password}
                    onChange={(e) => update("password", e.target.value)}
                  />
                </Field>
              )}
              {draft.authMode === "otp" && (
                <div className="row">
                  <span className="row-label">{t("当前一次性密码")}</span>
                  <span className="row-value pin-code">{local?.otp || "------"}</span>
                </div>
              )}
              <Toggle
                label={t("启用双重认证验证码")}
                checked={draft.twoFactor}
                onChange={(v) => update("twoFactor", v)}
              />
            </div>
            <div className="card-divider" />
            <div className="row">
              <span className="row-label">{t("PIN码")}</span>
              <span className="row-value">
                <span className="hint">{draft.pinHash ? t("已启用") : t("未启用")}</span>
                {draft.pinHash ? (
                  <button
                    className="btn small"
                    style={{ marginLeft: 10 }}
                    onClick={() => {
                      update("pinHash", "");
                    }}
                  >
                    {t("关闭PIN码")}
                  </button>
                ) : (
                  <button
                    className="btn small"
                    style={{ marginLeft: 10 }}
                    onClick={() => {
                      setPinInput("");
                      setPinErr(false);
                      setPinOpen(true);
                    }}
                  >
                    {t("设置PIN码")}
                  </button>
                )}
              </span>
            </div>
          </section>

          <section className="card">
            <h2>{t("被控权限")}</h2>
            <div className="toggles">
              <Toggle
                label={t("允许控制键盘鼠标")}
                checked={draft.allowInput}
                onChange={(v) => update("allowInput", v)}
              />
              <Toggle
                label={t("同步剪切板")}
                checked={draft.allowClipboard}
                onChange={(v) => update("allowClipboard", v)}
              />
              <Toggle
                label={t("复制粘贴文件")}
                checked={draft.allowFilePaste}
                onChange={(v) => update("allowFilePaste", v)}
              />
              <Toggle
                label={t("允许X文件管理")}
                checked={draft.allowFileTransfer}
                onChange={(v) => update("allowFileTransfer", v)}
              />
              <Toggle
                label={t("使用终端")}
                checked={draft.allowTerminal}
                onChange={(v) => update("allowTerminal", v)}
              />
              <Toggle
                label={t("远程重启")}
                checked={draft.allowReboot}
                onChange={(v) => update("allowReboot", v)}
              />
              <Toggle
                label={t("通过网页控制屏幕")}
                checked={draft.allowWeb}
                onChange={(v) => update("allowWeb", v)}
              />
            </div>
          </section>

          <section className="card">
            <h2>{t("网络")}</h2>
            <div className="form">
              <Field label={t("被控端口")}>
                <input
                  type="number"
                  value={draft.port}
                  onChange={(e) => update("port", Number(e.target.value))}
                />
              </Field>
              <Toggle
                label={t("拒绝局域网扫描")}
                desc={t("不广播本机，局域网内其他电脑扫描不到")}
                checked={draft.blockDiscovery}
                onChange={(v) => update("blockDiscovery", v)}
              />
              <Toggle
                label={t("启用 IPv6 连接")}
                checked={draft.ipv6}
                onChange={(v) => update("ipv6", v)}
              />
              <Field label={t("中继服务器")}>
                <div className="field-line">
                  <input
                    type="text"
                    value={draft.relay}
                    placeholder="relay.example.com"
                    spellCheck={false}
                    onChange={(e) => update("relay", e.target.value)}
                  />
                  <button
                    className="icon-btn"
                    title={t("使用说明")}
                    onClick={() => invoke("open_manual").catch(console.error)}
                  >
                    <svg width="18" height="18" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.8" strokeLinecap="round" strokeLinejoin="round">
                      <path d="M4 5.5A2.5 2.5 0 0 1 6.5 3H20v15H6.5A2.5 2.5 0 0 0 4 20.5z" />
                      <path d="M4 20.5A2.5 2.5 0 0 1 6.5 18H20" />
                    </svg>
                  </button>
                </div>
              </Field>
            </div>
          </section>

          <section className="card">
            <h2>{t("画面")}</h2>
            <div className="form">
              <Toggle
                label={t("被控时移除桌面壁纸")}
                desc={t("被控期间临时隐藏壁纸，减少画面传输")}
                checked={draft.removeWallpaper}
                onChange={(v) => update("removeWallpaper", v)}
              />
            </div>
          </section>
        </div>
      </section>

      <section className="settings-cat">
        <h1 className="cat-title">{t("软件")}</h1>
        <div className="page-grid">
          <section className="card">
            <h2>{t("外观")}</h2>
            <div className="form">
              <div className="field">
                <span>{t("主题")}</span>
                <div className="swatches">
                  {THEMES.map((th) => (
                    <button
                      key={th.v}
                      className={"swatch " + th.v + (draft.theme === th.v ? " active" : "")}
                      title={t(th.l)}
                      onClick={() => {
                        update("theme", th.v);
                        document.documentElement.dataset.theme = th.v;
                      }}
                    />
                  ))}
                </div>
              </div>
              <div className="field">
                <span>{t("背景图片")}</span>
                <div className="btn-row grow">
                  <input
                    ref={fileRef}
                    type="file"
                    accept="image/*"
                    style={{ display: "none" }}
                    onChange={onFile}
                  />
                  <button className="btn small" onClick={pickBackground}>
                    {t("选择图片")}
                  </button>
                  {draft.background && (
                    <button className="btn small" onClick={() => update("background", "")}>
                      {t("清除")}
                    </button>
                  )}
                </div>
              </div>
              {draft.background && (
                <img className="bg-preview" src={draft.background} alt="" />
              )}
              <div className="field">
                <span>{t("语言")}</span>
                <div className="seg">
                  {LANGS.map((lg) => (
                    <button
                      key={lg.v}
                      className={"seg-item" + (draft.language === lg.v ? " active" : "")}
                      onClick={() => update("language", lg.v)}
                    >
                      {t(lg.l)}
                    </button>
                  ))}
                </div>
              </div>
            </div>
          </section>

          <section className="card">
            <h2>{t("渲染")}</h2>
            <div className="toggles">
              <Toggle
                label={t("启用纹理渲染")}
                desc={t("用显卡渲染画面，延迟更低，个别显卡可能花屏")}
                checked={draft.textureRender}
                onChange={(v) => update("textureRender", v)}
              />
            </div>
          </section>

          <section className="card">
            <h2>{t("行为")}</h2>
            <div className="toggles">
              <Toggle
                label={t("自动暂停不活跃会话")}
                desc={t("控制窗口切到后台或 60 秒无操作时自动暂停画面")}
                checked={draft.autoPause}
                onChange={(v) => update("autoPause", v)}
              />
              <Toggle
                label={t("关闭标签页时二次确认")}
                checked={draft.confirmClose}
                onChange={(v) => update("confirmClose", v)}
              />
              <Toggle
                label={t("开机自启")}
                checked={draft.autostart}
                onChange={(v) => update("autostart", v)}
              />
              <Toggle
                label={t("双栏文件管理")}
                checked={!!draft.fileDual}
                onChange={(v) => {
                  update("fileDual", v);
                  invoke("set_file_dual", { dual: v }).catch(console.error);
                }}
              />
            </div>
          </section>
        </div>
      </section>

      <section className="settings-cat">
        <h1 className="cat-title">{t("关于")}</h1>
        <div className="page-grid">
          <section className="card">
            <div className="rows">
              <Row label={t("开发者")} value="明灯花月夜" />
              <Row
                label={t("开源地址")}
                value="github.com/mdhyy008/X-Remote"
                href="https://github.com/mdhyy008/X-Remote"
              />
              <Row
                label={t("发布地址")}
                value="github.com/mdhyy008/X-Remote/releases"
                href="https://github.com/mdhyy008/X-Remote/releases"
              />
              <Row
                label={t("开发初衷")}
                multiline
                value={t(
                  "市面上的远控软件大多要注册登录、限速、塞广告。做 X远控 只是想给局域网里的设备留一条干净直接的路：装好即用，简单、稳定、不打扰。"
                )}
              />
            </div>
          </section>
        </div>
      </section>

      {pinOpen && (
        <div className="modal-mask" onClick={() => setPinOpen(false)}>
          <div className="modal" onClick={(e) => e.stopPropagation()}>
            <h3>{t("设置PIN码")}</h3>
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
                if (e.key === "Enter") applyPin();
              }}
              placeholder="4-6"
            />
            {pinErr && <div className="hint warn">{t("PIN码错误")}</div>}
            <div className="modal-actions">
              <button className="btn" onClick={() => setPinOpen(false)}>
                {t("取消")}
              </button>
              <button className="btn primary" onClick={applyPin}>
                {t("确认")}
              </button>
            </div>
          </div>
        </div>
      )}
    </div>
  );
}
