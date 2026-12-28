import { tick } from "svelte";
import { SvelteSet } from "svelte/reactivity";
import { ipc, type Checked, type CommitReport, type Directory, type Location,
  type Shell, type Status, type Toast, type Update } from "./ipc";
import { Letters, type Letter, type LetterSide } from "./letters.svelte";
import { noticeLabel, Notices, type Notice } from "./notices.svelte";
import { tidy } from "./notice-text";
import { classifyTarget, isCommitToken } from "./links";
import { Previews } from "./preview.svelte";
import { Search } from "./search.svelte";
import { Sessions, type Actions, type Notification, type Tab } from "./sessions.svelte";
import { label, next } from "./attention";
import { defaults, type Preset, type Settings, type SettingsWarning } from "./settings";
import type { Section } from "./settings-form.svelte";
import { restore, Saver } from "./layout";
import { containing, entries, initial, neighbour, remove, removeGroup, select, shellName, translateNames,
  type Entry, type Group, type Launch, type Layout, type Profile } from "./model";
import { environment, placeOf, type Place } from "./places";
import { createKeymap, globalAction, keyName, type Action, type KeyProblem } from "./keys";
import { displayText, isLocalizedText, startupLanguage, messages, textIdentity,
  type DisplayText, type Language, type LanguagePreference, type Messages } from "./language";
import { OpenTabError, operationTabName, operationText, type OperationMessage } from "./operation-message";

type Confirmation = { message: string; action: string; accept: () => void; cancel?: () => void; detail?: string;
  place?: string; note?: string };
// What the dialog starts with. checked: it begins with the question about trust.
type NewTab = { group: Group; preset?: Preset; place?: Place; checked?: Checked; problem?: string | OperationMessage };
// field: the field of the key for the AI gets the focus.
type Configuring = { section: Section; field?: "key"; unsaved?: () => boolean };
type Tool = "search" | "git" | "commit";
type CommitRequest = {
  tab: Tab; location: Location; directory: Directory; revision: number; exited: boolean; stale: boolean;
  token: string; report?: CommitReport;
};
export type View = Tool | "image";
type Alert = { id: string; text: string };
type AlertMessage = { id: string; contents: DisplayText } | { id: string; operation: OperationMessage };
type AlertSource = "message" | "startup" | "layout" | "language";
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
    auto_update: true, ai: null, keys: {}, errors: [],
  });
  keymap = $derived(createKeymap(this.settings.keys));
  size = $state<number>();
  font = $derived({ ...this.settings.terminal, font_size: this.size ?? this.settings.terminal.font_size });
  sessions = new Sessions(this);
  notices = new Notices();
  tabs = $derived(entries(this.layout));
  active = $derived(this.tabs.find(t => t.id === this.layout.active));
  private visited = new SvelteSet<number>();
  nextAttention = $derived(next(this.tabs, this.active, t => this.sessions.get(t.id), t => this.visited.has(t.id)));
  current = $derived(containing(this.layout, this.layout.active) ?? this.layout.groups[0]!);
  ready = $state(false);
  pendingUpdate = $state.raw<Update | null>(null);
  update = $derived(this.ready && this.settings.auto_update ? this.pendingUpdate : null);
  quitting = $state(false);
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
  private writing = new Set<number>();
  private writingState = { failed: false };
  private toasts = new Map<number, Toast | null>();
  // If a queued state is cancelled, only an unseen message may stay in Windows.
  private sending = new Map<number, "message" | "remove" | "empty">();
  private notified = new Map<number, Status | "message">();
  private readError: SettingsWarning | null = null;
  private stopped = false;

  report = (reason: unknown) => { this.reportWarning(String(reason)); };

  reportWarning = (contents: DisplayText, source: AlertSource = "message") => {
    this.addAlert({ id: source + ":" + textIdentity(contents), contents });
  };

  reportOperation(operation: OperationMessage) {
    this.addAlert({ id: "operation:" + JSON.stringify(operation), operation });
  }

  private addAlert(alert: AlertMessage) {
    if (!this.alertMessages.some(message => message.id === alert.id)) {
      this.alertMessages = [...this.alertMessages, alert];
    }
  }

  letters = new Letters();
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
  private commitRequest = $state.raw<CommitRequest>();
  commit = $derived(this.commitRequest && this.commitCurrent(this.commitRequest) ? this.commitRequest : undefined);
  private visibleTool = $derived(this.tool === "commit" && !this.commit ? undefined : this.tool);
  view = $derived<View | undefined>(this.picture && (!this.visibleTool || this.front.has(this.picture.tab))
    ? "image" : this.visibleTool);

  dismissAlert(alert: Alert) {
    if (alert.id === lettersAlertId) this.letters.error = undefined;
    else this.alertMessages = this.alertMessages.filter(message => message.id !== alert.id);
  }

  follow(tab: Tab, location: Location, candidates: string[], osc: boolean, commit?: true) {
    if (this.active?.id !== tab.key.id) return;
    const target = candidates[0]!;
    if (commit && !osc) {
      const expectedRoot = location.root ?? tab.git.commitLocation(location).root;
      void this.openCommit(tab, { ...location, root: expectedRoot }, target);
      return;
    }
    const kind = classifyTarget(target);
    if (kind === "web") {
      void ipc.openWeb(target).catch(this.report);
    } else if (kind === "refused" || (osc && kind === "relative" && /^[a-z][a-z0-9+.-]*:/i.test(target))) {
      this.reportOperation({ key: "refusedLink" });
    } else {
      void this.openImage(location, candidates).catch(this.report);
    }
  }

  private commitCurrent({ tab, location, directory, revision, exited, stale, report }: CommitRequest) {
    if (this.stopped || this.active?.id !== tab.key.id || this.sessions.get(tab.key.id) !== tab ||
        location.epoch !== this.sessions.epoch || location.key.id !== tab.key.id ||
        location.key.generation !== tab.key.generation || tab.git.contextRevision !== revision ||
        tab.git.directory !== directory || tab.exited !== exited || tab.stale !== stale) return false;
    const known = tab.git.commitLocation(location).root;
    if (location.root !== undefined && known !== location.root) return false;
    return !known || report?.kind !== "commit" || report.root === known;
  }

  private async openCommit(tab: Tab, location: Location, token: string) {
    if (this.quitting || !isCommitToken(token)) return;
    const request: CommitRequest = {
      tab, location, token, directory: tab.git.directory, revision: tab.git.contextRevision,
      exited: tab.exited, stale: tab.stale,
    };
    if (!this.commitCurrent(request)) return;
    this.commitRequest = request;
    this.tool = "commit";
    this.front.clear();
    this.search.close();
    let report: CommitReport;
    try { report = request.exited ? { kind: "unavailable" } : await ipc.gitCommit(location, token); }
    catch { report = { kind: "failed" }; }
    if (this.commitRequest !== request) return;
    if (!this.commitCurrent(request) || this.view !== "commit") {
      this.clearCommit();
      return;
    }
    if (report.kind === "commit" && (!report.id.toLowerCase().startsWith(token.toLowerCase()) ||
      (location.root !== undefined && report.root !== location.root))) report = { kind: "unavailable" };
    this.commitRequest = { ...request, report };
  }

  private clearCommit() {
    this.commitRequest = undefined;
    if (this.tool === "commit") this.tool = undefined;
  }

  openFolder(tab: Tab) {
    void ipc.openFolder(tab.git.location()).catch(this.report);
    this.focus();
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
      place: root,
      accept: () => {
        void this.setTrust(location, root, true);
        void tick().then(() => this.focus());
      },
    };
  }

  stopTrusting(tab: Tab) {
    const root = tab.git.repo?.root;
    if (root) void this.setTrust(tab.git.location(), root, false);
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
      if (this.picture?.tab === location.key.id && this.tool === "commit" && !this.commit?.report) this.clearCommit();
      this.front.add(location.key.id);
    }
    return opened;
  }

  show(view: View) {
    if (view === "image") {
      if (this.picture) {
        if (this.tool === "commit" && !this.commit?.report) this.clearCommit();
        this.front.add(this.picture.tab);
      }
      return;
    }
    if (view === "commit") {
      if (this.commit) this.front.clear();
      return;
    }
    this.clearCommit();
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
    if (this.active) this.sessions.get(this.active.id)?.git.request();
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
      this.clearCommit();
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
    if (!settings.enabled) for (const id of this.notified.keys()) this.dismiss(id);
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
    this.configuring ??= { section, field };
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
      this.notices.restore(attached.epoch, data.notices);
      for (const old of attached.sessions) {
        const id = old.key.id;
        this.sessions.start(this.tabs.find(t => t.id === id)!, old);
        const state = this.notices.list.find(n => n.tab === id && n.state);
        const latest = this.notices.list.find(n => n.tab === id);
        // A later message can replace a completion, but never a request or error.
        this.notified.set(id, "message");
        if (state?.unread && state.status === old.state && !(old.exited && old.state === "blocked")) {
          this.sessions.get(id)!.stateNotice = state.id;
          if (old.state !== "done" || latest === state) this.notified.set(id, old.state);
        }
      }
      for (const n of this.notices.list) this.nextId = Math.max(this.nextId, n.tab + 1);
      this.saver = new Saver(attached.epoch, error => this.reportWarning(error, "layout"));
      this.seen();
      await this.sessions.connect();
      this.ready = true;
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
    try {
      await this.saver?.flush().catch(() => {});
      const updated = await ipc.settings();
      if (updated) this.apply(updated, null);
      else if (this.readError !== null) this.replaceWarnings(this.settings.errors, null);
    } catch (e) {
      this.replaceWarnings(this.settings.errors, isLocalizedText(e) ? e : String(e));
    } finally { this.checking = false; }
  }

  stop() {
    this.stopped = true;
    clearInterval(this.interval);
    clearInterval(this.gitInterval);
    this.letters.stop();
    this.clearCommit();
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
    this.sessions.get(id)?.seen(explicit);
    this.notices.read(id, explicit);
    this.dismiss(id);
  }

  readAllNotices() {
    // A recorded result can outlive its entry in the bounded history.
    for (const tab of this.sessions.tabs) {
      if (typeof tab.stateNotice === "number") tab.stateNotice = undefined;
    }
    for (const id of this.notified.keys()) this.dismiss(id);
    this.notices.read();
  }

  stateChanged(tab: Tab) {
    const id = tab.key.id;
    this.visited.delete(id);
    const owner = this.notified.get(id);
    if (owner && owner !== "message" && (owner !== tab.state || tab.exited)) this.cancelState(id);
  }

  notificationError = () => {
    if (this.noticeFailed) return;
    this.noticeFailed = true;
    this.reportOperation({ key: "noticesFailed" });
  };

  private notice(id: number, value: Toast | null) {
    // A fast producer can change state faster than Windows displays toasts.
    this.toasts.set(id, value);
    if (!this.sending.has(id)) void this.sendNotices(id);
  }

  private async sendNotices(id: number) {
    while (this.toasts.has(id)) {
      const value = this.toasts.get(id) ?? null;
      this.toasts.delete(id);
      const owner = this.notified.get(id);
      if (value && owner === "done" && this.focused) {
        this.cancelState(id);
        continue;
      }
      this.sending.set(id, !value ? "empty" : owner === "message" ? "message" : "remove");
      try { await ipc.notice(id, value); }
      catch {
        this.sending.set(id, "empty");
        if (!this.toasts.has(id)) this.notified.delete(id);
        this.notificationError();
      }
    }
    this.sending.delete(id);
  }

  notify(tab: Tab, notice: Notification) {
    const entry = this.tabs.find(t => t.id === tab.key.id);
    if (!entry) return;
    const { state, status, kind, heading } = notice;
    const unread = !notice.seen && !this.looking(entry.id);
    const text = notice.text ?? (this.settings.agent_text ? notice.agentText : undefined);
    const added = this.notices.add({
      tab: entry.id, name: entry.name, label: notice.label,
      text: text ?? "", unread, state, status, kind, heading,
    });
    if (state) {
      if (tab.stateNotice !== "pending") return;
      tab.stateNotice = unread ? added.id : undefined;
    }
    if (!unread || !this.settings.enabled || this.quitting) return;
    const owner = this.notified.get(entry.id);
    if (!state && (owner === "blocked" || owner === "error")) return;
    const quiet = state && tab.state === "done" && (notice.focused || this.focused);
    if (text && notice.answer && this.settings.ai && this.settings.agent_text && !this.writing.has(entry.id)) {
      void this.writeNotice(added, notice.answer, quiet);
    } else if (!quiet) this.showNotice(tab, added);
  }

  private async writeNotice(entry: Notice, answer: string, quiet: boolean) {
    this.writing.add(entry.tab);
    const state = this.writingState;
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
    if (quiet || this.focused || !this.settings.enabled || this.quitting || this.stopped) return;
    const tab = this.sessions.get(entry.tab);
    if (tab?.stateNotice === entry.id && this.notices.list.find(n => n.tab === entry.tab)?.id === entry.id) {
      this.showNotice(tab, entry, generated);
    }
  }

  private showNotice(tab: Tab, entry: Notice, generated?: string) {
    const title = generated ? this.words.generatedNotice : entry.state ? label(tab, this.locale) : noticeLabel(entry, this.locale);
    const body = generated || entry.text || this.notices.latestText(entry.tab);
    this.notified.set(entry.tab, entry.state ? tab.state : "message");
    this.notice(entry.tab, { lines: [entry.name, title, body ?? ""].filter(Boolean) });
  }

  private cancelState(id: number) {
    if (this.sending.get(id) !== "message") return this.dismiss(id);
    this.toasts.delete(id);
    this.notified.set(id, "message");
  }

  private dismiss(id: number) {
    if (!this.notified.delete(id)) return;
    const prior = this.sending.get(id);
    if (prior === "message") this.sending.set(id, "remove");
    if (prior === "empty") this.toasts.delete(id);
    else this.notice(id, null);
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

  select(id: number, focus = true) {
    this.visited.clear();
    this.showTab(id, focus);
  }

  openLetterTab(letter: Letter, side: LetterSide, button: HTMLButtonElement) {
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
    if (this.commitRequest && this.commitRequest.tab.key.id !== id) this.clearCommit();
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
    return !this.editing && !this.creating && !this.configuring && !this.confirm && !this.openingImage && !document.querySelector("dialog[open]");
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
    const lines = text.split(/\r\n|\n|\r/);
    if (!lines.at(-1)) lines.pop();
    return new Promise<boolean>(answer => {
      const question = this.confirmation(
        words => words.confirmPaste(lines.length) + (runs ? words.pasteMayRun : ""),
        words => words.paste,
        () => {
          answer(true);
          void tick().then(() => this.focus());
        },
      );
      question.cancel = () => answer(false);
      question.detail = lines.slice(0, 5).join("\n") + (lines.length > 5 ? "\n…" : "");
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
      this.open({ shell, directory, command: preset.command, name: preset.name }, checked, group);
    } else if (this.canFocus()) this.creating = { group, preset, place, problem: refusal, checked };
    else if (refusal !== undefined) this.report(refusal);
    else this.reportOperation({ key: "retryProfile" });
  }

  // The caller has asked the user if the place is undecided.
  open(launch: Launch, checked: Checked, group: Group, trusted?: boolean) {
    if (!this.layout.groups.includes(group)) throw new OpenTabError("groupRemoved", this.words);
    // The folder can disappear while the user answers. WSL would then start in another one.
    const id = this.create({ ...launch, directory: checked.directory }, group, !checked.undecided);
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

  private create(launch: Launch, group: Group, validated: boolean, inherited?: string, at = group.tabs.length) {
    if (this.quitting || this.confirm) return;
    const entry = { ...launch, id: this.nextId++, name: launch.name?.trim() || shellName(launch.shell) };
    group.tabs.splice(at, 0, entry);
    this.select(entry.id);
    this.saver?.changed(this.layout);
    // Keep the layout's reactive entry so the validated directory is saved.
    this.sessions.start(group.tabs[at]!, undefined, validated, inherited);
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

  repeat(group = this.current, source = this.active, at?: number) {
    if (source?.kind === "notices") source = undefined;
    const { shell, directory } = source ?? this.settings.new_tab;
    const cwd = source && this.sessions.get(source.id)?.repeatDirectory;
    return this.create({ shell, directory }, group, false, cwd === directory ? undefined : cwd, at);
  }

  duplicate(source = this.active) {
    if (!source || source.kind === "notices") return;
    const group = containing(this.layout, source.id);
    if (group) return this.repeat(group, source, group.tabs.indexOf(source) + 1);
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
      this.notices.read(entry.id);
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

  async requestExit(finish: () => Promise<void>, update = false) {
    if (this.quitting || this.confirm) return;
    // Exit covers these tabs even if the user cancels before their checks finish.
    this.checkingClose.clear();
    const exit = () => {
      this.quitting = true;
      void finish().catch(async e => {
        this.quitting = false;
        this.report(e);
        await tick();
        this.focus();
      });
    };
    const accept = async () => {
      this.quitting = true;
      try { await this.saver?.flush(this.layout); exit(); }
      catch {
        this.quitting = false;
        this.confirm = this.confirmation(
          words => update ? words.confirmUnsavedUpdate : words.confirmUnsavedExit,
          words => update ? words.updateWithoutSaving : words.exitWithoutSaving, exit,
        );
      }
    };
    const tabs = this.sessions.tabs.filter(tab => !tab.exited);
    this.quitting = true;
    const work = await this.background(tabs);
    this.quitting = false;
    if (this.confirm) return;
    const open = this.sessions.tabs.filter(tab => !tab.exited);
    const count = open.filter(tab => tab.busy || !tabs.includes(tab) || work.has(tab.key.id)).length;
    const unsaved = !!this.configuring?.unsaved?.();
    if (count || unsaved || (update && open.length)) {
      this.confirm = this.confirmation(
        words => (unsaved ? words.settingsLost : "") + (count ? words.runningTabs(count) : "") + (update ? words.confirmUpdate : words.confirmExit),
        words => update ? words.closeAndUpdate : words.closeAll, accept,
      );
    } else void accept();
  }

  key = (e: KeyboardEvent) => {
    if (e.key === "Escape" && !e.isComposing && e.keyCode !== 229 && this.view &&
        document.activeElement?.closest("#side") && !document.querySelector("dialog[open]")) {
      e.preventDefault();
      e.stopPropagation();
      this.closeView();
      return;
    }
    const action = globalAction(this.keymap, keyName(e));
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
