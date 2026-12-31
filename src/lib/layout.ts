import { ipc } from "./ipc";
import { entries, givenNames, initial, shellName, translateNames, type Layout } from "./model";
import type { Existing } from "./ipc";
import { isLocalizedText, textIdentity, type DisplayText, type Locale } from "./language";

export function restore(saved: Layout | null, sessions: Existing[], locale: Locale = "ja") {
  const layout = saved ?? initial(locale);
  // Older versions saved no mark. Only a Japanese default counts: an English name may have been typed.
  for (const [item, name] of givenNames(layout, "ja")) item.autoName ??= item.name === name;
  translateNames(layout, locale);
  // A renderer can disappear between native session creation and the layout update.
  const ids = new Set(entries(layout).map(t => t.id));
  for (const { key, shell } of sessions) {
    if (!ids.has(key.id)) {
      layout.groups[0]!.tabs.push({ id: key.id, shell, directory: "~", name: shellName(shell) });
      layout.active ??= key.id;
    }
  }
  return layout;
}

export class Saver {
  private last = "";
  private lastError?: string;
  private writing = Promise.resolve();
  private timer?: ReturnType<typeof setTimeout>;

  constructor(private epoch: number, private report: (error: DisplayText) => void, private live?: () => Layout) {}

  private send(layout: Layout | null, flush: boolean) {
    const request = this.writing.then(() => ipc.save(this.epoch, layout, flush));
    this.writing = request.then(changes => {
      if (changes?.length && this.live) {
        const layout = this.live();
        for (const change of changes) {
          const items = change.target === "group" ? layout.groups : entries(layout);
          const item = items.find(item => item.id === change.id);
          if (item && (item.icon ?? null) === change.before) {
            if (change.after === null) delete item.icon;
            else item.icon = change.after;
          }
        }
      }
      if (flush) this.lastError = undefined;
    }, error => {
      // A flush without a snapshot cannot invalidate the in-memory layout.
      if (layout) this.last = "";
      const message = isLocalizedText(error) ? error : String(error);
      const id = textIdentity(message);
      if (id !== this.lastError) this.report(message);
      this.lastError = id;
    });
    return request;
  }

  changed(layout: Layout) {
    const value = JSON.stringify(layout);
    if (value === this.last) return;
    this.last = value;
    void this.send(JSON.parse(value), false);
    clearTimeout(this.timer);
    this.timer = setTimeout(() => { void this.send(null, true); }, 300);
  }

  async syncForReview() {
    // A failed queued update clears last. Never approve against a stale copy
    // of the page, even if a later flush of the old store would succeed.
    await this.writing;
    if (!this.live || this.last !== JSON.stringify(this.live())) throw new Error();
    await this.send(null, false);
  }

  async flush(layout?: Layout) {
    clearTimeout(this.timer);
    await this.send(layout ? JSON.parse(JSON.stringify(layout)) : null, true);
  }

  stop() { clearTimeout(this.timer); }
}
