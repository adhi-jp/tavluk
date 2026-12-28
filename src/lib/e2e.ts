import type { Workspace } from "./workspace.svelte";
import type { Launch } from "./model";
import { findLinks, linksOnLine } from "./links";
import { noticeLabel } from "./notices.svelte";
import { gitReason, upstream } from "./git.svelte";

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
    get font() { return ws.font; },
    get notices() {
      return ws.notices.list.map(n => ({ id: n.id, tab: n.tab, label: noticeLabel(n, ws.locale), text: n.text, unread: n.unread }));
    },
    get letters() { return structuredClone(ws.letters.list); },
    get groups() {
      return ws.layout.groups.map(group => ({
        ...group, tabs: group.tabs.map(entry => {
          const tab = ws.sessions.get(entry.id);
          return {
            ...entry, state: entry.kind ?? tab?.state ?? "stopped", kind: entry.kind ?? tab?.kind, msg: tab?.msg,
            label: entry.kind ? String(ws.notices.unread) : tab?.label ?? ws.words.notStarted,
            unread: !!tab?.unread || ws.notices.has(entry.id), cwd: tab?.cwd, stale: tab?.stale,
            git: tab?.git.repo, gitError: gitReason(tab?.git.reason, ws.locale),
            upstream: tab?.git.repo && upstream(tab.git.repo, ws.locale),
            gitLine: document.querySelector("#tab-" + entry.id + " .directory")?.textContent,
            linkTarget: tab?.target,
            exited: !!tab?.exited, code: tab?.code, busy: !!tab?.busy,
          };
        }),
      }));
    },
    get tabs() { return this.groups.flatMap(g => g.tabs); },
    get preview() {
      return ws.picture ? {
        ...ws.picture, pinned: ws.previews.fixed, width: ws.layout.previewWidth,
        loaded: !!document.querySelector<HTMLImageElement>("#side .canvas img")?.naturalWidth,
      } : null;
    },
    findLinks,
    links(id: number, row: number) {
      const tab = ws.sessions.get(id);
      const terminal = tab?.display?.terminal;
      if (!terminal) return [];
      return linksOnLine(terminal, row).map(link => ({
        ...link, directory: tab?.history?.at(link.range.start.y).directory,
      }));
    },
    open: async (launch: Launch) => ws.open(launch, await ws.checkPlace(launch), ws.current),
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
