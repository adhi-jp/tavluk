import type { Details, Status } from "./ipc";

const words = { unknown: "不明", shell: "シェル", idle: "待機", working: "作業中",
  blocked: "承認待ち", done: "完了", error: "エラー" };

export function label({ state, kind }: Details) {
  if (state === "blocked") {
    if (kind === "auth") return "認証待ち";
    if (kind === "question") return "質問";
  }
  return words[state];
}

export function transition(before: Status, state: Status, looking: boolean) {
  const changed = !looking && state !== before;
  const unread = changed && (state === "done" || state === "error");
  return { unread, notify: unread || (changed && state === "blocked") };
}

type Signal = { state: Status; unread: boolean };
export function priority(tab?: Signal) {
  if (tab?.state === "blocked") return 3;
  if (!tab?.unread) return 0;
  return tab.state === "error" ? 2 : tab.state === "done" ? 1 : 0;
}

export function next<T>(tabs: T[], current: T | undefined, signal: (t: T) => Signal | undefined) {
  const ranked = tabs.map(tab => ({ tab, rank: priority(signal(tab)) }))
    .filter(item => item.rank > 0)
    .sort((a, b) => b.rank - a.rank);
  const index = ranked.findIndex(item => item.tab === current);
  return (ranked[index + 1] ?? ranked[0])?.tab;
}

// A status query or an OSC report alone isn't printable output. Carry escape
// state between writes because a frame may end in the middle of the sequence.
export class Output {
  private mode: "text" | "escape" | "csi" | "string" | "end" = "text";

  printed(bytes: Uint8Array) {
    let visible = false;
    for (const b of bytes) {
      if (b === 27) {
        this.mode = this.mode === "string" ? "end" : "escape";
      } else if (b === 24 || b === 26 || b === 7 || this.mode === "end") {
        this.mode = "text";
      } else if (this.mode === "escape") {
        this.mode = b === 91 ? "csi" : [93, 80, 88, 94, 95].includes(b) ? "string" : "text";
      } else if (this.mode === "csi") {
        if (b >= 64 && b <= 126) this.mode = "text";
      } else if (this.mode === "text" && b > 32 && b !== 127) visible = true;
    }
    return visible;
  }
}
