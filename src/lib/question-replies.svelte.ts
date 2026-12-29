import { SvelteMap } from "svelte/reactivity";

export type LiveQuestion = {
  id: string;
  tab: number;
  generation: number;
  agent: "claude" | "codex";
  conversation: string;
  question: string;
  options: { label: string; description: string }[];
  remaining_ms: number;
  state: "waiting" | "sending" | "unknown" | "confirmed" | "returned";
};

export type Draft = { type: "choice"; index: number } | { type: "text"; text: string };
export type QuestionAnswer = Draft | { type: "terminal" };
export type ReplyOutcome = "accepted" | "stale" | "invalid" | "unknown";
type Result = ReplyOutcome | "sending" | "queued" | "terminal" | "returned";
type Card = { question: LiveQuestion; deadline: number };

function hasDeliveryResult(result?: Result): result is "accepted" | "returned" {
  return result === "accepted" || result === "returned";
}

export function validReplyText(text: string) {
  return !!text.trim() && !/[\p{Cc}\p{Zl}\p{Zp}]/u.test(text) && Array.from(text).length <= 1000;
}

// A reply is one line, so Enter sends it. The Enter that ends an IME conversion only confirms the text.
export function submitsReply(event: Pick<KeyboardEvent, "key" | "isComposing" | "keyCode">) {
  return event.key === "Enter" && !event.isComposing && event.keyCode !== 229;
}

// Keep line breaks and tabs, and make other controls visible inside the isolated text.
export function questionText(text: string) {
  return text.replace(/[\p{Cc}\p{Bidi_Control}]/gu, character =>
    character === "\n" || character === "\r" || character === "\t" ? character :
      "\\u{" + character.codePointAt(0)!.toString(16) + "}");
}

function sameQuestion(a: LiveQuestion, b: LiveQuestion) {
  return a.id === b.id && a.tab === b.tab && a.generation === b.generation &&
    a.agent === b.agent && a.conversation === b.conversation;
}

export class QuestionReplies {
  private enabled?: boolean;
  private openWhenReady?: { id: string; explicit: boolean };
  private loadingSelection = false;
  private refreshing?: { again: boolean; done: Promise<void> };
  private list = $state.raw<Card[]>([]);
  private readonly drafts = new SvelteMap<string, Draft>();
  private readonly results = new SvelteMap<string, Result>();
  private now = $state(0);
  private id = $state<string>();
  private shown = $state.raw<Card>();
  private current = $derived(this.list.find(card => card.question.id === this.id));
  composing = $state<string>();
  visible = $state(false);
  loading = $state(false);
  failed = $state(false);
  pending = $derived(this.list.filter(({ question, deadline }) => {
    const result = this.results.get(question.id);
    return deadline > this.now && !hasDeliveryResult(result) && result !== "terminal" && result !== "stale";
  }));
  selectedPendingId = $derived(this.pending.some(card => card.question.id === this.id) ? this.id : undefined);
  question = $derived((this.current ?? this.shown)?.question);
  remaining = $derived(Math.max(0, Math.ceil(((this.current?.deadline ?? this.now) - this.now) / 1000)));
  state = $derived.by((): Exclude<Result, "queued"> | "loading" | "waiting" | undefined => {
    const result = this.id === undefined ? undefined : this.results.get(this.id);
    if (result === "queued" || result === "sending") return this.remaining ? "sending" : "unknown";
    if (result && result !== "invalid") return result;
    if (!this.shown && this.loading) return "loading";
    if (this.id === undefined || !this.shown && this.failed) return;
    if (!this.current || !this.remaining) return "stale";
    return result ?? "waiting";
  });
  draft = $derived(this.id === undefined ? undefined : this.drafts.get(this.id));
  editable = $derived(this.state === "waiting" || this.state === "invalid");
  canSend = $derived(this.editable && !this.loading && !this.failed && this.valid(this.draft));

  constructor(
    private readonly fetch: () => Promise<LiveQuestion[]>,
    private readonly reply: (id: string, answer: QuestionAnswer) => Promise<ReplyOutcome>,
    private readonly clock = () => performance.now(),
  ) {}

  configure(enabled: boolean) {
    if (this.enabled === enabled) return;
    this.enabled = enabled;
    const activation = this.openWhenReady;
    this.openWhenReady = undefined;
    if (enabled) {
      if (activation) return this.openFromNotification(activation.id, activation.explicit);
      return this.refresh();
    }
    this.refreshing = undefined;
    this.loading = this.failed = false;
    this.list = [];
    this.drafts.clear();
    this.close();
  }

  refresh() {
    if (!this.enabled) return;
    if (this.refreshing) {
      this.refreshing.again = true;
      return this.refreshing.done;
    }
    const task = { again: false, done: Promise.resolve() };
    this.refreshing = task;
    this.loading = true;
    task.done = this.load(task);
    return task.done;
  }

  private async load(task: { again: boolean }) {
    do {
      task.again = false;
      const started = this.clock();
      try {
        const list = await this.fetch();
        if (task !== this.refreshing) return;
        if (task.again) continue;
        this.failed = false;
        this.replace(list, started);
      } catch {
        if (task !== this.refreshing) return;
        if (task.again) continue;
        // A failed read cannot establish that an unsent draft is stale.
        this.failed = true;
      }
    } while (task.again);
    this.loading = false;
    this.refreshing = undefined;
  }

  private replace(list: LiveQuestion[], started: number) {
    const previous = this.list;
    this.list = list.flatMap(question => {
      const before = previous.find(card => card.question.id === question.id) ??
        (this.shown?.question.id === question.id ? this.shown : undefined);
      if (before && !sameQuestion(question, before.question)) {
        this.results.set(question.id, "stale");
        return [];
      }
      const deadline = Math.min(before?.deadline ?? Infinity, started + question.remaining_ms);
      const result = this.results.get(question.id);
      if (result !== "terminal" && result !== "stale" && !hasDeliveryResult(result)) {
        if (question.state === "confirmed" || question.state === "returned") {
          this.results.set(question.id, question.state === "confirmed" ? "accepted" : "returned");
          this.drafts.delete(question.id);
        } else if (question.state === "unknown") {
          this.results.set(question.id, "unknown");
        } else if (question.state === "sending" && (!result || result === "invalid")) {
          this.results.set(question.id, "queued");
        }
      }
      return [{ question, deadline }];
    });
    const live = this.list.map(card => card.question.id);
    for (const id of this.drafts.keys()) {
      if (!live.includes(id)) this.drafts.delete(id);
    }
    for (const [id, result] of this.results) {
      if (live.includes(id) || result === "sending") continue;
      if (id !== this.id) this.results.delete(id);
      else if (result === "queued") this.results.set(id, "unknown");
    }
    if (this.current) this.shown = this.current;
    else if (this.loadingSelection && this.id !== undefined && !this.results.has(this.id)) {
      this.results.set(this.id, "stale");
    }
    this.loadingSelection = false;
    this.expire();
  }

  expire() {
    this.now = this.clock();
    for (const { question, deadline } of this.list) {
      if (deadline <= this.now) {
        if (this.results.get(question.id) === "queued") this.results.set(question.id, "unknown");
        this.drafts.delete(question.id);
      } else if (question.state === "unknown") this.drafts.delete(question.id);
    }
  }

  open(id?: string) {
    if (!this.enabled) return;
    this.expire();
    this.loadingSelection = false;
    this.composing = undefined;
    this.visible = true;
    this.id = id ?? this.pending[0]?.question.id;
    this.shown = this.current;
  }

  openFromNotification(id: string, explicit = false) {
    if (this.enabled === undefined) {
      if (explicit || !this.openWhenReady?.explicit) this.openWhenReady = { id, explicit };
      return;
    }
    if (!this.enabled) return;
    this.expire();
    if (this.composing !== undefined && this.editable) return this.refresh();
    if (explicit) {
      if (!this.visible || this.id !== id) this.open(id);
      // A failed read cannot tell whether the clicked request is still live.
      this.loadingSelection = !this.shown && !this.results.has(id);
    } else if (!this.visible || (!this.editable && !this.loadingSelection)) {
      this.open(id);
    }
    return this.refresh();
  }

  close() {
    this.loadingSelection = false;
    this.composing = undefined;
    this.visible = false;
    this.id = undefined;
    this.shown = undefined;
  }

  compose(id: string, draft: Draft) {
    this.expire();
    if (!this.visible || this.id !== id || !this.editable) return;
    this.drafts.set(id, draft);
    if (this.results.get(id) === "invalid") this.results.delete(id);
  }

  private valid(answer?: QuestionAnswer) {
    if (!answer) return false;
    if (answer.type === "terminal") return true;
    if (answer.type === "text") return validReplyText(answer.text);
    return Number.isInteger(answer.index) && answer.index >= 0 &&
      answer.index < (this.current?.question.options.length ?? 0);
  }

  async send(id: string, terminal = false) {
    this.expire();
    if (!this.visible || this.id !== id || !this.editable || (!terminal && (this.loading || this.failed))) return;
    const answer = terminal ? { type: "terminal" } as const : this.draft;
    if (!answer || !this.valid(answer)) return;
    this.results.set(id, "sending");

    // A rejected IPC promise cannot tell whether the agent received the answer.
    let outcome: ReplyOutcome;
    try {
      outcome = await this.reply(id, answer);
    } catch {
      outcome = "unknown";
    }
    const result = this.results.get(id);
    if (hasDeliveryResult(result) || result === "stale") return result;
    if (result === "unknown" && !(terminal && outcome === "accepted")) {
      outcome = "unknown";
    }
    this.results.set(id, outcome === "accepted" ? (terminal ? "terminal" : "queued") : outcome);
    if (outcome !== "invalid") this.drafts.delete(id);
    void this.refresh();
    return outcome;
  }
}
