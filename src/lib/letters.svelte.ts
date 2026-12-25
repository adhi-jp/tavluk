import { SvelteSet } from "svelte/reactivity";
import { ipc } from "./ipc";

type Party = { tab: number; name: string; agent: "claude" | "codex" };
export type Letter = {
  id: number; time: number; from: Party; to: Party; text: string; state: "unread" | "read" | "undelivered";
};
export type LetterSide = "from" | "to";
type LetterPosition = { id: number; side: LetterSide; offset: number };

export class Letters {
  on = $state(false);
  list = $state.raw<Letter[]>([]);
  selected = $state(false);
  private expanded = new SvelteSet<number>();
  private returnTo?: LetterPosition & { newest: number };
  private pending?: { again: boolean };
  private counts = $derived.by(() => {
    const tabs = new Map<number, number>();
    let total = 0;
    for (const { to, state } of this.list) {
      if (state !== "unread") continue;
      tabs.set(to.tab, (tabs.get(to.tab) ?? 0) + 1);
      total++;
    }
    return { tabs, total };
  });

  constructor(private report: (error: unknown) => void) {}

  unread(tab?: number) {
    return tab === undefined ? this.counts.total : this.counts.tabs.get(tab) ?? 0;
  }

  isExpanded(id: number) { return this.expanded.has(id); }

  expand(id: number, open: boolean) {
    if (open) this.expanded.add(id);
    else this.expanded.delete(id);
  }

  rememberReturn(position: LetterPosition) {
    this.returnTo = { ...position, newest: this.list[0]?.id ?? 0 };
  }

  takeReturn() {
    const position = this.returnTo;
    this.returnTo = undefined;
    if (!position) return;
    const hasNewLetters = (this.list[0]?.id ?? 0) > position.newest;
    return { position, restore: !hasNewLetters && this.list.some(letter => letter.id === position.id) };
  }

  resetView() {
    this.selected = false;
    this.expanded.clear();
    this.returnTo = undefined;
  }

  change() {
    if (this.pending) this.pending.again = true;
    else void this.refresh();
  }

  async refresh() {
    const request = { again: false };
    this.pending = request;
    do {
      request.again = false;
      try {
        const { on, list } = await ipc.letters();
        if (this.pending !== request) return;
        this.on = on;
        this.list = list;
        if (this.expanded.size) {
          const ids = new Set(list.map(letter => letter.id));
          for (const id of this.expanded) if (!ids.has(id)) this.expanded.delete(id);
        }
      } catch (error) {
        if (this.pending !== request) return;
        this.report(error);
      }
    } while (request.again);
    this.pending = undefined;
  }
}
