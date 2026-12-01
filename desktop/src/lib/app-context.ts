import { createContext, useContext } from "react";
import type { Settings } from "./types";

export interface AppCtx {
  settings: Settings | null;
  save: (next: Settings) => Promise<Settings>;
  lang: string;
  t: (zh: string) => string;
  isControl: boolean;
}

export const AppContext = createContext<AppCtx>({
  settings: null,
  save: async (s) => s,
  lang: "zh",
  t: (zh) => zh,
  isControl: false,
});

export function useApp() {
  return useContext(AppContext);
}
