import { SvelteSet } from "svelte/reactivity";
import { ipc, type LetterRow } from "./ipc";

type Party = { tab: number; name: string; agent: "claude" | "codex" };
export type Letter = {
  id: number; time: number; from: Party; to: Party; text: string; state: "unread" | "read" | "undelivered";
  priority?: "normal" | "important" | "urgent";
  answers?: number;
  arrives?: "now" | "after_turn" | "needs_user";
};
export type LetterSurface = "notices" | "pane";
export type LetterSide = "from" | "to";
type LetterPosition = { id: number; side: LetterSide; offset: number };
type Unlisten = () => void;
type Listen = (change: () => void) => Promise<Unlisten>;
type Subscription = { unlisten?: Unlisten };

function restoreBodies(rows: LetterRow[], known?: ReadonlyMap<number, string>) {
  const letters: Letter[] = [];
  for (const row of rows) {
    const text = row.text ?? known?.get(row.id);
    if (text === undefined) return;
    letters.push({ ...row, text });
  }
  return letters;
}

function release(unlisten: Unlisten) {
  void Promise.resolve().then(unlisten).catch(() => {});
}

export class Letters {
  on = $state(false);
  list = $state.raw<Letter[]>([]);
  selected = $state(false);
  error = $state<string>();
  loaded = $state(false);
  failed = $state(false);
  listenerFailed = $state(false);
  paneScroll = 0;
  private expanded = { notices: new SvelteSet<number>(), pane: new SvelteSet<number>() };
  private returnTo?: LetterPosition & { newest: number };
  private pending?: { again: boolean };
  private listen?: Listen;
  private subscription?: Subscription;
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

  unread(tab?: number) {
    return tab === undefined ? this.counts.total : this.counts.tabs.get(tab) ?? 0;
  }

  isExpanded(id: number, surface: LetterSurface = "notices") { return this.expanded[surface].has(id); }

  expand(id: number, open: boolean, surface: LetterSurface = "notices") {
    const expanded = this.expanded[surface];
    if (open) expanded.add(id);
    else expanded.delete(id);
  }

  parent(letter: Letter) {
    if (letter.answers !== undefined && letter.answers < letter.id) {
      return this.list.find(row => row.id === letter.answers);
    }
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
    this.expanded.notices.clear();
    this.returnTo = undefined;
  }

  change() {
    if (this.pending) this.pending.again = true;
    else void this.refresh();
  }

  listenForChanges(listen: Listen) {
    this.listen = listen;
    return this.subscribe(false);
  }

  private async subscribe(refresh: boolean) {
    if (!this.listen || this.subscription) return;
    const subscription: Subscription = {};
    this.subscription = subscription;
    try {
      const unlisten = await this.listen(() => {
        if (this.subscription === subscription && subscription.unlisten) this.change();
      });
      if (this.subscription !== subscription) {
        release(unlisten);
        return;
      }
      subscription.unlisten = unlisten;
      this.listenerFailed = false;
    } catch (error) {
      if (this.subscription !== subscription) return;
      this.subscription = undefined;
      this.listenerFailed = true;
      this.error = String(error);
    }
    // Load anything missed before the listener was ready.
    if (refresh) this.change();
  }

  retry() {
    if (this.listen && !this.subscription?.unlisten) void this.subscribe(true);
    else if (this.failed && !this.pending) void this.refresh();
  }

  stop() {
    const unlisten = this.subscription?.unlisten;
    this.subscription = undefined;
    this.listen = undefined;
    this.pending = undefined;
    if (unlisten) release(unlisten);
  }

  private fail(reason = "") {
    this.failed = true;
    this.error = reason;
  }

  async refresh() {
    const request = { again: false };
    this.pending = request;
    do {
      request.again = false;
      try {
        // Resolve omitted bodies against the snapshot advertised in this request.
        const known = new Map<number, string>(this.list.map(({ id, text }) => [id, text]));
        let reply = await ipc.letters([...known.keys()]);
        if (this.pending !== request) return;
        let list = restoreBodies(reply.list, known);
        if (!list) {
          reply = await ipc.letters([]);
          if (this.pending !== request) return;
          list = restoreBodies(reply.list);
          if (!list) {
            this.fail();
            continue;
          }
        }
        this.failed = false;
        this.loaded = true;
        this.on = reply.on;
        this.list = list;
        if (this.expanded.notices.size || this.expanded.pane.size) {
          const ids = new Set(list.map(letter => letter.id));
          for (const expanded of Object.values(this.expanded)) {
            for (const id of expanded) if (!ids.has(id)) expanded.delete(id);
          }
        }
      } catch (error) {
        if (this.pending !== request) return;
        this.fail(String(error));
      }
    } while (request.again);
    this.pending = undefined;
  }
}
