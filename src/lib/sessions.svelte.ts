import { tick } from "svelte";
import { ipc, type Checked, type Details, type Existing, type Key, type Location, type Shell, type Size, type Status } from "./ipc";
import { Display } from "./terminal";
import { InputQueue } from "./input";
import { Stream, type Receiver, type SessionEvent } from "./stream";

import { label, notifies, Output } from "./attention";
import { blocked, isPrompt, isQuestion, noticeLimit, tidy, untitled } from "./notice-text";
import type { Entry } from "./model";
import { Git } from "./git.svelte";
import { DirectoryHistory, reported } from "./directory";
import { bindLinks, linkAction, type LinkHint, type RepositoryLink } from "./links";
import { messages, type DisplayText, type Locale } from "./language";
import type { Profiling } from "./profiling.svelte";
import type { Font, Settings } from "./settings";
import { createKeymap, keyName, type Keymap } from "./keys";

const standardKeys = createKeymap({});
const noticePairMs = 300;

export type NoticeReceipt = { sequence: number; allowed: boolean };

export type Notification = {
  state: boolean; label: string; text?: string; agentText?: string; answer?: string;
  seen?: boolean; dismissed?: boolean; focused?: boolean; receipt?: NoticeReceipt;
  status?: Status; kind?: Details["kind"]; heading?: "question";
};

function permissionWait(state: Status | undefined, kind: Details["kind"]) {
  return state === "blocked" && (kind === undefined || kind === "permission");
}

function canBecomeQuestion(state: Status | undefined, kind: Details["kind"]) {
  return state === "blocked" && kind !== "question";
}

function canPair(message: Pick<Notification, "heading" | "text">, status: Status | undefined, kind: Details["kind"]) {
  if (message.heading === "question") return status === "blocked" && kind === "question";
  return !message.text || !isPrompt(message.text) || permissionWait(status, kind);
}

export interface Actions {
  readonly profiling?: Profiling;
  readonly settings?: Settings;
  follow(tab: Tab, location: Location, candidates: string[], osc: boolean, preview?: RepositoryLink): void;
  chooseImage(): void;
  focused: boolean;
  readonly noticeReceipt?: NoticeReceipt;
  readonly locale?: Locale;
  readonly keymap: Keymap;
  looking(id: number): boolean;
  notify(tab: Tab, notice: Notification): void;
  dismissQuestion(key: Key): void;
  askPaste(tab: Tab, text: string, runs: boolean): Promise<boolean>;
  stateChanged(tab: Tab): void;
  commandStarted(id: number): void;
  failed(tab: Tab, error: unknown, droppedInput: boolean): void;
}

export class Tab implements Receiver {
  state = $state<Status>("unknown");
  kind = $state<Details["kind"]>();
  msg = $state<string>();
  exited = $state(false);
  code = $state(0);
  outputUnread = $state(false);
  stateNotice = $state<number | "pending">();
  unread = $derived(this.outputUnread || this.stateNotice !== undefined);
  readonly git: Git;
  get cwd() { return this.git.directory.directory; }
  get repeatDirectory() { return this.inherited ?? this.cwd; }
  history?: DirectoryHistory;
  target = $state("");
  private linkHint = $state<LinkHint>();
  targetHint = $derived.by(() => {
    const hint = this.linkHint && this.words[this.linkHint];
    if (typeof hint !== "function") return hint ?? "";
    const settings = this.actions?.settings;
    if (settings && this.target) {
      const preview = this.linkHint?.startsWith("commit") ? "commit" : this.linkHint?.startsWith("file") ? "text" : undefined;
      const { rule, kind } = linkAction(settings, this.target, preview);
      if (rule[0] === "none") return this.words.linkDisabled;
      if (rule[0] !== "tavluk" && !(kind === "web" && rule[0] === "windows") &&
          !this.linkHint?.endsWith("SelectionHint")) {
        return rule[0] === "windows" ? this.words.linkSystemHint : this.words.linkAppHint;
      }
    }
    return hint(this.keymap.keys.copy[0]);
  });
  private unbindLinks?: () => void;
  running = $state<boolean>();
  stale = $state(true);
  private commandWarning = $state<"previousCommandUnknown" | "commandNotRun">();
  private communicationError = $state<string>();
  warning = $derived(this.commandWarning ? this.words[this.commandWarning] : "");
  error = $derived(this.communicationError === undefined ? "" : this.words.terminalCommunicationFailed + " " + this.communicationError);
  get locale() { return this.actions?.locale ?? "ja"; }
  get words() { return messages[this.locale]; }
  get keymap() { return this.actions?.keymap ?? standardKeys; }
  label = $derived(this.exited ? this.words.exited(this.code) : label(this, this.locale));
  busy = $derived(!this.exited && (this.running !== false || this.state === "working" ||
    this.state === "blocked" || this.state === "idle"));
  display?: Display;
  received = 0;
  readonly input: InputQueue;
  readonly restored: boolean;
  private readonly modes: string;
  started = false;
  private closing = false;
  private opening?: Promise<string | null>;
  shell = $state<Shell>()!;
  private resizing = Promise.resolve();
  private pending?: string;
  private deadline?: number;
  private timer?: ReturnType<typeof setTimeout>;
  private output = new Output();
  private answer?: { text: string; receipt?: NoticeReceipt };
  private waiting?: { notice: Notification; pairOnly: boolean; timer: ReturnType<typeof setTimeout>; questions: Notification[] };
  private watchedWait?: { focused: true; receipt?: NoticeReceipt; until: number };

  constructor(private readonly epoch: number, readonly key: Key, shell: Shell, old?: Existing,
              private readonly entry?: Entry, private readonly actions?: Actions,
              private readonly checked?: Checked, private readonly previousClose?: Promise<void>,
              private inherited?: string) {
    // The layout can keep "wsl" while this session stays in its original distribution.
    this.shell = old?.distro ? `wsl:${old.distro}` : checked?.shell ?? shell;
    this.restored = !!old;
    this.modes = old?.modes ?? "";
    const last = reported(this.shell, old?.cwd ?? "");
    this.stale = !last;
    this.git = new Git(epoch, key, last ?? { directory: entry?.directory ?? "~" });
    this.input = new InputQueue(epoch, key, ipc.input, this.report, this.restored);
    if (old) {
      this.started = true;
      this.state = old.state;
      this.kind = old.kind;
      this.msg = old.msg;
      this.exited = old.exited;
      this.code = old.code ?? 0;
      this.running = old.running;
      if (entry?.command && old.running === undefined) {
        this.commandWarning = "previousCommandUnknown";
      }
      if (this.exited) this.input.stop();
    } else if (entry?.command) {
      this.pending = entry.command;
      this.input.waitForPrompt();
    }
  }

  private report = (error: unknown) => {
    if (!this.closing && !this.exited) this.communicationError = String(error);
  };

  dismissWarning() { this.commandWarning = undefined; }
  dismissError() { this.communicationError = undefined; }

  private completePrompt(found: boolean) {
    if (!this.pending) return;
    clearTimeout(this.timer);
    if (!found) this.commandWarning = "commandNotRun";
    this.input.release(found ? this.pending : undefined);
    this.pending = undefined;
  }

  mount(host: HTMLElement, font?: Font) {
    // The last screen and its links still support copying after the shell exits.
    const reportCopy = (error: unknown) => {
      if (!this.closing) this.communicationError = String(error);
    };
    const screen = new Display(host, this.input, size => this.resize(size), reportCopy,
      async (text, runs) => !this.closing && !this.exited && !!await this.actions?.askPaste(this, text, runs),
      () => this.keymap, font);
    this.display = screen;
    // Codex opens a standard question without reporting when the user answers it.
    // Observe the key xterm forwards, leaving history and live waits alone.
    screen.terminal.onKey(({ domEvent }) => {
      if (domEvent.repeat || keyName(domEvent) !== "Shift+Left" || this.closing || this.exited ||
          !this.actions?.looking(this.key.id) || (this.state === "blocked" && this.kind === "question")) return;
      const pending = this.waiting?.questions.at(-1) ?? this.waiting?.notice;
      if (pending?.heading === "question") pending.dismissed = true;
      else this.actions.dismissQuestion(this.key);
    });
    const trackDirectory = () => {
      this.history = new DirectoryHistory(screen.terminal, this.shell, this.git.directory);
    };
    if (this.restored) trackDirectory();
    this.unbindLinks = bindLinks(screen.terminal, (text, hint) => {
      this.target = text;
      this.linkHint = hint;
    }, (candidates, row, osc, preview) => {
      if (!this.closing) this.actions?.follow(this, this.git.location(this.history?.at(row)), candidates, osc, preview);
    }, reportCopy, () => this.keymap, {
      available: () => !this.closing && !this.exited && this.state !== "shell" && this.state !== "unknown" &&
        !!this.actions?.looking(this.key.id),
      at: (x, y) => !!screen.images.extractTileAtBufferCell(x, y),
      choose: () => this.actions?.chooseImage(),
    }, () => this.actions?.settings?.link_extensions);
    if (this.modes) screen.terminal.write(this.modes);
    const { cols, rows } = screen.terminal;
    if (!this.restored) {
      const profile = { shell: this.shell, directory: this.entry?.directory ?? "~" };
      const start = async () => {
        if (this.previousClose) {
          await this.previousClose;
          if (this.closing) return;
        }
        if (!this.checked || this.checked.undecided) profile.directory = await ipc.validate(profile, this.inherited);
        this.inherited = undefined;
        if (this.closing) return;
        if (this.entry) this.entry.directory = profile.directory;
        this.git.change({ directory: profile.directory });
        trackDirectory();
        this.opening = ipc.start(this.epoch, this.key, profile, { cols, rows });
        const distro = await this.opening;
        if (distro) this.shell = `wsl:${distro}`;
        this.started = true;
        this.input.start();
        if (!this.closing && !this.exited) this.git.start();
        if (this.pending && !this.closing && !this.exited) {
          this.deadline = performance.now() + 5000;
          this.timer = setTimeout(() => this.completePrompt(false), 5000);
        }
        const current = screen.terminal;
        if (current.cols !== cols || current.rows !== rows) {
          this.resize({ cols: current.cols, rows: current.rows });
        }
      };
      void start().catch(error => {
        const droppedInput = this.input.stop();
        clearTimeout(this.timer);
        this.report(error);
        if (!this.closing) this.actions?.failed(this, error, droppedInput);
      });
    } else if (!this.exited) {
      this.git.start();
      // Force a redraw even when the new page measured the previous size.
      this.resize({ cols: cols + 1, rows });
      this.resize({ cols, rows });
    }
    return screen;
  }

  private resize(size: Size) {
    if (!this.started) return;
    this.resizing = this.resizing.then(async () => {
      if (!this.closing && !this.exited) await ipc.resize(this.epoch, this.key, size);
    }).catch(this.report);
  }

  write(bytes: Uint8Array, done: () => void) {
    this.received += bytes.byteLength;
    // Focus can change halfway through an escape sequence.
    if (this.state === "unknown" && this.output.printed(bytes) && !this.outputUnread && !this.actions?.looking(this.key.id)) {
      this.outputUnread = true;
    }
    this.display!.terminal.write(bytes, done);
  }

  seen(explicit = false) {
    this.outputUnread = false;
    if (explicit || this.state !== "blocked" || this.kind !== "question") this.stateNotice = undefined;
    if (this.waiting) {
      if (explicit || !isQuestion(this.waiting.notice)) this.waiting.notice.seen = true;
      if (explicit) for (const question of this.waiting.questions) question.seen = true;
    }
  }

  // Codex can send the untitled message and its state in either order.
  private waitForPair(notice: Notification) {
    notice.focused ??= this.actions?.focused;
    if (!isQuestion(notice) && this.actions?.looking(this.key.id)) notice.seen = true;
    // A completion already in view is useful only to identify a trailing reply.
    const pairOnly = notice.state && !!notice.seen;
    this.waiting = { notice, pairOnly, questions: [], timer: setTimeout(() => this.flushNotice(), noticePairMs) };
  }

  private takeNotice() {
    const waiting = this.waiting;
    if (!waiting) return;
    clearTimeout(waiting.timer);
    this.waiting = undefined;
    return waiting;
  }

  private flushNotice() {
    const pending = this.takeNotice();
    if (!pending) return;
    if (pending.notice.status === "blocked" && this.stateNotice === "pending" && this.kind !== pending.notice.kind) {
      pending.notice.kind = this.kind;
      pending.notice.label = this.label;
    }
    if (!pending.pairOnly) this.actions?.notify(this, pending.notice);
    for (const question of pending.questions) this.actions?.notify(this, question);
  }

  private join(notice: Notification, text: string, questions: Notification[], answer?: string) {
    // With a Stop answer waiting, the message belongs to another program.
    if (this.state === "done" && !answer) {
      // Timing can associate local display text, never authorize an AI request.
      notice.text = tidy(text, this.locale) || undefined;
    } else {
      notice.text = this.state === "blocked" ? blocked(text, true) : text;
    }
    this.actions?.notify(this, notice);
    for (const question of questions) this.actions?.notify(this, question);
  }

  event(value: SessionEvent) {
    if ("state" in value) {
      const receipt = this.actions?.noticeReceipt;
      const answer = this.answer?.text ? this.answer : undefined;
      const changed = value.state !== this.state;
      const questionWait = value.state === "blocked" && value.kind === "question";
      const upgraded = questionWait && canBecomeQuestion(this.state, this.kind);
      const replacedWait = !changed && !upgraded && value.state === "blocked" &&
        (this.kind ?? "permission") !== (value.kind ?? "permission");
      const notify = upgraded || notifies(this.state, value.state, !questionWait && !!this.actions?.looking(this.key.id));
      const splitAnswer = changed && value.state === "done" && !value.msg && !answer;
      const watchedEnd = !notify && !splitAnswer && (value.state === "done" || value.state === "error");
      const watched = this.watchedWait;
      let firstWait: Pick<Notification, "focused" | "receipt"> | undefined =
        upgraded && watched && performance.now() < watched.until ? watched : undefined;
      if (changed || upgraded) {
        this.watchedWait = undefined;
        if (!notify && canBecomeQuestion(value.state, value.kind)) {
          // A wait already visible in the terminal has no notification to pair.
          this.watchedWait = { focused: true, receipt, until: performance.now() + noticePairMs };
        }
        this.stateNotice = undefined;
        const question = notify && questionWait && !value.msg ? this.waiting?.questions.pop() : undefined;
        const prior = this.waiting?.notice;
        if (upgraded && prior?.state && canBecomeQuestion(prior.status, prior.kind)) {
          // A pending report describes the same wait. Use the more specific kind.
          const pending = this.takeNotice()!;
          firstWait = pending.notice;
          for (const other of pending.questions) this.actions?.notify(this, other);
        } else if (question || prior?.state || value.state === "working" || watchedEnd) this.flushNotice();
        if (question) this.waitForPair(question);
        this.output = new Output();
        this.answer = undefined;
      }
      // Withdraw a delivered alert, but let the pairing timer announce the current wait.
      if (replacedWait && this.stateNotice !== "pending") this.stateNotice = undefined;
      this.state = value.state;
      this.kind = value.kind;
      this.msg = value.msg;
      if (notify || splitAnswer) {
        // Only a report without its own text can be half of a Codex pair.
        const first = this.waiting?.notice;
        if (value.msg || (first && !canPair(first, value.state, value.kind))
          || (value.state === "done" && answer)) this.flushNotice();
        if (notify) this.stateNotice = "pending";
        const pending = this.takeNotice();
        const message = pending?.notice;
        const notice: Notification = { state: true, label: label(value, this.locale), status: value.state, kind: value.kind,
          receipt: firstWait ? firstWait.receipt : receipt,
          focused: firstWait?.focused || message?.focused || this.actions?.focused,
          seen: !notify || (splitAnswer && message?.seen) };
        if (pending && message?.text) this.join(notice, message.text, pending.questions, answer?.text);
        else if (value.msg) {
          const agentText = value.state === "blocked" ? blocked(value.msg, false) : value.msg;
          this.actions?.notify(this, { ...notice, agentText });
        } else if (value.state === "done" && answer) {
          const mayWrite = !answer.receipt || (answer.receipt.allowed && answer.receipt.sequence === receipt?.sequence);
          this.actions?.notify(this, { ...notice,
            answer: mayWrite ? answer.text : undefined, agentText: tidy(answer.text, this.locale) || undefined });
        } else this.waitForPair(notice);
      }
      if (changed || upgraded || replacedWait) this.actions?.stateChanged(this);
      this.git.stateChanged();
    } else if ("notice" in value) {
      const message = value.notice;
      const receipt = this.actions?.noticeReceipt;
      const focused = this.actions?.focused;
      if (message.answer) {
        this.answer = { text: message.text, receipt };
        return;
      }
      if (!message.title) {
        const content = untitled(message.text);
        if (this.waiting?.notice.status === "blocked" &&
            (this.waiting.notice.kind ?? "permission") !== (this.kind ?? "permission")) {
          if (this.stateNotice === "pending" && permissionWait(this.state, this.kind) && !content.heading) {
            // Join the operation to the current wait before publishing its alert.
            this.waiting.notice.kind = this.kind;
            this.waiting.notice.label = this.label;
          } else {
            // A late question brings its own alert. Keep the original question in history.
            if (this.waiting.notice.kind === "question" && content.heading === "question") this.stateNotice = undefined;
            this.flushNotice();
          }
        }
        const prior = this.waiting;
        const matches = canPair(content, prior?.notice.status, prior?.notice.kind);
        if (content.heading && !matches) {
          // Let a pending wait acquire the question kind. Otherwise
          // publish in arrival order so the older event cannot replace the newer toast.
          const question = { state: false, label: "", focused, receipt, ...content };
          if (prior && !prior.notice.heading && (!prior.notice.state || prior.notice.status === "done"
            || canBecomeQuestion(prior.notice.status, prior.notice.kind))) {
            if (prior.questions.length === noticeLimit) prior.questions.shift();
            prior.questions.push(question);
          } else {
            this.flushNotice();
            this.waitForPair(question);
          }
          return;
        }
        if (prior?.notice.state && matches) {
          this.takeNotice();
          prior.notice.focused ||= focused;
          this.join(prior.notice, content.text, prior.questions, this.answer?.text);
          return;
        }
      }
      this.flushNotice();
      const notice = { state: false, label: message.title ?? "", text: message.text, focused, receipt };
      if (message.title) this.actions?.notify(this, notice);
      else this.waitForPair(notice);
    } else if ("cwd" in value) {
      const next = reported(this.shell, value.cwd);
      if (next) this.git.change(next);
      this.stale = !next;
    } else if (value.prompt === "A") {
      this.running = false;
      this.stale = true;
      this.git.request();
      this.completePrompt(this.deadline === undefined || performance.now() < this.deadline);
    } else if (value.prompt === "C") {
      if (this.waiting?.notice.state) this.stateNotice = undefined;
      this.flushNotice();
      this.actions?.commandStarted(this.key.id);
      this.running = true;
    } else if (value.prompt === "D") this.running = false;
  }

  exit(code: number) {
    this.git.stop();
    this.code = code;
    this.exited = true;
    if (this.state === "blocked") {
      this.stateNotice = undefined;
      this.actions?.stateChanged(this);
    }
    this.input.stop();
    this.completePrompt(false);
  }

  stop() {
    this.takeNotice();
    this.git.stop();
  }

  async close() {
    this.closing = true;
    this.stop();
    this.unbindLinks?.();
    clearTimeout(this.timer);
    this.input.stop();
    // A retried start can report failure after the first request created the session.
    await this.opening?.catch(() => {});
    if (this.restored || this.opening) await ipc.close(this.epoch, this.key);
  }
}

export class Sessions {
  tabs = $state<Tab[]>([]);
  private streamFailure = $state.raw<DisplayText>("");
  get streamError() {
    const failure = this.streamFailure;
    return typeof failure === "string" ? failure : failure[this.actions.locale ?? "ja"];
  }
  epoch = 0;
  private stream?: Stream;
  private closing = new Map<number, Promise<void>>();

  constructor(private actions: Actions) {}

  get(id: number) {
    return this.tabs.find(tab => tab.key.id === id);
  }

  canStart(entry: Entry) {
    return entry.kind !== "notices" && !this.get(entry.id);
  }

  start(entry: Entry, old?: Existing, checked?: Checked, inherited?: string) {
    if (!this.canStart(entry)) return;
    const key = old?.key ?? { id: entry.id, generation: this.epoch };
    this.tabs.push(new Tab(this.epoch, key, entry.shell, old, entry, this.actions, checked,
      this.closing.get(entry.id), inherited));
  }

  async connect(poll = ipc.poll) {
    await tick();
    // A retry shares the previous session's key until the page is reloaded.
    this.stream = new Stream(this.epoch, id => this.closing.has(id) ? undefined : this.get(id),
      { poll, ack: ipc.ack }, () => this.actions.locale ?? "ja", this.actions.profiling);
    void this.stream.run(message => { this.streamFailure = message; });
  }

  async close(tab: Tab) {
    const i = this.tabs.indexOf(tab);
    if (i < 0) return;
    this.tabs.splice(i, 1);
    const id = tab.key.id;
    this.stream?.forget(id);
    const close = tab.close();
    // Closing a waiting retry must not replace the original close.
    if (this.closing.has(id)) return close;
    this.closing.set(id, close);
    try { await close; }
    finally { this.closing.delete(id); }
  }

  stop() {
    this.stream?.stop();
    for (const tab of this.tabs) tab.stop();
  }
}
