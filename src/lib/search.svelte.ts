import { tick } from "svelte";
import type { Terminal } from "@xterm/xterm";
import { Highlight } from "./highlight";
import type { Entry } from "./model";
import { cells, expression, readLines, relocate, type Matches, type Range, type Request } from "./search";
import type { Tab } from "./sessions.svelte";
import type { Workspace } from "./workspace.svelte";

export type Scope = "all" | "tab" | `group:${number}`;
// A tab can be started again under the same key, so a result keeps the tab itself.
export type Result = { tab: Tab; buffer: BufferType; lines: string[]; index: number; ranges: Range[] };
type BufferType = Terminal["buffer"]["active"]["type"];
type Found = { entry: Entry; total: number; results: Result[] };
type Outcome = "found" | "searchTooSlow" | "searchFailed" | { wrongPattern: string };
type Input = Pick<Search, "query" | "matchCase" | "wholeWord" | "regex" | "scope">;

export class Search {
  query = $state("");
  matchCase = $state(false);
  wholeWord = $state(false);
  regex = $state(false);
  scope = $state<Scope>("all");
  // From a change until its results are there.
  busy = $state(false);
  outcome = $state.raw<Outcome>();
  found = $state.raw<Found[]>([]);
  fullScreen = $state(false);
  lineGone = $state(false);
  current = $state.raw<Result>();
  private opened = false;
  private selected: number | null = null;
  private serial = 0;
  private timer?: ReturnType<typeof setTimeout>;
  private worker?: Worker;
  private matching = false;
  private waiting: (() => void)[] = [];
  private jumps = 0;
  private highlight?: Highlight;

  constructor(private readonly ws: Workspace) {}

  open() {
    this.opened = true;
    this.scope = "all";
    this.again();
  }

  close() {
    this.opened = false;
    this.lineGone = false;
    this.end();
    this.endWorker();
    this.finish();
  }

  set(change: Partial<Input>) {
    Object.assign(this, change);
    this.again();
  }

  selectionChanged() {
    if (this.scope === "tab" && this.selected !== this.ws.layout.active) this.again();
  }

  again() {
    if (!this.opened) return;
    this.end();
    this.lineGone = false;
    this.selected = this.ws.layout.active;
    if (!this.query) return this.finish();
    this.busy = true;
    this.timer = setTimeout(() => void this.run(), 150);
  }

  private end() {
    this.serial++;
    clearTimeout(this.timer);
    if (this.matching) this.endWorker();
  }

  private endWorker() {
    this.matching = false;
    this.worker?.terminate();
    this.worker = undefined;
  }

  private finish(outcome?: Outcome, found: Found[] = [], fullScreen = false) {
    this.jumps++;
    this.highlight?.dispose();
    this.highlight = undefined;
    this.busy = false;
    this.outcome = outcome;
    this.found = found;
    this.fullScreen = fullScreen;
    this.current = undefined;
    for (const done of this.waiting.splice(0)) done();
  }

  private isOpen(tab: Tab) {
    return this.ws.sessions.tabs.includes(tab);
  }

  private searched() {
    const { layout, tabs, sessions } = this.ws;
    const entries = this.scope === "all" ? tabs : this.scope === "tab" ? tabs.filter(t => t.id === layout.active)
      : layout.groups.find(g => this.scope === `group:${g.id}`)?.tabs ?? [];
    return entries.flatMap(entry => {
      const tab = sessions.get(entry.id);
      return tab?.display ? [{ entry, tab, terminal: tab.display.terminal }] : [];
    });
  }

  private async run() {
    const { serial } = this;
    const pattern = expression(this.query, this);
    if (typeof pattern === "string") return this.finish({ wrongPattern: pattern });
    const read: { entry: Entry; tab: Tab; buffer: BufferType; lines: string[] }[] = [];
    for (const { entry, tab, terminal } of this.searched()) {
      if (read.length) await new Promise(resolve => setTimeout(resolve));
      if (serial !== this.serial) return;
      if (!this.isOpen(tab)) continue;
      read.push({ entry, tab, buffer: terminal.buffer.active.type, lines: readLines(terminal).texts });
    }
    const fullScreen = read.some(({ buffer }) => buffer === "alternate");
    const worker = this.worker ??= new Worker(new URL("./search-worker.ts", import.meta.url), { type: "module" });
    this.matching = true;
    // A message can already be on its way when its worker is ended.
    worker.onmessage = ({ data }: MessageEvent<Matches[]>) => {
      if (serial !== this.serial) return;
      clearTimeout(this.timer);
      this.matching = false;
      // Keep the worker, but release snapshots of tabs without results.
      worker.onmessage = null;
      worker.onerror = null;
      this.finish("found", read.flatMap(({ entry, tab, buffer, lines }, i) => {
        const { total, newest } = data[i]!;
        return total && this.isOpen(tab) ? [{ entry, total, results: newest.map(hit => ({ tab, buffer, lines, ...hit })) }] : [];
      }), fullScreen);
    };
    const fail = (outcome: Outcome) => {
      if (serial !== this.serial) return;
      this.end();
      this.finish(outcome, [], fullScreen);
    };
    worker.onerror = () => fail("searchFailed");
    this.timer = setTimeout(() => fail("searchTooSlow"), 3000);
    worker.postMessage({
      tabs: read.map(({ lines }) => lines), source: pattern.source, flags: pattern.flags,
      limit: Math.floor(2000 / read.length),
    } satisfies Request);
  }

  async waitForResults() {
    if (!this.busy) return true;
    const { serial } = this;
    await new Promise<void>(resolve => this.waiting.push(resolve));
    // The key belonged to that search, and the user can have moved on.
    return serial === this.serial && document.activeElement?.id === "search-text";
  }

  async step(direction: 1 | -1) {
    if (this.busy && !await this.waitForResults()) return;
    const all = this.found.flatMap(({ results }) => results);
    if (!all.length) return;
    const from = this.current ? all.indexOf(this.current) : direction > 0 ? -1 : 0;
    await this.jump(all[(from + direction + all.length) % all.length]!);
  }

  async jump(result: Result) {
    const jump = ++this.jumps;
    this.highlight?.dispose();
    this.highlight = undefined;
    this.lineGone = false;
    this.current = result;
    const { tab } = result;
    if (this.isOpen(tab)) {
      this.ws.selectResult(tab.key.id);
      // The tab gets its width when the page shows it.
      await tick();
      if (jump !== this.jumps || !this.isOpen(tab)) return;
      const { terminal } = tab.display!;
      const highlight = new Highlight(terminal, () => {
        if (terminal.buffer.active.type !== result.buffer) return [];
        const { texts, rows } = readLines(terminal);
        const index = relocate(texts, result.lines, result.index);
        return index === undefined ? [] : cells(terminal, rows[index]!, ...result.ranges[0]!);
      });
      if (highlight.show()) {
        this.highlight = highlight;
        return;
      }
      highlight.dispose();
    }
    this.again();
    this.lineGone = true;
  }
}
