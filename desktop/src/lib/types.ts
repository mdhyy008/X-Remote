export interface MonitorInfo {
  id: number;
  name: string;
  x: number;
  y: number;
  w: number;
  h: number;
  primary: boolean;
}

export interface Target {
  id: number;
  url: string;
  password: string;
  label: string;
  name: string;
  kind: string; // screen | term | files
  askPassword?: boolean;
}

export interface Peer {
  name: string;
  ip: string;
  port: number;
  locked: boolean;
  os: string;
}

export interface LocalInfo {
  name: string;
  ips: string[];
  ipv6: string[];
  port: number;
  password: string;
  hostRunning: boolean;
  controlling: boolean;
  otp: string;
  authMode: string;
  webUrl: string;
  relayId: string;
  relayState: string; // off | connecting | online
}

export interface RelayDevice {
  id: string;
  name: string;
  os: string;
}

export interface RecentDevice {
  url: string;
  name: string;
  password: string;
  last: number;
  platform?: string;
}

export interface Settings {
  port: number;
  blockDiscovery: boolean;
  autoPause: boolean;
  password: string;
  authMode: string; // fixed | otp | confirm
  twoFactor: boolean;
  allowInput: boolean;
  allowClipboard: boolean;
  allowFilePaste: boolean;
  allowFileTransfer: boolean;
  allowTerminal: boolean;
  allowReboot: boolean;
  allowWeb: boolean;
  webToken?: string;
  preset: string;
  removeWallpaper: boolean;
  textureRender: boolean;
  ipv6: boolean;
  relay: string;
  relayId?: string;
  theme: string; // light | dark | blue | green
  background: string; // data URL 或空
  language: string; // zh | en
  confirmClose: boolean;
  autostart: boolean;
  pinHash: string;
  recent?: RecentDevice[];
  codecs?: Record<string, string>;
  fileDual?: boolean;
}

export interface Welcome {
  t: "welcome";
  name: string;
  os?: string;
  monitors: MonitorInfo[];
  tile: number;
  canDeflate: boolean;
  preset: string;
  codec?: string;
  codecs?: string[];
}

export interface ServerError {
  t: "error";
  message: string;
}

export type Preset = "smooth" | "balance" | "hd" | "ultra";
