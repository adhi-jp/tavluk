import { ipc } from "./ipc";

type Party = { tab: number; name: string; agent: "claude" | "codex" };
export type Letter = {
  id: number; time: number; from: Party; to: Party; text: string; state: "unread" | "read" | "undelivered";
};

export class Letters {
  on = $state(false);
  list = $state.raw<Letter[]>([]);
  selected = $state(false);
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
      } catch (error) {
        if (this.pending !== request) return;
        this.report(error);
      }
    } while (request.again);
    this.pending = undefined;
  }
}
