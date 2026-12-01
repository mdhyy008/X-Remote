import { useCallback, useEffect, useMemo, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { getCurrentWindow } from "@tauri-apps/api/window";
import type { Settings, Target } from "./lib/types";
import { translate } from "./lib/i18n";
import { AppContext } from "./lib/app-context";
import Main from "./components/Main";
import ControlWindow from "./components/ControlWindow";
import ConfirmPrompt from "./components/ConfirmPrompt";

declare global {
  interface Window {
    __IS_CONTROL__?: boolean;
    __XREMOTE_SESSIONS__?: Target[];
    __CONFIRM__?: { id: number; peer: string };
  }
}

export default function App() {
  const [isControl] = useState(() => !!window.__IS_CONTROL__);
  const [windowLabel] = useState(() => getCurrentWindow().label);
  const [settings, setSettings] = useState<Settings | null>(null);

  const removeSplash = useCallback(() => {
    const el = document.getElementById("splash");
    if (!el || el.classList.contains("hide")) return;
    el.classList.add("hide");
    window.setTimeout(() => el.remove(), 260);
  }, []);

  useEffect(() => {
    if (settings) removeSplash();
  }, [settings, removeSplash]);

  useEffect(() => {
    const timer = window.setTimeout(removeSplash, 2000);
    return () => window.clearTimeout(timer);
  }, [removeSplash]);

  useEffect(() => {
    invoke<Settings>("get_settings").then(setSettings).catch(console.error);
    const un = listen<Settings>("settings-changed", (e) => setSettings(e.payload));
    return () => {
      un.then((f) => f());
    };
  }, []);

  useEffect(() => {
    if (!settings) return;
    const root = document.documentElement;
    root.dataset.theme = settings.theme || "light";
    root.dataset.lang = settings.language || "zh";
    if (settings.background) {
      root.style.setProperty("--bg-image", `url("${settings.background}")`);
    } else {
      root.style.removeProperty("--bg-image");
    }
    root.dataset.bg = settings.background ? "1" : "";
  }, [settings]);

  const save = useCallback(async (next: Settings) => {
    const res = await invoke<Settings>("save_settings", { settings: next });
    setSettings(res);
    return res;
  }, []);

  const ctx = useMemo(
    () => ({
      settings,
      save,
      lang: settings?.language || "zh",
      t: (zh: string) => translate(settings?.language || "zh", zh),
      isControl,
    }),
    [settings, save, isControl]
  );

  return (
    <AppContext.Provider value={ctx}>
      {windowLabel === "confirm" ? <ConfirmPrompt /> : isControl ? <ControlWindow /> : <Main />}
    </AppContext.Provider>
  );
}
