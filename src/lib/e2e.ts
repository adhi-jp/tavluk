import type { Sessions } from "./sessions.svelte";
import type { Terminal } from "@xterm/xterm";
import type { Status } from "./ipc";

interface Snapshot {
  id: number;
  generation: number;
  state: Status;
  terminal: Terminal;
  bytes: number;
  exited: boolean;
}

declare global {
  interface Window {
    __tavluk?: { readonly sessions: Snapshot[] };
  }
}

export function expose(sessions: Sessions) {
  window.__tavluk = {
    get sessions() {
      return sessions.tabs.flatMap(tab => tab.display ? [{
        ...tab.key, state: tab.state, terminal: tab.display.terminal,
        bytes: tab.received, exited: tab.exited,
      }] : []);
    },
  };
}
