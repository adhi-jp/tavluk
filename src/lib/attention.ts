import type { Details, Status } from "./ipc";
import type { Entry } from "./model";

import { messages, type Locale } from "./language";

export function label({ state, kind }: Details, locale: Locale = "ja") {
  const words = messages[locale];
  return state === "blocked" && kind ? words.wait[kind] : words.state[state];
}

export function notifies(before: Status, state: Status, looking: boolean) {
  return !looking && state !== before && (state === "done" || state === "error" || state === "blocked");
}

type Signal = { state: Status; stateNotice?: number | "pending"; exited?: boolean };
export function priority(tab?: Signal) {
  if (tab?.state === "blocked") return tab.exited ? 0 : 3;
  if (tab?.stateNotice === undefined) return 0;
  return tab.state === "error" ? 2 : tab.state === "done" ? 1 : 0;
}

export function next<T>(tabs: T[], current: T | undefined, signal: (t: T) => Signal | undefined,
                        visited: (t: T) => boolean) {
  const ranked = tabs.filter(tab => tab !== current).map(tab => ({ tab, rank: priority(signal(tab)) }))
    .filter(item => item.rank > 0)
    .sort((a, b) => b.rank - a.rank);
  return (ranked.find(item => !visited(item.tab)) ?? ranked[0])?.tab;
}

const groupStates = ["working", "blocked", "auth", "question", "done", "error",
  "idle", "shell", "unknown", "exited", "stopped"] as const;
type GroupState = typeof groupStates[number];
type TabStatus = Details & { exited: boolean };

export function tabStatus(tab?: TabStatus): GroupState {
  if (!tab) return "stopped";
  if (tab.exited) return "exited";
  if (tab.state === "blocked" && (tab.kind === "auth" || tab.kind === "question")) return tab.kind;
  return tab.state;
}

export function groupStatus(tabs: Entry[], find: (id: number) => TabStatus | undefined) {
  const counts = new Map<GroupState, number>();
  for (const tab of tabs) {
    if (tab.kind === "notices") continue;
    const state = tabStatus(find(tab.id));
    counts.set(state, (counts.get(state) ?? 0) + 1);
  }
  return groupStates.flatMap(state => {
    const count = counts.get(state);
    return count ? [{ state, count }] : [];
  });
}

export function groupStatusLabel(state: GroupState, locale: Locale) {
  const words = messages[locale];
  switch (state) {
    case "stopped": return words.notStarted;
    case "exited": return words.exited(0);
    case "auth": case "question": return words.wait[state];
    default: return words.state[state];
  }
}

// A status query or an OSC report alone isn't printable output. Carry escape
// state between writes because a frame may end in the middle of the sequence.
export class Output {
  private mode: "text" | "escape" | "csi" | "string" | "end" = "text";

  printed(bytes: Uint8Array) {
    let visible = false;
    for (let i = 0; i < bytes.length; i++) {
      const b = bytes[i]!;
      if (b === 27) {
        this.mode = this.mode === "string" ? "end" : "escape";
      } else if (b === 24 || b === 26 || b === 7 || this.mode === "end") {
        this.mode = "text";
      } else if (this.mode === "escape") {
        this.mode = b === 91 ? "csi" : [93, 80, 88, 94, 95].includes(b) ? "string" : "text";
      } else if (this.mode === "csi") {
        if (b >= 64 && b <= 126) this.mode = "text";
      } else if (this.mode === "text" && b > 32 && b !== 127) {
        visible = true;
        // Only ESC can leave text mode. Skip long runs, but keep parsing
        // control sequences so the next frame starts in the right mode.
        if (i + 8 >= bytes.length || bytes[i + 1] === 27) continue;
        i = bytes.indexOf(27, i + 1);
        if (i < 0) break;
        this.mode = "escape";
      }
    }
    return visible;
  }
}
