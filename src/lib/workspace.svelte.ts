import { tick } from "svelte";
import { SvelteSet } from "svelte/reactivity";
import { ipc, type Checked, type CommitReport, type FileReport, type Directory, type Location, type QuestionNotice, type QuestionReceived,
  type Shell, type Status, type Toast, type ToastGroup, type ToastOwner as WindowsToastOwner, type Update } from "./ipc";
import { QuestionReplies } from "./question-replies.svelte";
import { AgentReviews, type AgentReview } from "./agent-reviews.svelte";
import { Letters, type Letter, type LetterSide, type LetterSurface } from "./letters.svelte";
import { noticeLabel, Notices, type Notice } from "./notices.svelte";
import { NoticeSound } from "./notice-sound";
import { isQuestion, tidy } from "./notice-text";
import { Profiling, stage } from "./profiling.svelte";
import { classifyTarget, isCommitToken, linkAction, type RepositoryLink } from "./links";
import { Previews } from "./preview.svelte";
import { Search } from "./search.svelte";
import { Sessions, type Actions, type Notification, type Tab } from "./sessions.svelte";
import { next } from "./attention";
import { defaultSoundVolume, defaults, soundKinds, type Preset, type Settings, type SettingsWarning, type SoundKind } from "./settings";
import type { Section } from "./settings-form.svelte";
import { restore, Saver } from "./layout";
import { containing, entries, initial, neighbour, remove, removeGroup, select, shellName, translateNames,
  type Entry, type Group, type Launch, type Layout, type Profile } from "./model";
import { environment, placeOf, type Place } from "./places";
import { createKeymap, globalAction, keyName, sidebarAction, type Action, type KeyProblem } from "./keys";
import { displayText, isLocalizedText, startupLanguage, messages, textIdentity,
  type DisplayText, type Language, type LanguagePreference, type Messages } from "./language";
import { OpenTabError, operationTabName, operationText, type OperationMessage } from "./operation-message";

type Confirmation = { message: string; action: string; accept: () => void; cancel?: () => void; detail?: string;
  place?: string; environment?: string; note?: string; shortened?: boolean };
// What the dialog starts with. checked: it begins with the question about trust.
type NewTab = { group: Group; preset?: Preset; place?: Place; checked?: Checked; problem?: string | OperationMessage };
// field: the field of the key for the AI gets the focus.
type Configuring = { section: Section; field?: "key"; unsaved?: () => boolean };
type Tool = "search" | "git" | "letters" | RepositoryLink;
type DetailRequest = {
  tab: Tab; location: Location; directory: Directory; revision: number; exited: boolean; stale: boolean;
  token: string;
} & ({ kind: "commit"; report?: CommitReport } | { kind: "text"; report?: FileReport });
export type View = Tool | "image";
type Alert = { id: string; text: string };
type AlertMessage = { id: string; contents: DisplayText } | { id: string; operation: OperationMessage };
type AlertSource = "message" | "startup" | "layout" | "language";
type ToastOwner = { status: Status | "message" | "unknown"; entry?: number };
type QueuedToast = { value: Toast; entry: Notice; fallback?: Notice; agentText: boolean };
type TabToasts = {
  // One serial sender per tab. A null item withdraws only its own group.
  queue: Map<ToastGroup, QueuedToast | null>;
  sending?: { group: ToastGroup; entry?: Notice };
  delivered: Map<ToastGroup, ToastOwner>;
};

function pastePreview(text: string) {
  const preview: string[] = [];
  let lines = 0;
  let shortened = false;
  // Count the entire paste without allocating a string for every line.
  for (let start = 0; start < text.length;) {
    let end = start;
    while (end < text.length && text[end] !== "\r" && text[end] !== "\n") end++;
    if (++lines <= 5) {
      let cut = start + 256;
      if (cut < end && /[\uD800-\uDBFF]/.test(text[cut - 1]!)) cut--;
      if (cut < end) shortened = true;
      preview.push(cut < end ? text.slice(start, cut) + "…" : text.slice(start, end));
    }
    start = end + (text[end] === "\r" && text[end + 1] === "\n" ? 2 : 1);
  }
  if (lines > 5) preview.push("…");
  return { lines, detail: preview.join("\n"), shortened: shortened || lines > 5 };
}

function toastGroup(status?: Status): ToastGroup {
  return status === "blocked" || status === "error" ? "waits" : "tabs";
}

function queuedQuestion(queued?: QueuedToast | null) {
  return queued && isQuestion(queued.entry) ? queued.entry : queued?.fallback;
}

const lettersAlertId = "letters";
const emptyAiReply = Symbol();

function warningId(warning: SettingsWarning) {
  return "settings:" + textIdentity(warning);
}

function keyProblem(problem: KeyProblem, words: Messages) {
  if (problem.kind === "double") return words.doubleKey(problem.first, problem.action, problem.key);
  return problem.kind === "wrong" ? words.wrongKey(problem.action) : words.unknownKey(problem.action);
}

export class Workspace implements Actions {
  language = $state.raw<Language>(startupLanguage(globalThis.window?.navigator?.language ?? "ja"));
  savingLanguage = $state(false);
  get locale() { return this.language.locale; }
  get words() { return messages[this.locale]; }
  layout = $state<Layout>(initial(this.locale));
  settings = $state<Settings>({
    app: { font_families: [] }, terminal: defaults, new_tab: { shell: "powershell", directory: "~" }, profiles: [], enabled: true, agent_text: true,
    sounds: { question: false, blocked: false, done: false, error: false, message: false },
    sound_volume: defaultSoundVolume,
    auto_update: true, agent_settings: false, agent_replies: false, codex_questions: false, ai: null, keys: {}, errors: [],
  });
  keymap = $derived(createKeymap(this.settings.keys));
  size = $state<number>();
  font = $derived({ ...this.settings.terminal, font_size: this.size ?? this.settings.terminal.font_size });
  sessions = new Sessions(this);
  profiling = new Profiling();
  notices = new Notices();
  private noticeSound = new NoticeSound();
  tabs = $derived(entries(this.layout));
  active = $derived(this.tabs.find(t => t.id === this.layout.active));
  private visited = new SvelteSet<number>();
  nextAttention = $derived(next(this.tabs, this.active, t => this.sessions.get(t.id), t => this.visited.has(t.id)));
  current = $derived(containing(this.layout, this.layout.active) ?? this.layout.groups[0]!);
  ready = $state(false);
  pendingUpdate = $state.raw<Update | null>(null);
  update = $derived(this.ready && this.settings.auto_update ? this.pendingUpdate : null);
  private checkingExit = $state(false);
  private exitAccepted = $state(false);
  private exitSequence = 0;
  private exitRelease?: { epoch: number; sequence: number };
  get quitting() { return this.checkingExit || this.exitAccepted; }
  set quitting(value: boolean) { this.exitAccepted = value; }
  get acceptsNotifications() { return !this.exitAccepted && !this.stopped; }
  get noticeReceipt() { return { sequence: this.exitSequence, allowed: this.acceptsNotifications && this.settings.enabled }; }
  focused = $state(false);
  private alertMessages = $state.raw<AlertMessage[]>([]);
  private messageAlerts = $derived(this.alertMessages.map(alert => ({
    id: alert.id,
    text: "operation" in alert ? operationText(alert.operation, this.words) : displayText(alert.contents, this.locale),
  })));
  messages = $derived(this.messageAlerts.map(alert => alert.text));
  confirm = $state.raw<Confirmation>();
  creating = $state.raw<NewTab>();
  configuring = $state.raw<Configuring>();
  iconEditor = $state.raw<{ value?: string; apply: (icon?: string) => void }>();
  private openingProfile = false;
  distributions = $state.raw<string[]>();
  distributionsFailed = $state(false);
  defaultWsl = $state<Shell>();
  openingImage = $state<Tab>();
  editing = $state<Entry | Group>();
  saver?: Saver;
  private nextId = 1;
  private nextGroup = 1;
  private selection = 0;
  private interval?: ReturnType<typeof setInterval>;
  private gitInterval?: ReturnType<typeof setInterval>;
  private checking = false;
  private checkingClose = new Map<Tab, Promise<Set<number>>>();
  private noticeFailed = false;
  private questionTarget = 0;
  private restoredQuestions = 0;
  private readingQuestions = false;
  private writing = new Set<number>();
  private writingState = { failed: false };
  private toasts = new Map<number, TabToasts>();
  private readError: SettingsWarning | null = null;
  private stopped = false;

  report = (reason: unknown) => { this.reportWarning(String(reason)); };

  reportWarning = (contents: DisplayText, source: AlertSource = "message") => {
    this.addAlert({ id: source + ":" + textIdentity(contents), contents });
  };

  reportOperation(operation: OperationMessage) {
    this.addAlert({ id: "operation:" + JSON.stringify(operation), operation });
  }

  reportAmbiguousRequests(id: number, generation: number) {
    if (this.sessions.get(id)?.key.generation !== generation) return;
    this.reportOperation({ key: "ambiguousRequests", id, name: operationTabName(this.tabs.find(tab => tab.id === id)) });
  }

  private addAlert(alert: AlertMessage) {
    if (!this.alertMessages.some(message => message.id === alert.id)) {
      this.alertMessages = [...this.alertMessages, alert];
    }
  }

  letters = new Letters();
  questionReplies = new QuestionReplies(ipc.liveQuestions, ipc.replyQuestion);
  reviews = new AgentReviews(ipc.agentReviews, ipc.reviewAgentRequest, async () => {
    await tick();
    if (!this.saver) throw new Error();
    await this.saver.syncForReview();
  }, preview => this.refreshSettings(preview));
  alerts = $derived.by(() => {
    const reason = this.letters.error;
    if (reason === undefined) return this.messageAlerts;
    const message = this.words.lettersFailed;
    return [...this.messageAlerts, { id: lettersAlertId, text: reason ? `${message} ${reason}` : message }];
  });
  search = new Search(this);
  previews = new Previews(this.report);
  picture = $derived(this.previews.shown(this.layout.active));
  private tool = $state<Tool>();
  // The tabs whose image covers the tool.
  private front = new SvelteSet<number>();
  private detailRequest = $state.raw<DetailRequest>();
  detail = $derived(this.detailRequest && this.detailCurrent(this.detailRequest) ? this.detailRequest : undefined);
  private visibleTool = $derived(this.detailRequest && !this.detail ? undefined : this.tool);
  view = $derived<View | undefined>(this.picture && (!this.visibleTool || this.front.has(this.picture.tab))
    ? "image" : this.visibleTool);

  dismissAlert(alert: Alert) {
    if (alert.id === lettersAlertId) this.letters.error = undefined;
    else this.alertMessages = this.alertMessages.filter(message => message.id !== alert.id);
  }

  follow(tab: Tab, location: Location, candidates: string[], osc: boolean, preview?: RepositoryLink) {
    const target = candidates[0];
    if (!target || this.quitting || this.confirm || this.active?.id !== tab.key.id) return;
    const type = classifyTarget(target);
    if (type === "refused" || (osc && type === "relative" && /^[a-z][a-z0-9+.-]*:/i.test(target))) {
      this.reportOperation({ key: "refusedLink" });
      return;
    }
    const action = linkAction(this.settings, target, osc ? undefined : preview);
    const { kind, rule } = action;
    preview = action.preview;
    if (osc && kind === "image" && !/^(png|jpe?g|gif|webp)$/.test(action.extension)) {
      this.reportOperation({ key: "refusedLink" });
      return;
    }
    if (rule[0] === "none") return;
    if (preview) location = { ...location, root: location.root ?? tab.git.commitLocation(location).root };
    if (rule[0] === "tavluk") {
      if (preview) void this.openDetail(tab, location, target, preview);
      else if (kind === "image") void this.openImage(location, candidates).catch(this.report);
    } else if (kind === "web" && rule[0] === "windows") {
      void ipc.openWeb(target).catch(this.report);
    } else {
      const expected = [...rule];
      const args = preview === "text" ? [target.replace(/^\.\//, "")] : [...candidates];
      const revision = tab.git.contextRevision;
      const directory = tab.git.directory;
      const open = () => {
        const current = linkAction(this.settings, target, preview).rule;
        if (this.quitting || this.stopped || this.active?.id !== tab.key.id || this.sessions.get(tab.key.id) !== tab ||
            tab.git.contextRevision !== revision || tab.git.directory !== directory ||
            expected.length !== current.length || expected.some((value, i) => current[i] !== value)) return;
        void ipc.openLink(location, kind, args, expected).catch(this.report);
      };
      if (kind === "image" && rule[0] === "windows") open();
      else {
        const system = rule[0] === "windows";
        this.confirm = {
          ...this.confirmation(words => system ? words.confirmLinkDefault : words.confirmLinkCommand, words => words.open, open),
          detail: [...(system ? [] : expected), ...candidates].join("\n"),
        };
      }
    }
  }

  private detailCurrent({ tab, location, directory, revision, exited, stale, report }: DetailRequest) {
    if (this.stopped || this.active?.id !== tab.key.id || this.sessions.get(tab.key.id) !== tab ||
        location.epoch !== this.sessions.epoch || location.key.id !== tab.key.id ||
        location.key.generation !== tab.key.generation || tab.git.contextRevision !== revision ||
        tab.git.directory !== directory || tab.exited !== exited || tab.stale !== stale) return false;
    const known = tab.git.commitLocation(location).root;
    if (location.root !== undefined && known !== location.root) return false;
    return !known || !report || !("root" in report) || report.root === known;
  }

  private async openDetail(tab: Tab, location: Location, token: string, kind: RepositoryLink) {
    if (this.quitting || (kind === "commit" && !isCommitToken(token))) return;
    const request: DetailRequest = {
      tab, location, token, kind, directory: tab.git.directory, revision: tab.git.contextRevision,
      exited: tab.exited, stale: tab.stale,
    };
    if (!this.detailCurrent(request)) return;
    this.detailRequest = request;
    this.tool = kind;
    this.front.clear();
    this.search.close();
    let result: DetailRequest;
    if (request.kind === "text") {
      let report: FileReport;
      try { report = request.exited ? { kind: "unavailable" } : await ipc.repositoryFile(location, token.replace(/^\.\//, "")); }
      catch { report = { kind: "unavailable" }; }
      result = { ...request, report };
    } else {
      let report: CommitReport;
      try { report = request.exited ? { kind: "unavailable" } : await ipc.gitCommit(location, token); }
      catch { report = { kind: "failed" }; }
      if (report.kind === "commit" && !report.id.toLowerCase().startsWith(token.toLowerCase())) {
        report = { kind: "unavailable" };
      }
      result = { ...request, report };
    }
    if (this.detailRequest !== request) return;
    if (!this.detailCurrent(request) || this.view !== kind) {
      this.clearDetail();
      return;
    }
    this.detailRequest = this.detailCurrent(result) ? result : { ...request, report: { kind: "unavailable" } };
  }

  private clearDetail() {
    if (this.tool === this.detailRequest?.kind) this.tool = undefined;
    this.detailRequest = undefined;
  }

  openFolder(tab: Tab) {
    void ipc.openFolder(tab.git.location()).catch(this.report);
    this.focus();
  }

  shellLabel(shell: Shell) {
    if (shell === "wsl") return this.words.wslDefault;
    return shell.startsWith("wsl:") ? this.words.wslDistribution(shellName(shell)) : shellName(shell);
  }

  askTrust(tab: Tab) {
    const root = tab.git.untrusted;
    if (!root || this.quitting || this.confirm) return;
    const location = tab.git.location();
    const ws = this;
    this.confirm = {
      get message() { return ws.words.confirmTrust; },
      get action() { return ws.words.trust; },
      get note() { return ws.words.trustGit; },
      get environment() { return ws.shellLabel(tab.shell); },
      place: root,
      accept: () => {
        void this.setTrust(location, root, true);
        void tick().then(() => this.focus());
      },
    };
  }

  stopTrusting(tab: Tab, root: string) {
    if (!tab.exited && root === tab.git.trustedRoot) void this.setTrust(tab.git.location(), root, false);
    this.focus();
  }

  private async setTrust(location: Location, root: string, trusted: boolean) {
    if (!trusted) for (const { git } of this.sessions.tabs) git.forget(root);
    try { await ipc.trustFolder(location, root, trusted); }
    // The decision still holds until Tavluk ends if it could not be stored.
    catch (error) { this.report(error); }
    this.askGitAgain(trusted ? undefined : root);
  }

  private askGitAgain(revoked?: string) {
    for (const { git } of this.sessions.tabs) {
      git.forget(revoked);
      git.request(true);
    }
  }

  chooseImage() {
    if (this.active?.kind === "notices") return;
    if (this.active) this.openingImage = this.sessions.get(this.active.id);
    if (!this.openingImage) this.reportOperation({ key: "startToOpenImage" });
  }

  async openImage(location: Location, candidates: string[]) {
    const opened = await this.previews.open(location, candidates);
    if (opened) {
      if (this.picture?.tab === location.key.id && this.detailRequest && !this.detail?.report) this.clearDetail();
      this.front.add(location.key.id);
    }
    return opened;
  }

  show(view: View) {
    if (view === "image") {
      if (this.picture) {
        if (this.detailRequest && !this.detail?.report) this.clearDetail();
        this.front.add(this.picture.tab);
      }
      return;
    }
    if (view === "commit" || view === "text") {
      if (this.detail?.kind === view) this.front.clear();
      return;
    }
    this.clearDetail();
    this.tool = view;
    this.front.clear();
    if (view === "search") {
      this.search.open();
      void tick().then(() => {
        const input = document.querySelector<HTMLInputElement>("#search-text");
        input?.focus();
        input?.select();
      });
      return;
    }
    this.search.close();
    if (view === "letters") this.letters.retry();
    else if (this.active) this.sessions.get(this.active.id)?.git.request();
  }

  openLetterPane() {
    this.show("letters");
    void tick().then(() => { if (this.view === "letters") this.focus("pane"); });
  }

  // The results stay in view, also if an image belongs to the tab.
  selectResult(id: number) {
    this.select(id, false);
    if (this.picture) this.front.delete(this.picture.tab);
  }

  showGit(entry: Entry) {
    this.select(entry.id);
    this.show("git");
  }

  closeView() {
    if (this.view !== "image") {
      this.clearDetail();
      this.tool = undefined;
      this.search.close();
    } else if (this.picture) this.previews.close(this.picture);
    void tick().then(() => this.focus());
  }

  private replaceWarnings(errors: SettingsWarning[], readError: SettingsWarning | null) {
    const previous = new Set(this.settings.errors.map(warningId));
    if (this.readError !== null) previous.add(warningId(this.readError));
    const current = new Map(errors.map(warning => [warningId(warning), warning]));
    if (readError !== null) current.set(warningId(readError), readError);

    const retained = this.alertMessages.filter(({ id }) => !previous.has(id) || current.has(id));
    const added: AlertMessage[] = [];
    for (const [id, contents] of current) {
      if (!previous.has(id)) added.push({ id, contents });
    }
    if (added.length || retained.length !== this.alertMessages.length) this.alertMessages = [...retained, ...added];
    this.readError = readError;
  }

  private apply(settings: Settings, readError = this.readError) {
    this.writingState = { failed: false };
    if (settings.terminal.font_size !== this.settings.terminal.font_size) this.size = undefined;
    if (!settings.enabled) {
      this.notices.clearCards();
      this.dismissNotices();
    }
    const keyWarnings = createKeymap(settings.keys).problems.map(problem => ({
      en: keyProblem(problem, messages.en), ja: keyProblem(problem, messages.ja),
    }));
    const errors = [...settings.errors, ...keyWarnings];
    this.replaceWarnings(errors, readError);
    this.settings = { ...settings, errors };
  }

  withKey(text: string, action: Action) {
    const key = this.keymap.keys[action][0];
    return key ? this.words.withKey(text, key) : text;
  }

  openSettings(section: Section = "general", field?: "key") {
    if (this.reviews.visible) return;
    this.configuring ??= { section, field };
  }

  openAgentReviews() {
    if (this.ready && !this.quitting && this.canFocus()) this.reviews.open();
  }

  // Without settings, only the key for the AI is a new one.
  settingsSaved(settings?: Settings) {
    if (settings) this.apply(settings);
    else this.writingState = { failed: false };
  }

  async setLanguage(preference: LanguagePreference, failed = (error: unknown) =>
    this.reportWarning(isLocalizedText(error) ? error : String(error), "language")) {
    if (!this.ready || this.savingLanguage || this.quitting || this.stopped ||
        preference === this.language.preference) return;
    this.savingLanguage = true;
    try {
      this.language = await ipc.setLanguage(preference);
      translateNames(this.layout, this.locale);
    } catch (error) {
      failed(error);
    } finally {
      this.savingLanguage = false;
    }
  }

  async attach() {
    try {
      const attached = await ipc.attach();
      if (this.stopped) return;
      this.exitRelease = undefined;
      this.exitSequence = 0;
      this.exitAccepted = false;
      this.sessions.epoch = attached.epoch;
      const [data] = await Promise.all([ipc.desktop(), this.letters.refresh()]);
      if (this.stopped) return;
      this.language = data.language;
      this.apply(data.settings);
      // An event may have already superseded the desktop snapshot.
      this.pendingUpdate ??= data.update;
      if (data.warning) this.reportWarning(data.warning, "startup");
      this.layout = restore(data.layout, attached.sessions, this.locale);
      this.nextId = Math.max(this.nextId, data.retained.tab + 1);
      this.nextGroup = Math.max(this.nextGroup, data.retained.group + 1);
      for (const g of this.layout.groups) this.nextGroup = Math.max(this.nextGroup, g.id + 1);
      for (const t of this.tabs) this.nextId = Math.max(this.nextId, t.id + 1);
      const toastOwners = attached.toastOwners ?? [];
      const lastToastId = Math.max(0, ...toastOwners.map(owner => owner.entry));
      this.notices.restore(attached.epoch, data.notices, data.questionThrough, lastToastId);
      this.recordQuestions(data.pendingQuestions ?? []);
      this.restoredQuestions = this.notices.questionThrough;
      for (const old of attached.sessions) {
        const id = old.key.id;
        this.sessions.start(this.tabs.find(t => t.id === id)!, old);
        const state = this.notices.list.find(n => n.tab === id && n.state &&
          (n.generation === undefined || n.generation === old.key.generation));
        if (state?.unread && state.status === old.state && !(old.exited && old.state === "blocked")) {
          this.sessions.get(id)!.stateNotice = state.id;
        }
      }
      this.restoreToastOwners(toastOwners);
      for (const n of this.notices.list) this.nextId = Math.max(this.nextId, n.tab + 1);
      this.saver = new Saver(attached.epoch, error => this.reportWarning(error, "layout"), () => this.layout);
      this.seen();
      await this.sessions.connect(this.poll);
      this.ready = true;
      void this.readQuestions();
      this.interval = setInterval(() => { void this.check(); }, 1000);
      this.gitInterval = setInterval(() => {
        if (this.active && !this.quitting) this.sessions.get(this.active.id)?.git.interval(this.focused);
      }, 10000);
    } catch (e) {
      this.reportOperation({ key: "connectionFailed", detail: String(e) });
    }
  }

  private async check() {
    if (this.checking || this.quitting || this.stopped) return;
    this.checking = true;
    void this.readQuestions();
    try {
      await this.saver?.flush().catch(() => {});
      await this.refreshSettings();
    } finally { this.checking = false; }
  }

  // New tab snapshots the profile list. Finish any earlier poll before reading
  // a reviewed change so a delayed reply cannot restore the old list.
  private settingsReads = Promise.resolve();
  private refreshSettings(saved?: AgentReview["preview"]) {
    this.settingsReads = this.settingsReads.then(async () => {
      try {
        const updated = await ipc.settings();
        if (updated) this.apply(updated, null);
        else if (this.readError !== null) this.replaceWarnings(this.settings.errors, null);
      } catch (e) {
        this.replaceWarnings(this.settings.errors, isLocalizedText(e) ? e : String(e));
        // A confirmed save can outlive a read error. Only update the exact
        // previous icon, leaving commands and any newer profile data alone.
        if (saved?.type === "icon" && saved.target === "profile") {
          const matches = this.settings.profiles.filter(p => p.name === saved.name);
          const profile = matches[0];
          if (matches.length === 1 && profile && (profile.icon ?? null) === saved.before) {
            if (saved.after === null) delete profile.icon;
            else profile.icon = saved.after;
          }
        }
      }
    });
    return this.settingsReads;
  }

  stop() {
    this.stopped = true;
    this.exitRelease = undefined;
    clearInterval(this.interval);
    clearInterval(this.gitInterval);
    this.letters.stop();
    this.reviews.configure(false);
    this.questionReplies.configure(false);
    this.clearDetail();
    this.profiling.stop();
    this.notices.clearCards();
    this.noticeSound.stop();
    this.search.close();
    this.previews.stop();
    this.saver?.stop();
    this.sessions.stop();
  }

  looking(id: number) {
    return this.focused && this.layout.active === id;
  }

  seen(explicit = false) {
    const id = this.layout.active;
    if (id === null || !this.looking(id)) return;
    const tab = this.sessions.get(id);
    const queued = !explicit && tab && !tab.exited ? this.toasts.get(id)?.queue : undefined;
    const questions = queued ? Array.from(queued.values(), queuedQuestion) : [];
    tab?.seen(explicit);
    this.notices.read(id, explicit);
    this.dismiss(id);
    for (const question of questions) {
      if (question && this.canDeliverQuestion(question)) this.showForeground(question);
    }
  }

  questionsChanged(ask: QuestionReceived | null) {
    if (this.stopped) return;
    if (ask) {
      this.nextId = Math.max(this.nextId, ask.tab + 1);
      this.questionTarget = Math.max(this.questionTarget, ask.sequence);
      if (ask.sound && ask.sequence > this.restoredQuestions && this.ready && this.acceptsNotifications) {
        this.playNoticeSound("question");
      }
    }
    void this.readQuestions();
    void this.questionReplies.refresh();
  }

  openQuestionFromNotification(id: string, explicit = false) {
    if (!this.acceptsNotifications) return;
    if (this.ready) {
      if (!this.settings.agent_replies && !this.settings.codex_questions) return;
      if (!explicit && (!this.settings.enabled || !this.settings.agent_text)) return;
    }
    return this.questionReplies.openFromNotification(id, explicit);
  }

  private recordQuestions(questions: QuestionNotice[]) {
    for (const question of questions) {
      this.nextId = Math.max(this.nextId, question.tab + 1);
      const name = question.name ?? this.tabs.find(t => t.id === question.tab)?.name ?? this.words.reviewTab(question.tab);
      this.notices.addQuestion(question, name);
    }
  }

  // An event can race startup or another event. Read in receipt order and
  // catch up even if the live card has already been withdrawn or disabled.
  private async readQuestions() {
    if (!this.ready || this.readingQuestions || this.stopped || this.questionTarget <= this.notices.questionThrough) return;
    this.readingQuestions = true;
    try {
      while (this.questionTarget > this.notices.questionThrough) {
        const after = this.notices.questionThrough;
        const questions = await ipc.pendingQuestions(after);
        if (this.stopped) return;
        this.recordQuestions(questions);
        if (after === this.notices.questionThrough) return;
      }
    } catch {
      // Still pending in Rust. The next event or periodic check retries.
    } finally {
      this.readingQuestions = false;
    }
  }

  unlockNoticeSound = (event: Event, enabling = false) => {
    if (!event.isTrusted) return;
    if (enabling || (this.settings.enabled && soundKinds.some(kind => this.settings.sounds[kind]))) {
      this.noticeSound.unlock();
    }
  };

  previewNoticeSound(event: Event, volume: number | undefined, current: () => boolean) {
    if (event.isTrusted) {
      return this.noticeSound.preview(volume, () => this.focused && !this.quitting && !this.stopped && current());
    }
  }

  private playNoticeSound(kind: SoundKind) {
    const { enabled, sounds, sound_volume } = this.settings;
    if (this.focused && enabled && sounds[kind] && sound_volume > 0) this.noticeSound.play(kind, sound_volume);
  }

  readAllNotices() {
    // A recorded result can outlive its entry in the bounded history.
    for (const tab of this.sessions.tabs) {
      if (typeof tab.stateNotice === "number") tab.stateNotice = undefined;
    }
    this.dismissNotices();
    this.notices.read();
  }

  commandStarted(id: number) {
    this.notices.startTurn(id);
  }

  stateChanged(tab: Tab) {
    const id = tab.key.id;
    this.visited.delete(id);
    if (tab.state === "working") this.notices.startTurn(id);
    // A watched end can leave no history row. A joined end can publish earlier questions after its row.
    else if ((tab.state === "done" || tab.state === "error") && tab.stateNotice !== "pending") {
      this.notices.startTurn(id, tab.stateNotice);
    }
    this.notices.withdrawCards(id, tab.exited ? undefined : tab);
    const toasts = this.toasts.get(id);
    if (!toasts) return;
    for (const [group, queued] of toasts.queue) {
      if (!queued?.entry.state || queued.entry.id === tab.stateNotice) continue;
      toasts.queue.delete(group);
      // A completion cancelled before dispatch never replaced this question.
      if (queued.fallback && this.canDeliverQuestion(queued.fallback)) this.showNotice(queued.fallback);
    }
    void this.sendNotices(id, toasts);
  }

  private tabToasts(id: number): TabToasts {
    let toasts = this.toasts.get(id);
    if (!toasts) {
      toasts = { queue: new Map(), delivered: new Map() };
      this.toasts.set(id, toasts);
    }
    return toasts;
  }

  private restoreToastOwners(owners: WindowsToastOwner[]) {
    for (const { id, generation, entry, status } of owners) {
      this.nextId = Math.max(this.nextId, id + 1);
      const tab = this.sessions.get(id);
      const row = this.notices.list.find(n => n.id === entry && n.tab === id && n.generation === generation &&
        n.request === undefined && n.state === (status !== undefined) && n.status === status);
      // An accepted state notification can outlive its saved history row.
      const mark = typeof tab?.stateNotice === "number" ? tab.stateNotice : undefined;
      const owner = status ? { status, entry: row?.id ?? mark } : { status: "message" as const };
      const toasts = this.tabToasts(id);
      const group = toastGroup(status);
      toasts.delivered.set(group, owner);
      // History without a recorded kind cannot identify which wait Windows showed.
      const staleWait = row?.status === "blocked" && row.kind !== undefined && row.kind !== (tab?.kind ?? "permission");
      if (!this.settings.enabled || row?.unread === false || staleWait || (status && tab?.key.generation !== generation)) {
        toasts.queue.set(group, null);
      }
    }
    for (const [id, toasts] of this.toasts) void this.sendNotices(id, toasts);
  }

  notificationError = () => {
    if (!this.acceptsNotifications || this.noticeFailed) return;
    this.noticeFailed = true;
    this.reportOperation({ key: "noticesFailed" });
  };

  private hasUrgentToast(id: number) {
    const toasts = this.toasts.get(id);
    const tab = this.sessions.get(id);
    if (!toasts || !tab || toastGroup(tab.state) !== "waits" || (tab.state === "blocked" && tab.exited)) return false;
    const queued = toasts.queue.get("waits");
    if (queued !== undefined) return !!queued;
    if (toasts.sending?.group === "waits") return !!toasts.sending.entry;
    const owner = toasts.delivered.get("waits");
    return !!owner && owner.status !== "unknown";
  }

  private obsoleteToast(owner: ToastOwner, tab: Tab | undefined) {
    return owner.status !== "message" && owner.status !== "unknown" &&
      (!tab || owner.status !== tab.state || owner.entry !== tab.stateNotice ||
        (owner.status === "blocked" && tab.exited));
  }

  private async sendNotices(id: number, toasts: TabToasts) {
    if (toasts.sending) return;
    const { queue, delivered } = toasts;
    while (true) {
      // A foreground route, or an obsolete queued alert, can leave the previous
      // Windows toast untouched. Only withdraw it if it is a stale state.
      const stale = Array.from(delivered).find(([key, owner]) =>
        !queue.has(key) && this.obsoleteToast(owner, this.sessions.get(id)));
      const group = stale?.[0] ?? queue.keys().next().value;
      if (!group) break;
      const { value, entry, fallback, agentText } = queue.get(group) ?? { value: null };
      queue.delete(group);
      if (entry && (!this.acceptsNotifications || !this.settings.enabled)) continue;
      const epoch = this.sessions.epoch;
      const exitSequence = this.exitSequence;
      toasts.sending = { group, entry };
      const restoreQuestion = () => {
        if (!fallback || !this.canDeliverQuestion(fallback)) return;
        const next = queue.get(group);
        if (next === undefined) this.showNotice(fallback);
        else if (next?.entry.status === "done") next.fallback ??= fallback;
      };
      if (agentText && !this.settings.agent_text) {
        restoreQuestion();
        continue;
      }
      if (entry && this.focused) {
        if (fallback && this.canDeliverQuestion(fallback)) this.showForeground(fallback);
        this.showForeground(entry);
        continue;
      }
      try {
        if (entry?.heading === "question") {
          const stored = await this.notices.recorded(entry);
          if (epoch !== this.sessions.epoch || exitSequence !== this.exitSequence || !this.canDeliverQuestion(entry)) continue;
          if (!stored) this.notificationError();
          if (this.focused) {
            this.showForeground(entry);
            continue;
          }
        }
        const owner = entry?.generation === undefined ? undefined : {
          generation: entry.generation,
          entry: entry.id,
          status: entry.state ? entry.status : undefined,
        };
        const pendingRelease = this.exitRelease;
        const release = entry && pendingRelease?.epoch === epoch && pendingRelease.sequence === exitSequence
          ? pendingRelease : undefined;
        const reply = await ipc.notice(id, value, {
          epoch, owner, group: group === "tabs" ? undefined : group,
          ...(entry && exitSequence ? { exitSequence } : {}),
          ...(agentText ? { agentText } : {}),
          ...(release && { resumeExitSequence: release.sequence }),
        });
        let route;
        if (reply && typeof reply === "object") {
          if (reply.resumed && this.exitRelease === release) this.exitRelease = undefined;
          route = reply.route;
        } else route = reply;
        if (route === "suppressed" || epoch !== this.sessions.epoch) continue;
        if (entry && (route === "foreground" || route === "content-hidden")) {
          if (exitSequence !== this.exitSequence) continue;
          if (route === "content-hidden" || (agentText && !this.settings.agent_text)) {
            restoreQuestion();
            continue;
          }
          if (fallback && this.canDeliverQuestion(fallback)) this.showForeground(fallback);
          this.showForeground(entry);
          continue;
        }
        if (route !== "failed") {
          if (entry) delivered.set(group, { status: entry.status ?? "message", entry: entry.id });
          else delivered.delete(group);
          continue;
        }
        // Only a failed display guarantees that the previous Windows owner is intact.
        if (!value) delivered.set(group, { status: "unknown" });
      } catch {
        if (epoch !== this.sessions.epoch || (entry && exitSequence !== this.exitSequence)) continue;
        delivered.set(group, { status: "unknown" });
      }
      if (entry && exitSequence !== this.exitSequence) continue;
      this.notificationError();
      if (fallback && exitSequence === this.exitSequence && !queue.has(group) && this.canDeliverQuestion(fallback)) {
        this.showNotice(fallback);
      }
    }
    toasts.sending = undefined;
    if (!delivered.size) this.toasts.delete(id);
  }

  questionPopup(tab: Tab) {
    const working = () => tab.state === "working" && tab.running !== false;
    if (!working()) return;
    // Check visibility after finding the latest question so a second press can't reach an older one.
    const question = this.notices.list.find(n => n.tab === tab.key.id && n.generation === tab.key.generation &&
      n.heading === "question" && !n.state && !n.request);
    if (!question || !this.notices.inCurrentTurn(question) ||
        !this.notices.cards.some(card => card.entry.id === question.id)) return;
    // A paste or retry can outlast the turn. Never retarget the key to a newer popup.
    return () => {
      if (working() && this.notices.inCurrentTurn(question)) this.notices.dismissCard(question.id);
    };
  }

  notify(tab: Tab, notice: Notification) {
    const trace = this.profiling.timeline;
    const start = trace && performance.now();
    const entry = this.tabs.find(t => t.id === tab.key.id);
    if (!entry) return;
    const { state, status, kind, heading } = notice;
    const unread = !notice.seen && (isQuestion(notice) || !this.looking(entry.id));
    const text = notice.text ?? (this.settings.agent_text ? notice.agentText : undefined);
    const added = this.notices.add({
      tab: entry.id, generation: tab.key.generation, name: entry.name, label: notice.label,
      text: text ?? "", unread, state, status, kind, heading,
    });
    trace?.record(stage.notice, 1, start);
    if (state) {
      if (tab.stateNotice !== "pending") return;
      tab.stateNotice = unread ? added.id : undefined;
    }
    if (!unread || !this.settings.enabled || !this.acceptsNotifications ||
        (notice.receipt && (!notice.receipt.allowed || notice.receipt.sequence !== this.exitSequence))) return;
    // Preserve the original event in history. During pairing a live wait can
    // acquire a more specific kind without starting a second wait.
    const alert = status === "blocked" && tab.state === status && tab.kind !== kind
      ? { ...added, kind: tab.kind } : added;
    const foreground = !!notice.focused || this.focused;
    if (foreground) this.showForeground(alert);
    if (text && notice.answer && this.settings.ai && this.settings.agent_text && !this.writing.has(entry.id)) {
      void this.writeNotice(added, notice.answer, foreground);
    } else if (!foreground) this.showNotice(alert, undefined, notice.text === undefined && !!notice.agentText && !!text);
  }

  private showForeground(entry: Notice) {
    if (!this.settings.enabled || !this.acceptsNotifications) return;
    const tab = this.sessions.get(entry.tab);
    if (!tab || tab.key.generation !== entry.generation || (entry.state && tab.stateNotice !== entry.id)) return;
    if (!entry.state && entry.heading !== "question") {
      if (this.hasUrgentToast(entry.tab) || this.notices.hasUrgentCard(entry.tab)) return;
    }
    const kind = this.notices.showCard(entry);
    if (kind) this.playNoticeSound(kind);
  }

  private async writeNotice(entry: Notice, answer: string, foreground: boolean) {
    this.writing.add(entry.tab);
    const state = this.writingState;
    const exitSequence = this.exitSequence;
    let generated = "";
    try {
      const result = await ipc.writeNotice(answer);
      if (result !== null) {
        generated = tidy(result, this.locale);
        if (!generated) throw emptyAiReply;
        this.notices.generated(entry.id, generated);
        state.failed = false;
      }
    } catch (error) {
      if (state === this.writingState && !state.failed) {
        state.failed = true;
        this.reportOperation(error === emptyAiReply ? { key: "aiNoticeFailed", cause: "empty" }
          : { key: "aiNoticeFailed", cause: "external", detail: String(error) });
      }
    } finally {
      this.writing.delete(entry.tab);
    }
    if (foreground || !this.settings.enabled || !this.acceptsNotifications || exitSequence !== this.exitSequence) return;
    const tab = this.sessions.get(entry.tab);
    if (tab?.stateNotice === entry.id && this.notices.latestTabNotice(entry.tab)?.id === entry.id) {
      this.showNotice(entry, generated, true);
    }
  }

  private showNotice(entry: Notice, generated?: string, agentText = false) {
    if (agentText && !this.settings.agent_text) return;
    if (this.focused) return this.showForeground(entry);
    if (!entry.state && entry.heading !== "question" && this.hasUrgentToast(entry.tab)) return;
    const title = generated ? this.words.generatedNotice : noticeLabel(entry, this.locale);
    const body = generated || entry.text || this.notices.latestText(entry);
    const value = { lines: [entry.name, title, body ?? ""].filter(Boolean) };
    const toasts = this.tabToasts(entry.tab);
    const group = toastGroup(entry.status);
    const fallback = entry.status === "done" ? queuedQuestion(toasts.queue.get(group)) : undefined;
    toasts.queue.set(group, { value, entry, fallback, agentText });
    void this.sendNotices(entry.tab, toasts);
  }

  private canDeliverQuestion(entry: Notice) {
    return this.acceptsNotifications && this.settings.enabled &&
      this.sessions.get(entry.tab)?.key.generation === entry.generation &&
      this.notices.list.some(n => n.id === entry.id && n.unread);
  }

  private dismiss(id: number) {
    const toasts = this.toasts.get(id);
    if (!toasts) return;
    const { queue, delivered, sending } = toasts;
    queue.clear();
    for (const group of delivered.keys()) {
      if (sending?.group !== group) queue.set(group, null);
    }
    if (sending?.entry) queue.set(sending.group, null);
    void this.sendNotices(id, toasts);
  }

  private dismissNotices() {
    for (const id of this.toasts.keys()) this.dismiss(id);
  }

  failed(tab: Tab, error: unknown, droppedInput: boolean) {
    const entry = this.tabs.find(t => t.id === tab.key.id);
    this.reportOperation({ key: "terminalStartFailed", name: operationTabName(entry), detail: String(error) });
    void this.sessions.close(tab).catch(this.report);
    if (!droppedInput && this.layout.active === tab.key.id) void tick().then(() => this.focus());
  }

  activate(tab: number, request?: number) {
    this.select(tab);
    return ipc.selected(request).catch(this.report);
  }

  // A click sends typing straight to the terminal. Keep just the next rename
  // shortcut with the row, until another key, pointer press or selection.
  private clickedTab?: Entry;

  clickTab(entry: Entry) {
    this.select(entry.id);
    this.clickedTab = entry;
  }

  clearClick = () => { this.clickedTab = undefined; };

  select(id: number, focus = true) {
    this.visited.clear();
    this.showTab(id, focus);
  }

  openLetterTab(letter: Letter, side: LetterSide, button: HTMLButtonElement, surface: LetterSurface = "notices") {
    if (surface === "pane") {
      this.select(letter[side].tab);
      if (this.picture) this.front.delete(this.picture.tab);
      return;
    }
    const panel = document.getElementById("notices");
    if (panel) {
      const offset = button.getBoundingClientRect().top - panel.getBoundingClientRect().top;
      this.letters.rememberReturn({ id: letter.id, side, offset });
    }
    this.select(letter[side].tab);
  }

  private showTab(id: number, focus: boolean) {
    select(this.layout, id);
    this.search.selectionChanged();
    this.seen(true);
    this.afterSelection(id, focus, true);
  }

  private afterSelection(id: number | null, focus: boolean, revealTab: boolean) {
    this.clearClick();
    if (this.detailRequest && this.detailRequest.tab.key.id !== id) this.clearDetail();
    const selection = ++this.selection;
    void tick().then(() => {
      if (this.stopped || this.selection !== selection || this.layout.active !== id) return;
      if (revealTab) document.getElementById("tab-" + id)?.scrollIntoView({ block: "nearest" });
      if (this.active?.kind === "notices" && this.restoreLetter(focus)) return;
      if (focus) this.focus();
    });
  }

  private restoreLetter(focus: boolean) {
    const panel = document.getElementById("notices");
    if (!panel) return false;
    const back = this.letters.takeReturn();
    if (!back || !this.letters.selected) return false;
    const { id, side, offset } = back.position;
    const anchor = back.restore
      ? document.getElementById(`letter-${id}-${side}`) ?? document.getElementById(`letter-${id}-row`)
      : null;
    const canFocus = focus && this.focused && this.canFocus();
    if (!anchor) {
      panel.scrollTop = 0;
      if (canFocus) panel.focus({ preventScroll: true });
      return true;
    }
    // Reveal the row before measuring, even when offscreen rows skip layout.
    anchor.scrollIntoView({ block: "nearest" });
    const height = panel.clientHeight;
    if (height > 0) {
      const rect = anchor.getBoundingClientRect();
      // A tall article only needs its heading and nearby controls in view.
      const visibleHeight = Math.min(rect.height, 80);
      const margin = 8;
      const restoredOffset = Math.max(margin, Math.min(offset, height - margin - visibleHeight));
      panel.scrollTop += rect.top - panel.getBoundingClientRect().top - restoredOffset;
    }
    if (canFocus) anchor.focus({ preventScroll: true });
    return true;
  }

  focusAfterCancel() {
    // Closing a dialog can already have restored the row used for keyboard navigation.
    if (!document.activeElement?.matches('nav [role="treeitem"]')) this.focus();
  }

  focus(target: "terminal" | "pane" | "imagePath" = "terminal") {
    if (target === "imagePath" && this.openingImage && !this.confirm) {
      document.getElementById("image-path")?.focus();
      return;
    }
    if (!this.canFocus()) return;
    if (target === "pane" && this.view) {
      document.getElementById("side")?.focus();
      return;
    }
    if (!this.active) return;
    const tab = this.sessions.get(this.active.id);
    if (tab) tab.display?.terminal.focus();
    else if (this.active.kind === "notices") document.getElementById("notices")?.focus();
    else document.getElementById("start")?.focus();
  }

  private canFocus() {
    return !this.editing && !this.creating && !this.configuring && !this.confirm && !this.openingImage &&
      !this.reviews.visible && !document.querySelector("dialog[open]");
  }

  attention() {
    const target = this.nextAttention;
    if (!target) return;
    if (this.visited.has(target.id)) this.visited.clear();
    else if (this.active) this.visited.add(this.active.id);
    this.visited.add(target.id);
    this.showTab(target.id, true);
  }

  newGroup() {
    const id = this.nextGroup++;
    this.layout.groups.push({ id, name: this.words.defaultGroup(id), autoName: true, collapsed: false, tabs: [] });
    this.editing = this.layout.groups.at(-1);
  }

  private confirmation(message: (words: Messages) => string, action: (words: Messages) => string,
                       accept: () => void): Confirmation {
    const ws = this;
    return {
      get message() { return message(ws.words); },
      get action() { return action(ws.words); },
      accept,
    };
  }

  async askPaste(tab: Tab, text: string, runs: boolean) {
    if (this.quitting) return false;
    // A shell that is still starting can delay the paste until the user does something else.
    if (this.active?.id !== tab.key.id || !this.canFocus()) {
      this.reportOperation({ key: "pasteDropped" });
      return false;
    }
    const { lines, detail, shortened } = pastePreview(text);
    const trailingBreak = text.endsWith("\r") || text.endsWith("\n");
    return new Promise<boolean>(answer => {
      const question = this.confirmation(
        words => words.confirmPaste(lines, trailingBreak) + (runs ? words.pasteMayRun : ""),
        words => words.paste,
        () => {
          answer(true);
          void tick().then(() => this.focus());
        },
      );
      question.cancel = () => answer(false);
      question.detail = detail;
      question.shortened = shortened;
      this.confirm = question;
    });
  }

  deleteGroup(group: Group) {
    const to = neighbour(this.layout, group);
    if (!to) return;
    const accept = () => {
      removeGroup(this.layout, group);
      if (this.search.scope === `group:${group.id}`) this.search.set({ scope: "all" });
      void tick().then(() => this.focus());
    };
    if (group.tabs.length) this.confirm = this.confirmation(
      words => words.confirmDeleteGroup(group.name, group.tabs.length, to.name),
      words => words.moveAndDelete, accept,
    );
    else accept();
  }

  newTab(group = this.current) {
    if (this.quitting || this.confirm) return;
    this.creating = { group };
  }

  async loadDistributions() {
    this.distributionsFailed = false;
    try { this.distributions = await ipc.distributions(); }
    catch { this.distributionsFailed = true; }
  }

  places() {
    return this.tabs.filter(t => t.kind !== "notices").map(t => placeOf(t, this.sessions.get(t.id)));
  }

  async checkPlace({ shell, directory }: Profile, reported = false) {
    const checked = await ipc.checkFolder({ shell, directory }, reported);
    if (shell === "wsl") this.defaultWsl = checked.shell;
    return checked;
  }

  // Without a usable place, the dialog starts with the closest one.
  private profilePlace({ shell, directory }: Preset): { place: Place; usable: boolean; problem?: OperationMessage } {
    const start = this.settings.new_tab;
    if (directory) return { place: { shell: shell ?? start.shell, directory }, usable: true };
    const entry = this.active;
    const tab = entry && this.sessions.get(entry.id);
    const own = tab?.shell ?? entry?.shell;
    const other = shell && own && environment(shell) !== environment(own);
    if (!entry || entry.kind === "notices" || other) {
      const target = shell ?? start.shell;
      return {
        place: { shell: target, directory: environment(target) === environment(start.shell) ? start.directory : "~" },
        usable: false, problem: other && entry?.kind !== "notices" ? { key: "otherEnvironment" } : undefined,
      };
    }
    const place = {
      shell: shell ?? own!, directory: tab?.cwd ?? entry.directory,
      reported: !!tab && (!tab.stale || tab.cwd !== entry.directory),
    };
    return tab?.stale ? { place, usable: false, problem: { key: "folderUnknown" } } : { place, usable: true };
  }

  profileDescription(preset: Preset) {
    const { place, usable } = this.profilePlace(preset);
    const folder = usable ? place.directory : this.words.startDirectory + "…";
    return [preset.command, this.shellLabel(place.shell), folder].filter(Boolean).join(" · ");
  }

  async openProfile(preset: Preset) {
    if (this.openingProfile || this.quitting || this.confirm || this.creating) return;
    const group = this.current;
    const { place, usable, problem } = this.profilePlace(preset);
    if (!usable) {
      this.creating = { group, preset, place, problem };
      return;
    }
    let checked: Checked | undefined;
    let refusal: string | undefined;
    this.openingProfile = true;
    try { checked = await this.checkPlace(place, place.reported); }
    catch (error) { refusal = String(error); }
    this.openingProfile = false;
    const { shell, directory } = place;
    if (!this.layout.groups.includes(group)) this.reportOperation({ key: "groupRemoved" });
    else if (this.quitting || this.confirm || this.creating) this.reportOperation({ key: "retryProfile" });
    else if (checked && !checked.undecided) {
      this.open({ shell, directory, command: preset.command, name: preset.name, icon: preset.icon }, checked, group);
    } else if (this.canFocus()) this.creating = { group, preset, place, problem: refusal, checked };
    else if (refusal !== undefined) this.report(refusal);
    else this.reportOperation({ key: "retryProfile" });
  }

  // The caller has asked the user if the place is undecided.
  open(launch: Launch, checked: Checked, group: Group, trusted?: boolean) {
    if (!this.layout.groups.includes(group)) throw new OpenTabError("groupRemoved", this.words);
    // The folder can disappear while the user answers. WSL would then start in another one.
    const id = this.create({ ...launch, directory: checked.directory }, group, checked);
    if (id === undefined) throw new OpenTabError("retryOpen", this.words);
    void this.remember(checked, trusted);
    return id;
  }

  private async remember({ shell, directory, undecided }: Checked, trusted?: boolean) {
    const decision = undecided && trusted !== undefined ? { path: undecided.path, trusted } : undefined;
    try { await ipc.rememberFolder(shell, directory, decision); }
    catch (error) { this.report(error); }
    if (decision) this.askGitAgain();
  }

  private create(launch: Launch, group: Group, checked?: Checked, inherited?: string, at = group.tabs.length) {
    if (this.quitting || this.confirm) return;
    const entry = { ...launch, id: this.nextId++, name: launch.name?.trim() || shellName(launch.shell) };
    group.tabs.splice(at, 0, entry);
    this.select(entry.id);
    this.saver?.changed(this.layout);
    // Keep the layout's reactive entry so the validated directory is saved.
    this.sessions.start(group.tabs[at]!, undefined, checked, inherited);
    return entry.id;
  }

  openNotices() {
    this.letters.selected = false;
    this.letters.retry();
    const existing = this.tabs.find(t => t.kind === "notices");
    if (existing) return this.select(existing.id);
    const id = this.nextId++;
    this.current.tabs.push({ id, kind: "notices", name: this.words.defaultNoticesName, autoName: true,
      shell: "powershell", directory: "~" });
    this.select(id);
  }

  repeat(group = this.current, source = this.active, duplicate = false) {
    if (source?.kind === "notices") source = undefined;
    const { directory } = source ?? this.settings.new_tab;
    const live = source && this.sessions.get(source.id);
    const shell = live?.shell ?? source?.shell ?? this.settings.new_tab.shell;
    const cwd = live?.repeatDirectory;
    const at = duplicate && source ? group.tabs.indexOf(source) + 1 : undefined;
    const icon = duplicate ? source?.icon : undefined;
    return this.create({ shell, directory, icon }, group, undefined, cwd === directory ? undefined : cwd, at);
  }

  duplicate(source = this.active) {
    if (!source || source.kind === "notices") return;
    const group = containing(this.layout, source.id);
    if (group) return this.repeat(group, source, true);
  }

  start(entry: Entry, selectTab = true) {
    if (!this.sessions.canStart(entry) || this.quitting || this.confirm) return;
    this.sessions.start(entry);
    if (selectTab) this.select(entry.id);
  }

  async startAll(group: Group) {
    for (const tab of group.tabs) this.start(tab, false);
    await tick();
    this.focus();
  }

  private async background(tabs: Tab[]) {
    if (!tabs.length) return new Set<number>();
    const keys = tabs.map(tab => tab.key);
    try { return new Set(await ipc.background(this.sessions.epoch, keys)); }
    catch { return new Set(keys.map(key => key.id)); }
  }

  async close(entry: Entry) {
    if (this.quitting || this.confirm) return;
    const tab = this.sessions.get(entry.id);
    if (tab && this.checkingClose.has(tab)) return;
    const current = () => this.tabs.some(t => t.id === entry.id) && this.sessions.get(entry.id) === tab;
    const accept = () => {
      if (!current()) return;
      this.notices.closeTab(entry.id);
      this.dismiss(entry.id);
      this.previews.forget(entry.id);
      this.visited.delete(entry.id);
      if (entry.kind === "notices") this.letters.resetView();
      const previous = this.layout.active;
      remove(this.layout, entry.id);
      this.search.selectionChanged();
      this.seen();
      if (tab) void this.sessions.close(tab).catch(e => this.reportOperation({ key: "terminalCloseFailed", detail: String(e) }));
      if (this.layout.active !== previous) this.afterSelection(this.layout.active, true, false);
      else {
        const selection = this.selection;
        void tick().then(() => {
          if (!this.stopped && this.selection === selection) this.focus();
        });
      }
    };
    let work = false;
    if (tab && !tab.exited && !tab.busy) {
      const check = this.background([tab]);
      this.checkingClose.set(tab, check);
      work = (await check).has(entry.id);
      if (this.checkingClose.get(tab) !== check) return;
      this.checkingClose.delete(tab);
      if (!current()) return;
    }
    if (tab && !tab.exited && (tab.busy || work)) this.confirm ??= this.confirmation(
      words => words.confirmCloseTab(entry.name),
      words => words.endAndClose, accept,
    );
    else accept();
  }

  restartToUpdate() {
    return this.requestExit(ipc.restartToUpdate, true);
  }

  async windowClose(id: number, connected: Promise<void>, destroy: () => Promise<void>) {
    // A reloaded page knows nothing about running programs until attach succeeds.
    // Leave a failed or stalled attach to the native timeout dialog.
    await connected;
    if (this.ready && !this.stopped && await ipc.acknowledgeClose(id)) await this.requestExit(destroy);
  }

  private poll: typeof ipc.poll = async (epoch, lastBatch, totals) => {
    const release = this.exitRelease;
    if (release?.epoch !== epoch) return ipc.poll(epoch, lastBatch, totals);
    // A response means Rust handled the idempotent release before reading output.
    const buffer = await ipc.poll(epoch, lastBatch, totals, release.sequence);
    if (this.exitRelease === release) this.exitRelease = undefined;
    return buffer;
  };

  private async setExitAccepted(accepted: boolean) {
    const change = { epoch: this.sessions.epoch, sequence: ++this.exitSequence };
    this.exitRelease = accepted ? undefined : change;
    if (accepted) {
      this.exitAccepted = true;
      for (const { queue } of this.toasts.values()) {
        for (const [group, queued] of queue) if (queued) queue.delete(group);
      }
    }
    let timer: ReturnType<typeof setTimeout> | undefined;
    try {
      await Promise.race([
        ipc.setExitAccepted(change.epoch, change.sequence, accepted).then(() => {
          if (this.exitRelease === change) this.exitRelease = undefined;
        }),
        new Promise<void>(resolve => { timer = setTimeout(resolve, 1000); }),
      ]);
    } catch {
      // Saving and exiting must still work if the notification command is unavailable.
    } finally { clearTimeout(timer); }
    const current = !this.stopped && change.epoch === this.sessions.epoch && change.sequence === this.exitSequence;
    if (!accepted && current) {
      this.exitAccepted = false;
      if (this.exitRelease === change) this.notificationError();
    }
    return current;
  }

  async requestExit(finish: () => Promise<void>, update = false) {
    if (this.quitting || this.confirm) return;
    const epoch = this.sessions.epoch;
    const current = () => !this.stopped && epoch === this.sessions.epoch;
    // Exit covers these tabs even if the user cancels before their checks finish.
    this.checkingClose.clear();
    const exit = () => {
      if (!current()) return;
      void finish().catch(async e => {
        if (!current() || !await this.setExitAccepted(false)) return;
        this.report(e);
        await tick();
        this.focus();
      });
    };
    const accept = async () => {
      if (!current() || !await this.setExitAccepted(true)) return;
      try { await this.saver?.flush(this.layout); exit(); }
      catch {
        if (!current() || !await this.setExitAccepted(false)) return;
        this.confirm = this.confirmation(
          words => update ? words.confirmUnsavedUpdate : words.confirmUnsavedExit,
          words => update ? words.updateWithoutSaving : words.exitWithoutSaving,
          async () => { if (current() && await this.setExitAccepted(true)) exit(); },
        );
      }
    };
    const tabs = this.sessions.tabs.filter(tab => !tab.exited);
    this.checkingExit = true;
    let work: Set<number>;
    try { work = await this.background(tabs); }
    finally { this.checkingExit = false; }
    if (this.confirm || !current()) return;
    const open = this.sessions.tabs.filter(tab => !tab.exited);
    const count = open.filter(tab => tab.busy || !tabs.includes(tab) || work.has(tab.key.id)).length;
    const unsaved = !!this.configuring?.unsaved?.();
    if (count || unsaved || (update && open.length)) {
      this.confirm = this.confirmation(
        words => (unsaved ? words.settingsLost : "") + (count ? words.runningTabs(count) : "") + (update ? words.confirmUpdate : words.confirmExit),
        words => update ? words.closeAndUpdate : words.closeAll, accept,
      );
    } else await accept();
  }

  // A dialog or a tab can move focus to Start or the terminal on the first press.
  private activationTargets = new Map<string, WeakRef<EventTarget>>();

  key = (e: KeyboardEvent) => {
    const clicked = this.clickedTab;
    if (clicked && !["Control", "Shift", "Alt"].includes(e.key)) this.clearClick();
    if ((e.key === "Enter" || e.key === " ") && e.target && !e.isComposing && e.keyCode !== 229) {
      const first = this.activationTargets.get(e.key);
      if (!e.repeat) this.activationTargets.set(e.key, new WeakRef(e.target));
      else if (first && first.deref() !== e.target) {
        e.preventDefault();
        e.stopPropagation();
        return;
      }
    }
    if (e.key === "Escape" && !e.isComposing && e.keyCode !== 229 && this.view &&
        document.activeElement?.closest("#side") && !document.querySelector("dialog[open]")) {
      e.preventDefault();
      e.stopPropagation();
      this.closeView();
      return;
    }
    const name = keyName(e);
    if (clicked && clicked === this.active && !e.repeat && sidebarAction(this.keymap, name) === "rename" &&
        this.ready && !this.quitting && this.canFocus()) {
      e.preventDefault();
      e.stopPropagation();
      this.editing = clicked;
      return;
    }
    const action = globalAction(this.keymap, name);
    if (!action || !this.ready || this.quitting || this.confirm || this.creating ||
        this.editing || this.openingImage || document.querySelector("dialog[open]")) return;
    e.preventDefault();
    e.stopPropagation();
    if (e.repeat && (action === "new_tab" || action === "duplicate_tab" || action === "close_tab")) return;
    if (action === "new_tab") this.newTab();
    else if (action === "duplicate_tab") this.duplicate();
    else if (action === "open_image") this.chooseImage();
    else if (action === "search") this.show("search");
    else if (action === "close_tab") { if (this.active) this.close(this.active); }
    else if (action === "next_attention") this.attention();
    else if (action === "reset_text") this.size = undefined;
    else if (action === "larger_text" || action === "smaller_text") {
      this.size = Math.max(6, Math.min(96, this.font.font_size + (action === "larger_text" ? 1 : -1)));
    } else if (this.active) {
      const step = action === "next_tab" ? 1 : action === "previous_tab" ? -1 : 0;
      const index = step ? (this.tabs.indexOf(this.active) + step + this.tabs.length) % this.tabs.length
        : Number(action.slice("tab_".length)) - 1;
      const tab = this.tabs[index];
      if (tab) this.select(tab.id);
    }
  };
}
