import type { Layout, Profile } from "./model";
import type { Settings } from "./settings";
import { invoke } from "@tauri-apps/api/core";

export type Shell = "pwsh" | "powershell" | "wsl" | `wsl:${string}`;
export type Status = "unknown" | "shell" | "idle" | "done" | "error" | "working" | "blocked";
export type Key = Readonly<{ id: number; generation: number }>;
export type Size = { cols: number; rows: number };
export type Details = { state: Status; kind?: "permission" | "question" | "auth"; msg?: string };
export type Existing = Details & { key: Key; shell: Shell; modes: string; exited: boolean; code?: number; running?: boolean; cwd?: string };
export type Total = { key: Key; bytes: number };

export const ipc = {
  acknowledgeClose: (id: number) => invoke<boolean>("acknowledge_close", { id }),
  selected: (id?: number) => invoke<void>("tab_selected", { id }),
  desktop: () => invoke<{ settings: Settings; layout: Layout | null; warning?: string }>("desktop"),
  save: (epoch: number, layout: Layout | null, flush: boolean) =>
    invoke<void>("save_layout", { epoch, layout, flush }),
  settings: () => invoke<Settings | null>("refresh_settings"),
  edit: () => invoke<void>("open_settings"),
  distributions: () => invoke<string[]>("distributions"),
  pick: () => invoke<string | null>("pick_directory"),
  validate: (profile: Profile) => invoke<void>("validate_profile", { profile }),
  notice: (id: number, notice: { name: string; label: string } | null) =>
    invoke<void>("notify_tab", { id, notice }),
  attach: () => invoke<{ epoch: number; sessions: Existing[] }>("pty_attach"),
  start: (epoch: number, key: Key, profile: Profile, size: Size) =>
    invoke<void>("pty_start", { epoch, key, profile, ...size }),
  resize: (epoch: number, key: Key, size: Size) =>
    invoke<void>("pty_resize", { epoch, key, ...size }),
  input: (epoch: number, key: Key, data: string | number[], reply: boolean, remaining = 0) =>
    invoke<boolean>("pty_input", { epoch, key, data, reply, remaining }),
  poll: (epoch: number, lastBatch: number, totals: Total[]) =>
    invoke<ArrayBuffer>("pty_poll", { epoch, lastBatch, totals }),
  ack: (epoch: number, totals: Total[]) => invoke<void>("pty_ack", { epoch, totals }),
  close: (epoch: number, key: Key) => invoke<void>("pty_close", { epoch, key }),
  copy: (text: string) => invoke<void>("copy_text", { text }),
  paste: () => invoke<string | null>("paste_text"),
};
