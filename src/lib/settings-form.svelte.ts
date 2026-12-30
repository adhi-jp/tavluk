import { agents } from "../../src-tauri/i18n/fixed.json";
import { ipc } from "./ipc";
import { displayText, isLocalizedText, type DisplayText, type LanguagePreference, type Messages } from "./language";
import { actions, allowedKey, createKeymap, defaultKeys, keyName, readKey, type Action } from "./keys";
import { linkKinds, maxSoundVolume, soundKinds, type Change, type Form, type InstalledFont, type OwnProfile, type SettingKey, type SettingValue } from "./settings";
import type { Workspace } from "./workspace.svelte";

export const sections = ["general", "terminal", "newTab", "profiles", "notifications", "agents", "links", "keys"] as const;
export type Section = typeof sections[number];

const settingKeys: SettingKey[] = [
  "app.font_families", "terminal.font_families", "terminal.font_size", "terminal.line_height", "terminal.scrollback",
  "new_tab.shell", "new_tab.directory", "notifications.enabled", "notifications.agent_text",
  "notifications.ai.url", "notifications.ai.model", "notifications.ai.timeout", "agents.messages", "agents.auto_send", "agents.early_messages",
  "agents.claude_scroll_speed", "agents.codex_scroll_speed", "agents.settings", "agents.replies", "agents.codex_questions",
  "update.auto", "links.codex_paths", "links.extensions", ...linkKinds.map(kind => `links.${kind}` as const),
  "notifications.sound_volume",
  ...soundKinds.map(kind => `notifications.sound_${kind}` as const),
];
export type FontKey = "app.font_families" | "terminal.font_families";
const fontKeys: FontKey[] = ["app.font_families", "terminal.font_families"];
export type NumberKey = "terminal.font_size" | "terminal.line_height" | "terminal.scrollback" | "notifications.ai.timeout" | "notifications.sound_volume";
export const ranges: Record<NumberKey, { from: number; to: number; digits: 0 | 1 }> = {
  "terminal.font_size": { from: 6, to: 96, digits: 0 },
  "terminal.line_height": { from: 1, to: 3, digits: 1 },
  "terminal.scrollback": { from: 0, to: 1_000_000, digits: 0 },
  "notifications.ai.timeout": { from: 1, to: 120, digits: 0 },
  "notifications.sound_volume": { from: 0, to: maxSoundVolume, digits: 0 },
};
const numbers = Object.keys(ranges) as NumberKey[];
const isNumber = (key: string): key is NumberKey => key in ranges;

const builtIns = [
  { name: agents.CLAUDE_DISPLAY_NAME, command: "claude" },
  { name: agents.CODEX_DISPLAY_NAME, command: "codex" },
];
type BuiltIn = typeof builtIns[number];
const fields = ["name", "command", "shell", "directory", "icon"] as const;
export type ProfileField = typeof fields[number];
// source: the profile in the file. A new one has none, nor has a built-in one that the user has not replaced.
export type Row = Record<ProfileField, string> & { id: number; builtIn?: BuiltIn; source?: OwnProfile };

// Values that have to change together count as one for a change from outside.
function group(key: SettingKey) {
  if (key.startsWith("new_tab.")) return "new_tab";
  return key === "notifications.ai.url" || key === "notifications.ai.model" ? "notifications.ai" : key;
}

function sectionOf(key: string): Section {
  const table = key.split(".")[0]!;
  if (table === "app" || table === "update") return "general";
  return table === "new_tab" ? "newTab" : table as Section;
}

export function settingNames(words: Messages): Record<SettingKey, string> {
  return { ...words.settingNames, "new_tab.shell": words.state.shell, "new_tab.directory": words.startDirectory };
}

export function actionName(words: Messages, action: Action) {
  return action.startsWith("tab_") ? words.nthTab(Number(action.slice("tab_".length)))
    : words.actions[action as keyof Messages["actions"]];
}

const same = (a: unknown, b: unknown) => JSON.stringify(a) === JSON.stringify(b);
const text = (error: unknown) => error instanceof Error ? error.message : String(error);

function content({ name, command, shell, directory, icon }: OwnProfile) {
  return { name, command, shell, directory, icon };
}

function isOwn({ builtIn, source, name, command, shell, directory, icon }: Row) {
  return !builtIn || !!source || name !== builtIn.name || command !== builtIn.command || !!shell || !!directory || !!icon;
}

// A field that the user left alone keeps the form that it has in the file.
function written(row: Row): OwnProfile {
  const value = (field: ProfileField) => {
    const before = row.source?.[field];
    return row[field] === (before ?? "") ? before : row[field].trim() || undefined;
  };
  return {
    ...row.source && { from: row.source.from },
    name: value("name") ?? "", command: value("command"), shell: value("shell"), directory: value("directory"), icon: value("icon"),
  };
}

export const maxExtensions = 256;

// A category uses a string for a built-in action. Each extension row
// stores the same action as a single item after the extension.
export function extensionAction([, ...items]: string[]) {
  const [mode] = items;
  return items.length === 1 && (mode === "windows" || mode === "none" || mode === "tavluk") ? mode : items;
}

function commandProblem([program, ...args]: string[], words: Messages) {
  if (!program || !/^[a-z]:[\\/][^:*?"<>|\p{Cc}]+\.exe$/iu.test(program)) return words.linkProgramError;
  if (args.length >= 64 || new TextEncoder().encode([program, ...args].join("")).length > 8192) return words.linkCommandLimit;
}

export class SettingsForm {
  section = $state<Section>("general");
  form = $state.raw<Form>();
  private failure = $state("");
  readonly error = $derived(this.form?.error ?? this.failure);
  private statusMessage = $state("");
  private keyError = $state.raw<DisplayText>();
  private languageError = $state.raw<DisplayText>();
  get message() {
    const { locale } = this.ws;
    return [this.statusMessage, this.keyError && displayText(this.keyError, locale),
      this.languageError && displayText(this.languageError, locale)].filter(Boolean).join("\n");
  }
  set message(value: string) { this.statusMessage = value; }
  question = $state<"discard" | "keyTarget" | "typedKey">();
  saving = $state(false);
  fonts = $state.raw<InstalledFont[]>();
  // Typed, but not in the list yet.
  typedFonts = $state<Partial<Record<FontKey, string>>>({});
  private chosenLanguage = $state<LanguagePreference>();
  get language() { return this.chosenLanguage ?? this.ws.language.preference; }
  set language(value: LanguagePreference) { this.chosenLanguage = value; }
  key = $state("");
  // The file got another address after the key was typed.
  private keyMoved = false;
  forgetKey = $state(false);
  // By the key of the setting, keys.<action> or profiles.<id of the row>.<field>.
  wrong = $state.raw<Record<string, string>>({});
  // What the user entered. A number stays as typed, null stands for the default.
  private edits = $state.raw<Record<string, SettingValue>>({});
  private rows = $state<Row[]>([]);
  editing = $state<number>();
  recording = $state<Action>();
  unusable = $state(false);
  private held?: string;
  private nextRow = 1;

  constructor(private readonly ws: Workspace, section: Section, private readonly close: () => void) {
    this.section = section;
  }

  async read() {
    try {
      this.adopt(await ipc.settingsForm());
      this.failure = "";
    } catch (error) { this.failure = text(error); }
  }

  async readFonts() {
    // Without the list, fonts can still be typed.
    try { this.fonts = await ipc.installedFonts(); } catch {}
  }

  value(key: SettingKey): SettingValue {
    const edit = this.edits[key];
    if (edit === null) return this.form!.defaults[key];
    return edit ?? this.form!.values[key];
  }

  list(key: SettingKey) {
    return [...new Set(this.value(key) as string[])];
  }

  // For the sample: a number that cannot be used does not count.
  number(key: NumberKey) {
    return this.validNumber(key) ?? Number(this.form!.values[key]);
  }

  validNumber(key: NumberKey) {
    if (this.form && !this.wrongNumber(key) && !this.wrong[key]) return Number(this.value(key));
  }

  set(key: SettingKey, value: SettingValue) {
    this.edits = { ...this.edits, [key]: value };
    this.clear(settingKeys.filter(other => group(other) === group(key)));
    if (key === "links.extensions") this.clear(Object.keys(this.wrong).filter(name => name.startsWith("links.extensions.")));
  }

  get extensions() { return this.value("links.extensions") as string[][]; }

  discardExtensions() {
    const { "links.extensions": _, ...others } = this.edits;
    this.edits = others;
    this.clear(Object.keys(this.wrong).filter(key => key === "links.extensions" || key.startsWith("links.extensions.")));
  }

  setExtension(index: number, row?: string[]) {
    const rows = [...this.extensions];
    if (row) rows[index] = row;
    else rows.splice(index, 1);
    this.set("links.extensions", rows);
  }

  addFont(key: FontKey) {
    const font = this.typedFonts[key]?.trim();
    if (!font) return;
    const list = this.list(key);
    if (!list.some(other => other.toLowerCase() === font.toLowerCase())) this.set(key, [...list, font]);
    this.typedFonts[key] = "";
  }

  private clear(keys: string[]) {
    this.wrong = Object.fromEntries(Object.entries(this.wrong).filter(([key]) => !keys.includes(key)));
  }

  private outgoing(key: SettingKey): SettingValue {
    const value = this.edits[key]!;
    if (isNumber(key) && typeof value === "string") return value.trim() ? Number(value) : NaN;
    if (key === "notifications.ai.url" || key === "notifications.ai.model") return (value as string).trim() || null;
    return value;
  }

  changed(key: SettingKey) {
    if (!this.form || this.edits[key] === undefined) return false;
    const value = this.outgoing(key);
    if (value === null) return this.form.set.includes(key);
    // An invalid setting shows its fallback. Explicitly typing that value repairs the file.
    return this.form.invalid.includes(key) || !same(value, this.form.values[key]);
  }

  // Whether the file will hold this setting.
  isSet(key: SettingKey) {
    return this.changed(key) ? this.edits[key] !== null : this.form!.set.includes(key);
  }

  private wrongNumber(key: NumberKey) {
    if (!this.changed(key)) return false;
    const { from, to, digits } = ranges[key];
    const value = this.outgoing(key) as number;
    return !(value >= from && value <= to) || (!digits && !Number.isInteger(value));
  }

  private problemOf(key: string) {
    if (!isNumber(key)) return this.ws.words.wrongValue;
    const { from, to, digits } = ranges[key];
    return this.ws.words.wrongNumber(from.toFixed(digits), to.toFixed(digits), !digits);
  }

  private readonly writtenKeys = $derived.by(() => {
    const keys: Record<string, string[]> = { ...this.form?.keys };
    for (const action of actions) {
      const edit = this.edits["keys." + action];
      if (edit === null) delete keys[action];
      else if (edit !== undefined) keys[action] = edit as string[];
    }
    return keys;
  });
  private readonly keymap = $derived(createKeymap(this.writtenKeys));

  // None if the action is not written, or in a way that brings back its default.
  private readKeys(action: Action, keys: Record<string, string[]>) {
    const names = keys[action]?.map(readKey);
    if (names?.every(name => name !== undefined && allowedKey(action, name))) return [...new Set(names as string[])];
  }

  private keysChanged(action: Action) {
    const edit = this.edits["keys." + action];
    if (!this.form || edit === undefined) return false;
    if (edit === null) return !!this.form.keys[action];
    return !same(edit, this.readKeys(action, this.form.keys));
  }

  // A double that already stood in the file is no reason to refuse other changes.
  private readonly doubles = $derived(this.keymap.problems.flatMap((problem): [Action, Action][] =>
    problem.kind === "double" && (this.keysChanged(problem.first) || this.keysChanged(problem.action))
      ? [[problem.first, problem.action], [problem.action, problem.first]] : []));

  keysOf(action: Action) {
    const { words } = this.ws;
    const own = this.readKeys(action, this.writtenKeys);
    const taken = own ? [] : defaultKeys[action].filter(name => this.keymap.owner(name) !== action);
    const others = new Set(this.doubles.filter(([one]) => one === action).map(([, other]) => other));
    return {
      names: own ?? this.keymap.keys[action],
      isSet: !!this.writtenKeys[action],
      doubles: [...others].map(other => words.sameKey(actionName(words, other))),
      taken: taken.map(name => words.takenDefault(name, actionName(words, this.keymap.owner(name)!))),
    };
  }

  setKeys(action: Action, names: string[] | null) {
    const { ["keys." + action]: _, ...others } = this.edits;
    this.edits = others;
    this.clear(["keys." + action]);
    const before = this.form!.keys[action];
    const unchanged = names === null ? !before : !before && same(names, this.keymap.keys[action]);
    if (!unchanged) this.edits = { ...others, ["keys." + action]: names };
  }

  addKey(action: Action, name: string) {
    this.setKeys(action, [...new Set([...this.keysOf(action).names, name])]);
  }

  removeKey(action: Action, name: string) {
    this.setKeys(action, this.keysOf(action).names.filter(other => other !== name));
  }

  record(action: Action) {
    this.recording = action;
    this.unusable = false;
  }

  keydown = (event: KeyboardEvent) => {
    if (this.ws.confirm || this.ws.iconEditor) return;
    const swallow = () => {
      event.preventDefault();
      event.stopImmediatePropagation();
    };
    if (!event.repeat) this.held = undefined;
    // A recorded key that stays down must not act on the page or the browser.
    else if (this.held === event.code) return swallow();
    const escape = event.key === "Escape" && !event.isComposing && event.keyCode !== 229;
    const action = this.recording;
    if (!action) {
      if (!escape) return;
      // Chromium lets a second Esc close a dialog without the event cancel.
      swallow();
      if (!event.repeat) this.dismiss();
      return;
    }
    const name = keyName(event);
    if (name === "Tab" || name === "Shift+Tab") {
      this.recording = undefined;
      return;
    }
    swallow();
    if (event.repeat || (!escape && !name)) return;
    if (name && !allowedKey(action, name)) {
      this.unusable = true;
      return;
    }
    this.held = event.code;
    this.recording = undefined;
    if (name) this.addKey(action, name);
  };

  // As in the menu: the built-in ones first.
  readonly profiles = $derived([
    ...builtIns.flatMap(({ name }) => this.rows.filter(row => row.builtIn?.name === name)),
    ...this.rows.filter(row => !row.builtIn),
  ]);
  private readonly ownProfiles = $derived(this.rows.filter(isOwn).map(written));
  private readonly profilesChanged = $derived(!!this.form && !same(
    this.ownProfiles.map(profile => [profile.from, content(profile)]),
    this.form.profiles.map(profile => [profile.from, content(profile)]),
  ));

  private row(profile: OwnProfile, more?: Pick<Row, "builtIn" | "source">): Row {
    const { name, command = "", shell = "", directory = "", icon = "" } = profile;
    return { id: this.nextRow++, name, command, shell, directory, icon, ...more };
  }

  isOwn(row: Row) { return isOwn(row); }

  setProfile(row: Row, field: ProfileField, value: string) {
    row[field] = value;
    // Whether a folder is right depends on the shell.
    this.clear([field, "directory"].map(name => `profiles.${row.id}.${name}`));
  }

  addProfile() {
    const row = this.row({ name: "" });
    this.rows.push(row);
    this.editing = row.id;
  }

  neighbour(row: Row, step: 1 | -1) {
    const movable = this.rows.filter(other => !other.builtIn);
    return movable[movable.indexOf(row) + step];
  }

  moveProfile(row: Row, step: 1 | -1) {
    const other = this.neighbour(row, step)!;
    const [from, to] = [this.rows.indexOf(row), this.rows.indexOf(other)];
    this.rows[from] = other;
    this.rows[to] = row;
  }

  removeProfile(row: Row) {
    this.rows.splice(this.rows.indexOf(row), 1);
  }

  restoreProfile(row: Row) {
    Object.assign(row, { ...row.builtIn, shell: "", directory: "", icon: "", source: undefined });
    this.clear(fields.map(field => `profiles.${row.id}.${field}`));
  }

  private loadProfiles(profiles: OwnProfile[]) {
    const rows = profiles.map(source => this.row(source, { source }));
    for (const builtIn of builtIns) {
      const own = rows.find(row => row.name.trim().toLowerCase() === builtIn.name.toLowerCase());
      if (own) own.builtIn = builtIn;
      else rows.push(this.row(builtIn, { builtIn }));
    }
    this.rows = rows;
    this.editing = undefined;
  }

  // The same profile can stand in another place of the file now.
  private findProfiles(profiles: OwnProfile[]) {
    const free = [...profiles];
    const take = (match: (profile: OwnProfile) => boolean) => {
      const index = free.findIndex(match);
      return index < 0 ? undefined : free.splice(index, 1)[0];
    };
    const rows = this.rows.filter(row => row.source);
    const found = rows.map(({ source }) => take(profile => same(content(profile), content(source!))));
    rows.forEach((row, i) => { row.source = found[i] ?? take(profile => profile.name === row.source!.name); });
  }

  private adopt(form: Form) {
    if (this.profilesChanged) this.findProfiles(form.profiles);
    else this.loadProfiles(form.profiles);
    // What was put back to the value of the file is no change of the user.
    this.edits = Object.fromEntries(Object.entries(this.edits).filter(([key]) =>
      key.startsWith("keys.") ? this.keysChanged(key.slice(5) as Action) : this.changed(key as SettingKey)));
    const before = this.form && this.address;
    this.form = form;
    if (this.key && before !== this.address) this.keyMoved = true;
    if (this.key && form.keySource === "file") {
      this.key = "";
      this.message = this.ws.words.keyFromFile;
    }
  }

  private readonly change = $derived.by((): Change | undefined => {
    if (!this.form) return;
    const values: Change["values"] = {};
    for (const key of settingKeys) if (this.changed(key)) values[key] = this.outgoing(key);
    for (const action of actions) if (this.keysChanged(action)) values["keys." + action] = this.edits["keys." + action]!;
    // All stamps, because a key for the AI depends on the address although it is no part of the file.
    const change: Change = { values, stamps: this.form.stamps };
    if (this.profilesChanged) change.profiles = this.ownProfiles;
    if (this.forgetKey || this.key) change.aiKey = this.forgetKey ? "" : this.key;
    if (Object.keys(values).length || change.profiles || change.aiKey !== undefined) return change;
  });
  private get languageChanged() { return this.language !== this.ws.language.preference; }

  get unsaved() {
    return !!this.change || this.languageChanged || fontKeys.some(key => this.typedFonts[key]?.trim());
  }

  get address() {
    const key = "notifications.ai.url";
    return (this.changed(key) ? this.outgoing(key) : this.form!.values[key]) as string | null;
  }
  get newAddress() { return this.changed("notifications.ai.url") ? this.address : null; }

  private findProblems() {
    const wrong: Record<string, string> = {};
    for (const key of numbers) if (this.wrongNumber(key)) wrong[key] = this.problemOf(key);
    const { words } = this.ws;
    for (const kind of linkKinds) {
      const key = `links.${kind}` as const;
      if (!this.changed(key)) continue;
      const action = this.value(key) as string | string[];
      const problem = Array.isArray(action) && commandProblem(action, words);
      if (problem) wrong[key] = problem;
    }
    if (this.changed("links.extensions")) {
      if (this.form?.invalid.includes("links.extensions")) wrong["links.extensions"] = words.linkExtensionUnreadable;
      const seen = new Set<string>();
      this.extensions.forEach((row, index) => {
        const name = row[0]!;
        const id = `links.extensions.${index}`;
        if (!/^[a-z0-9]+$/.test(name)) wrong[id] = words.linkExtensionError;
        else if (seen.has(name)) wrong[id] = words.linkExtensionDuplicate;
        seen.add(name);
        const action = extensionAction(row);
        const problem = Array.isArray(action) && commandProblem(action, words);
        if (problem) wrong[id + ".action"] = problem;
      });
    }
    for (const row of this.profiles) if (!row.name.trim()) wrong[`profiles.${row.id}.name`] = this.ws.words.enterName;
    return wrong;
  }

  // Opens the section of the first problem.
  private refuse(wrong: Record<string, string>) {
    this.wrong = wrong;
    const keys = [...Object.keys(wrong), ...this.doubles.map(([action]) => "keys." + action)];
    const first = sections.flatMap(section => keys.filter(key => sectionOf(key) === section))[0];
    if (!first) return false;
    this.section = sectionOf(first);
    if (this.section === "profiles") this.editing = Number(first.split(".")[1]);
    return true;
  }

  dismiss() {
    if (this.saving) return;
    if (this.question) this.question = undefined;
    else if (this.unsaved) this.question = "discard";
    else this.close();
  }

  async save(confirmed = false) {
    if (this.saving) return;
    this.question = undefined;
    this.message = "";
    this.keyError = undefined;
    this.languageError = undefined;
    fontKeys.forEach(key => this.addFont(key));
    if (this.refuse(this.findProblems())) return;
    if (!confirmed && this.form?.keySource === "file" && this.newAddress) this.question = "keyTarget";
    else if (!confirmed && this.key && !this.forgetKey && this.keyMoved && this.address) this.question = "typedKey";
    if (this.question) return;
    this.saving = true;
    try {
      if (this.change && !await this.send(this.change)) return;
      if (this.languageChanged) {
        await this.ws.setLanguage(this.language, error => this.languageError = isLocalizedText(error) ? error : text(error));
      }
      if (!this.message) this.close();
    } catch (error) {
      this.message = text(error);
    } finally { this.saving = false; }
  }

  private async send(change: Change) {
    const sent = this.rows.filter(isOwn).map(row => row.id);
    const { form, saved, changed, invalid, keyError } = await ipc.saveSettings(change);
    if (changed.length || invalid.length) {
      this.adopt(form);
      if (changed.length) this.message = [this.clash(changed), this.message].filter(Boolean).join("\n");
      this.refuse(Object.fromEntries(invalid.map(name => {
        const [table, index, field] = name.split(".");
        return [table === "profiles" ? `profiles.${sent[Number(index)]}.${field}` : name, this.problemOf(name)];
      })));
      return false;
    }
    // The file stays as it is if only the key for the AI is new.
    if (saved || (change.aiKey !== undefined && !keyError)) this.ws.settingsSaved(saved);
    this.edits = {};
    this.loadProfiles(form.profiles);
    this.form = form;
    if (keyError) this.keyError = keyError;
    else {
      this.key = "";
      this.keyMoved = this.forgetKey = false;
    }
    return true;
  }

  private clash(changed: string[]) {
    const { words } = this.ws;
    const names = settingNames(words);
    const items = changed.flatMap(item => item === "keys" || item === "profiles" ? [words.settingSections[item]]
      : settingKeys.filter(key => group(key) === item).map(key => names[key]));
    return words.settingsChanged(items) + (changed.includes("profiles") ? words.profilesReplaced : "");
  }
}
