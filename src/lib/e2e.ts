import type { Workspace } from "./workspace.svelte";
import type { Launch } from "./model";

function api(ws: Workspace) {
  return {
    get sessions() {
      return ws.tabs.flatMap(entry => {
        const tab = ws.sessions.get(entry.id);
        return tab?.display ? [{
          ...tab.key, state: tab.state, terminal: tab.display.terminal,
          bytes: tab.received, exited: tab.exited,
        }] : [];
      });
    },
    get active() { return ws.layout.active; },
    get groups() {
      return ws.layout.groups.map(group => ({
        ...group, tabs: group.tabs.map(entry => {
          const tab = ws.sessions.get(entry.id);
          return {
            ...entry, state: tab?.state ?? "stopped", kind: tab?.kind, msg: tab?.msg,
            label: tab?.label ?? "未起動", unread: !!tab?.unread, cwd: tab?.cwd,
            exited: !!tab?.exited, code: tab?.code, busy: !!tab?.busy,
          };
        }),
      }));
    },
    get tabs() { return this.groups.flatMap(g => g.tabs); },
    open: (launch: Launch) => ws.open(launch),
    repeat: () => ws.repeat(),
    activate: (id: number) => ws.activate(id),
    select: (id: number) => ws.select(id),
  };
}

declare global {
  interface Window { __tavluk?: ReturnType<typeof api> }
}

export function expose(ws: Workspace) {
  window.__tavluk = api(ws);
}
