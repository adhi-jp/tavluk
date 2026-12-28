import { label } from "./attention";
import { ipc, type Details, type Status } from "./ipc";
import { messages, type Locale } from "./language";
import { isQuestion, noticeLimit } from "./notice-text";

export type Notice = {
  id: number; tab: number; name: string; label: string; text: string; time: number; unread: boolean; state: boolean;
  generated?: string;
  status?: Status;
  kind?: Details["kind"];
  heading?: "question";
};

export function noticeLabel(notice: Notice, locale: Locale) {
  if (notice.status) return label({ state: notice.status, kind: notice.kind }, locale);
  return notice.heading === "question" ? messages[locale].wait.question : notice.label;
}

export function unreviewedQuestion(notice: Notice) {
  return notice.unread && notice.heading === "question";
}

export class Notices {
  list = $state.raw<Notice[]>([]);
  unread = $derived(this.list.filter(n => n.unread).length);
  questions = $derived(this.list.filter(unreviewedQuestion));
  private saving = false;
  private epoch = 0;

  restore(epoch: number, list: Notice[] | null = null) {
    this.epoch = epoch;
    this.list = list ?? [];
  }

  add(entry: Omit<Notice, "id" | "time">) {
    const id = (this.list[0]?.id ?? 0) + 1;
    const added = { ...entry, id, time: Date.now() };
    this.list = [added, ...this.list.slice(0, noticeLimit - 1)];
    void this.save();
    return added;
  }

  read(tab?: number, questions = true) {
    this.markRead(n => (tab === undefined || n.tab === tab) && (questions || !isQuestion(n)));
  }

  reviewQuestion(id: number) {
    this.markRead(n => n.id === id && n.heading === "question");
  }

  private markRead(matches: (notice: Notice) => boolean) {
    let changed = false;
    const updated = this.list.map(n => {
      if (!n.unread || !matches(n)) return n;
      changed = true;
      return { ...n, unread: false };
    });
    if (changed) {
      this.list = updated;
      void this.save();
    }
  }

  generated(id: number, text: string) {
    this.list = this.list.map(n => n.id === id ? { ...n, generated: text } : n);
    void this.save();
  }

  has(tab: number) {
    return this.list.some(n => n.tab === tab && n.unread);
  }

  latestText(tab: number) {
    return this.list.find(n => n.tab === tab && !n.state && n.unread && n.text)?.text;
  }

  private async save() {
    if (this.saving) return;
    this.saving = true;
    let sent: Notice[];
    do {
      sent = this.list;
      try { await ipc.keepNotices(this.epoch, sent); }
      catch {}
    } while (this.list !== sent);
    this.saving = false;
  }
}
