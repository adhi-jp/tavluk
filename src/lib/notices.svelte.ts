import { label } from "./attention";
import { ipc, type Details, type QuestionNotice, type Status } from "./ipc";
import { messages, type Locale } from "./language";
import { isPrompt, isQuestion, noticeLimit } from "./notice-text";
import { questionText } from "./question-replies.svelte";
import type { SoundKind } from "./settings";

export type Notice = {
  id: number; tab: number; name: string; label: string; text: string; time: number; unread: boolean; state: boolean;
  generated?: string;
  status?: Status;
  kind?: Details["kind"];
  heading?: "question";
  request?: string;
  generation?: number;
};

export function noticeLabel(notice: Notice, locale: Locale) {
  if (notice.status) return label({ state: notice.status, kind: notice.kind }, locale);
  if (notice.heading !== "question") return notice.label;
  return notice.request ? messages[locale].replyCardQuestion : messages[locale].wait.question;
}

export function unreviewedQuestion(notice: Notice) {
  return notice.unread && notice.heading === "question";
}

export function noticeKind(notice: Notice): SoundKind {
  if (isQuestion(notice)) return "question";
  if (notice.status === "blocked" || notice.status === "error" || notice.status === "done") return notice.status;
  return "message";
}

type Card = { entry: Notice; kind: SoundKind; text: string };
type CardExpiry = { timer: ReturnType<typeof setTimeout>; hasFocus?: () => boolean };
type TurnStart = { through: number; end?: { id: number; through: number } };
const timed = (kind: SoundKind) => kind === "done" || kind === "message";

export class Notices {
  list = $state.raw<Notice[]>([]);
  unread = $derived(this.list.filter(n => n.unread).length);
  questions = $derived(this.list.filter(unreviewedQuestion));
  cards = $state.raw<Card[]>([]);
  private expiry = new Map<number, CardExpiry>();
  private saving?: { through: number; done: Promise<boolean> };
  private turnStarts = new Map<number, TurnStart>();
  private restoredThrough = 0;
  private stored = 0;
  private lastId = 0;
  private epoch = 0;
  questionThrough = 0;

  restore(epoch: number, list: Notice[] | null = null, questionThrough = 0, lastToastId = 0) {
    this.clearCards();
    this.epoch = epoch;
    this.questionThrough = questionThrough;
    this.turnStarts.clear();
    this.list = list ?? [];
    this.stored = this.list[0]?.id ?? 0;
    this.lastId = Math.max(this.stored, lastToastId);
    // The snapshot retains history but cannot identify the current turn.
    this.restoredThrough = this.lastId;
  }

  addQuestion(question: QuestionNotice, name: string) {
    if (question.sequence <= this.questionThrough) return;
    // add can start a save immediately. Never acknowledge the rest of a batch
    // until those rows have also been added, even when older rows are evicted.
    this.questionThrough = question.sequence;
    this.add({
      tab: question.tab, generation: question.generation, request: question.id, name,
      heading: "question", label: "", text: questionText(question.text), state: false, unread: true,
    }, question.time);
  }

  add(entry: Omit<Notice, "id" | "time">, time = Date.now()) {
    const id = ++this.lastId;
    const added = { ...entry, id, time };
    if (this.list.length === noticeLimit) this.dismissCard(this.list.at(-1)!.id);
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
      this.dismissCard(n.id);
      changed = true;
      return { ...n, unread: false };
    });
    if (changed) {
      this.list = updated;
      void this.save();
    }
  }

  showCard(entry: Notice) {
    const { id } = entry;
    if (!this.list.some(n => n.id === id && n.unread) || this.cards.some(card => card.entry.id === id)) return;
    const kind = noticeKind(entry);
    const card = { entry, kind, text: entry.text || this.latestText(entry) || "" };
    const transient = timed(kind);
    if (transient) {
      const first = this.cards.findIndex(other => timed(other.kind));
      const at = first === -1 ? this.cards.length : first;
      this.cards = [...this.cards.slice(0, at), card, ...this.cards.slice(at)];
      this.resetExpiry(id);
    } else this.cards = [card, ...this.cards];
    return kind;
  }

  hasUrgentCard(tab: number) {
    return this.cards.some(({ entry }) => entry.tab === tab && (entry.status === "blocked" || entry.status === "error"));
  }

  keepCard(id: number, hasFocus: () => boolean) {
    const expiry = this.expiry.get(id);
    if (expiry) expiry.hasFocus = hasFocus;
  }

  releaseCard(id: number) {
    if (this.expiry.has(id)) this.resetExpiry(id);
  }

  private resetExpiry(id: number) {
    const previous = this.expiry.get(id);
    clearTimeout(previous?.timer);
    const timer = setTimeout(() => {
      if (this.expiry.get(id)?.hasFocus?.()) this.resetExpiry(id);
      else this.dismissCard(id);
    }, 6000);
    this.expiry.set(id, { timer, hasFocus: previous?.hasFocus });
  }

  dismissCard(id: number) {
    clearTimeout(this.expiry.get(id)?.timer);
    this.expiry.delete(id);
    if (this.cards.some(card => card.entry.id === id)) this.cards = this.cards.filter(card => card.entry.id !== id);
  }

  withdrawCards(tab: number, live?: Details) {
    for (const { entry } of this.cards) {
      if (entry.tab !== tab || (entry.status !== "blocked" && entry.status !== "error")) continue;
      if (entry.status !== live?.state || (entry.status === "blocked" && entry.kind !== live.kind)) {
        this.dismissCard(entry.id);
      }
    }
  }

  startTurn(tab: number, endId?: number) {
    const through = this.lastId;
    if (endId === undefined) this.turnStarts.set(tab, { through });
    else {
      // A card for the end of this turn can still use its own turn's text.
      const prior = this.turnStarts.get(tab)?.through ?? this.restoredThrough;
      this.turnStarts.set(tab, { through, end: { id: endId, through: prior } });
    }
  }

  closeTab(tab: number) {
    this.turnStarts.delete(tab);
    this.withdrawCards(tab);
    this.read(tab, false);
  }

  clearCards() {
    for (const { timer } of this.expiry.values()) clearTimeout(timer);
    this.expiry.clear();
    this.cards = [];
  }

  generated(id: number, text: string) {
    this.list = this.list.map(n => n.id === id ? { ...n, generated: text } : n);
    void this.save();
  }

  has(tab: number) {
    return this.list.some(n => n.tab === tab && n.unread);
  }

  // Reply cards have their own Windows notification and never replace a tab's.
  latestTabNotice(tab: number) {
    return this.list.find(n => n.tab === tab && !n.request);
  }

  inCurrentTurn(entry: Notice) {
    return entry.id > (this.turnStarts.get(entry.tab)?.through ?? this.restoredThrough);
  }

  latestText(entry: Notice) {
    if (!entry.state || entry.generation === undefined || entry.request !== undefined) return;
    const start = this.turnStarts.get(entry.tab);
    const through = start?.end?.id === entry.id ? start.end.through : start?.through ?? this.restoredThrough;
    for (const previous of this.list) {
      if (previous.id <= through) break;
      if (previous.id >= entry.id || previous.tab !== entry.tab || previous.generation !== entry.generation) continue;
      if (previous.status === "done" || previous.status === "error") break;
      if (previous.state || previous.request !== undefined || !previous.unread || !previous.text) continue;
      if (previous.heading === "question") {
        return entry.status === "blocked" && entry.kind === "question" ? previous.text : undefined;
      }
      if (isPrompt(previous.text) && (entry.status !== "blocked" || entry.kind !== "permission")) return;
      return previous.text;
    }
  }

  // A save already in flight may predate this row. Wait only for the first
  // snapshot that covers it, even while later events keep arriving.
  async recorded(entry: Notice) {
    const epoch = this.epoch;
    while (this.saving && epoch === this.epoch && this.stored < entry.id) {
      const { through, done } = this.saving;
      const saved = await done;
      if (through >= entry.id) return saved && epoch === this.epoch;
    }
    return epoch === this.epoch && this.stored >= entry.id;
  }

  private save() {
    if (this.saving) return;
    const sent = this.list;
    const questionThrough = this.questionThrough;
    const through = sent[0]?.id ?? 0;
    const epoch = this.epoch;
    const finish = (saved: boolean) => {
      if (saved && epoch === this.epoch) this.stored = through;
      this.saving = undefined;
      if (this.list !== sent) this.save();
      return saved;
    };
    const question = sent.some(n => n.id > this.stored && n.heading === "question");
    const done = ipc.keepNotices(epoch, sent, questionThrough).then(() => finish(true), () => {
      if (!question || epoch !== this.epoch) return finish(false);
      return ipc.keepNotices(epoch, sent, questionThrough).then(() => finish(true), () => finish(false));
    });
    this.saving = { through, done };
  }
}
