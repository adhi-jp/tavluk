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

  constructor(private epoch: number, private report: (error: DisplayText) => void) {}

  private send(layout: Layout | null, flush: boolean) {
    const request = this.writing.then(() => ipc.save(this.epoch, layout, flush));
    this.writing = request.then(() => {
      if (flush) this.lastError = undefined;
    }, error => {
      this.last = "";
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

  flush(layout?: Layout) {
    clearTimeout(this.timer);
    return this.send(layout ? JSON.parse(JSON.stringify(layout)) : null, true);
  }

  stop() { clearTimeout(this.timer); }
}
