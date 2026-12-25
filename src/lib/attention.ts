import type { Details, Status } from "./ipc";

const waits = { permission: "承認待ち", auth: "認証待ち", question: "質問" };
const words = { unknown: "不明", shell: "シェル", idle: "待機", working: "作業中",
  blocked: waits.permission, done: "完了", error: "エラー" };

export function label({ state, kind }: Details) {
  return state === "blocked" && kind ? waits[kind] : words[state];
}

// History keeps the first label even if the kind of a live wait changes.
export function matchesState(state: Status, title: string) {
  return state === "blocked" ? Object.values(waits).includes(title) : title === words[state];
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
