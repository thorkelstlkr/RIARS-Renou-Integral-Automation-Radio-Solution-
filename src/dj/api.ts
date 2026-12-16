import { invoke } from "@tauri-apps/api/core";

/** A whole station, or a DJ who goes on air in a station somewhere else. */
export type AppMode = "full" | "dj";
export type DjServer = "azuracast" | "riarscast" | "icecast";

export interface DjConnection {
  server: DjServer;
  config: { host: string; port: number; tls: boolean; mount: string; username: string; bitrate: number };
}

export interface DjForm {
  server: DjServer;
  host: string;
  port: number;
  tls: boolean;
  mount: string;
  username: string;
  /** Empty keeps the saved one, for the same server and account. */
  password: string;
  bitrate: number;
}

export interface StreamInfo {
  available: boolean;
  status: {
    state: "Disconnected" | "Connecting" | "Connected" | "Error";
    last_error: string | null;
  } | null;
}

export const dj = {
  mode: () => invoke<{ mode: AppMode; ask: boolean }>("app_mode_get"),
  /** Restarts the app when the mode changes. */
  setMode: (mode: AppMode) => invoke<void>("app_mode_set", { mode }),
  connection: () => invoke<DjConnection | null>("dj_connection_get"),
  save: (form: DjForm) => invoke<DjConnection>("dj_connection_save", { form }),
  connect: () => invoke<StreamInfo>("dj_connect"),
  stop: () => invoke<StreamInfo>("stream_stop"),
  status: () => invoke<StreamInfo>("stream_get"),
};
