import { invoke } from "@tauri-apps/api/core";

export type Shell = "powershell" | "wsl";
export type Status = "unknown" | "shell" | "idle" | "done" | "error" | "working" | "blocked";
export type Key = Readonly<{ id: number; generation: number }>;
export type Size = { cols: number; rows: number };
export type Details = { state: Status; kind?: "permission" | "question" | "auth"; msg?: string };
export type Existing = Details & { key: Key; shell: Shell; modes: string; exited: boolean };
export type Total = { key: Key; bytes: number };

export const ipc = {
  attach: () => invoke<{ epoch: number; sessions: Existing[] }>("pty_attach"),
  start: (epoch: number, key: Key, shell: Shell, size: Size) =>
    invoke<void>("pty_start", { epoch, key, shell, ...size }),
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
