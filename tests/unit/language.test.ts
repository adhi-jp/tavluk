import { afterEach, beforeEach, expect, test, vi } from "vitest";
import { render } from "svelte/server";
import en from "../../src-tauri/i18n/en.json";
import ja from "../../src-tauri/i18n/ja.json";
import TabStrip from "../../src/components/TabStrip.svelte";
import Notices from "../../src/components/Notices.svelte";
import { ipc, type Existing } from "../../src/lib/ipc";
import type { Language, Locale } from "../../src/lib/language";
import { initial, rename, type Entry, type Layout } from "../../src/lib/model";
import { modified } from "../../src/lib/preview.svelte";
import { Workspace } from "../../src/lib/workspace.svelte";
import { open as openTab } from "./open";
import fixture from "../fixtures/language.json";

beforeEach(() => {
  vi.stubGlobal("document", { getElementById: () => null, querySelector: () => null });
  vi.spyOn(ipc, "attach").mockResolvedValue({ epoch: 7, sessions: [] });
  vi.spyOn(ipc, "letters").mockResolvedValue({ on: false, list: [] });
  vi.spyOn(ipc, "poll").mockReturnValue(new Promise(() => {}));
  vi.spyOn(ipc, "keepNotices").mockResolvedValue();
  vi.spyOn(ipc, "notice").mockResolvedValue();
  vi.spyOn(ipc, "validate").mockImplementation(async profile => profile.directory);
  vi.spyOn(ipc, "checkFolder").mockImplementation(async profile => profile);
  vi.spyOn(ipc, "rememberFolder").mockResolvedValue();
});

afterEach(() => {
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
});

function sidebar(ws: Workspace) {
  return render(TabStrip, { props: { ws } }).body;
}

test("the Windows startup locale and both language choices update controls and leave typed names and sessions intact", async () => {
  const ws = new Workspace();
  vi.spyOn(ipc, "desktop").mockResolvedValue({
    language: { preference: "system", locale: "en" }, layout: null, settings: ws.settings, update: null,
    retained: { tab: 0, group: 0 },
  });
  const set = vi.spyOn(ipc, "setLanguage").mockImplementation(async preference => ({
    preference, locale: preference === "ja" ? "ja" : "en",
  }));
  try {
    await ws.attach();
    expect(ws.current.name).toBe(fixture.en.main);
    expect(sidebar(ws)).toContain(fixture.en.system);
    expect(sidebar(ws)).toMatch(new RegExp(fixture.en.option));
    expect(sidebar(ws)).toMatch(new RegExp(fixture.ja.option));
    expect(sidebar(ws)).toContain(fixture.en.settingsLabel);
    const id = await openTab(ws, { shell: "wsl", directory: "~", name: fixture.input.tabName });
    const tab = ws.sessions.get(id)!;
    tab.event({ state: "blocked", kind: "auth", msg: fixture.input.externalMessage });
    ws.openNotices();

    await ws.setLanguage("ja");
    expect(sidebar(ws)).toContain(fixture.ja.settingsLabel);
    expect(sidebar(ws)).toContain(fixture.ja.signIn);
    expect(sidebar(ws)).toContain(fixture.input.tabName);
    expect(ws.current.name).toBe(fixture.ja.main);
    expect(ws.active?.name).toBe(fixture.ja.notices);
    ws.newGroup();
    expect(ws.layout.groups.at(-1)?.name).toBe(fixture.ja.secondGroup);
    ws.editing = undefined;

    await ws.setLanguage("en");
    expect(ws.layout.groups.at(-1)?.name).toBe(fixture.en.secondGroup);
    expect(sidebar(ws)).toContain(fixture.en.signIn);
    expect(ws.tabs.find(t => t.id === id)?.name).toBe(fixture.input.tabName);
    expect(ws.sessions.get(id)).toBe(tab);
    expect(tab.unread).toBe(true);
    expect(ws.nextAttention?.id).toBe(id);

    await ws.setLanguage("system");
    expect(ws.language).toEqual({ preference: "system", locale: "en" });
    expect(set.mock.calls).toEqual([["ja"], ["en"], ["system"]]);
  } finally { ws.stop(); }
});

function open(ws: Workspace, layout: Layout) {
  vi.spyOn(ipc, "desktop").mockResolvedValue({
    language: { preference: "en", locale: "en" }, layout, settings: ws.settings, update: null,
    retained: { tab: 0, group: 0 },
  });
  vi.spyOn(ipc, "setLanguage").mockImplementation(async preference => ({
    preference, locale: preference === "ja" ? "ja" : "en",
  }));
  return ws.attach();
}

const names = (ws: Workspace) => [...ws.layout.groups.map(g => g.name), ...ws.tabs.map(t => t.name)];
const tab = (id: number, name: string, extra?: Partial<Entry>): Entry =>
  ({ id, name, shell: "powershell", directory: "~", ...extra });

test("names saved by version 0.1 follow the interface language", async () => {
  const ws = new Workspace();
  try {
    await open(ws, { ...initial(), active: 1, groups: [
      { id: 1, name: fixture.ja.main, collapsed: false, tabs: [tab(1, fixture.ja.notices, { kind: "notices" }), tab(2, fixture.ja.notices)] },
      { id: 3, name: fixture.ja.thirdGroup, collapsed: false, tabs: [] },
    ] });
    expect(names(ws)).toEqual([fixture.en.main, fixture.en.thirdGroup, fixture.en.notices, fixture.ja.notices]);
    await ws.setLanguage("ja");
    expect(names(ws)).toEqual([fixture.ja.main, fixture.ja.thirdGroup, fixture.ja.notices, fixture.ja.notices]);
  } finally { ws.stop(); }
});

test("a change of language renames only the names that Tavluk gave", async () => {
  const ws = new Workspace();
  try {
    await open(ws, { ...initial(), active: 1, groups: [
      { id: 1, name: fixture.ja.main, autoName: false, collapsed: false,
        tabs: [tab(1, fixture.ja.notices, { kind: "notices", autoName: false })] },
      { id: 2, name: fixture.ja.secondGroup, autoName: true, collapsed: false, tabs: [] },
    ] });
    expect(names(ws)).toEqual([fixture.ja.main, fixture.en.secondGroup, fixture.ja.notices]);
    await ws.setLanguage("ja");
    expect(names(ws)).toEqual([fixture.ja.main, fixture.ja.secondGroup, fixture.ja.notices]);
  } finally { ws.stop(); }
});

test("confirming a suggested name keeps it following the language, a typed name stays", async () => {
  const ws = new Workspace();
  try {
    await open(ws, initial("en"));
    ws.newGroup();
    const [main, added] = ws.layout.groups;
    rename(added!, fixture.input.paddedGroupName);
    rename(added!, "");
    ws.openNotices();
    await ws.setLanguage("ja");
    expect(names(ws)).toEqual([fixture.ja.main, fixture.ja.secondGroup, fixture.ja.notices]);
    rename(main!, fixture.en.main);
    rename(added!, fixture.input.renamedGroup);
    rename(ws.active!, fixture.input.renamedNotices);
    await ws.setLanguage("en");
    expect(names(ws)).toEqual([fixture.en.main, fixture.input.renamedGroup, fixture.input.renamedNotices]);
    await ws.setLanguage("ja");
    expect(names(ws)).toEqual([fixture.en.main, fixture.input.renamedGroup, fixture.input.renamedNotices]);
  } finally { ws.stop(); }
});

test("the layout shown before the desktop answers uses the start-up language", () => {
  vi.stubGlobal("window", { navigator: { language: "en-US" } });
  expect(new Workspace().current.name).toBe(fixture.en.main);
});

test("a failed save keeps the committed language, reports the failure and allows retry", async () => {
  const ws = new Workspace();
  ws.ready = true;
  let fail!: (reason: string) => void;
  const pending = new Promise<Language>((_, reject) => { fail = reject; });
  const set = vi.spyOn(ipc, "setLanguage").mockReturnValueOnce(pending)
    .mockResolvedValue({ preference: "en", locale: "en" });

  const saving = ws.setLanguage("en");
  expect(ws.savingLanguage).toBe(true);
  expect(sidebar(ws)).toContain('aria-busy="true"');
  expect(sidebar(ws)).toContain(fixture.ja.settingsLabel);
  await ws.setLanguage("ja");
  expect(set).toHaveBeenCalledExactlyOnceWith("en");

  fail(fixture.input.diskFull);
  await saving;
  expect(ws.language).toEqual({ preference: "system", locale: "ja" });
  expect(ws.savingLanguage).toBe(false);
  expect(ws.messages).toEqual([fixture.input.diskFull]);
  const retry = ws.setLanguage("en");
  const id = ws.repeat()!;
  await ws.close(ws.tabs.find(t => t.id === id)!);
  await retry;
  expect(ws.confirm?.action).toBe(fixture.en.endAndClose);
  expect(ws.confirm?.message).toContain(fixture.fixed.windowsPowerShell);
  expect(sidebar(ws)).toContain(fixture.en.settingsLabel);
  expect(set.mock.calls).toEqual([["en"], ["en"]]);
});

test("file preservation and layout save alerts translate in place and keep their sources", async () => {
  const ws = new Workspace();
  const savedSettings = ws.settings;
  const reasons = (catalog: typeof en) => ["layout.json", "folders.json"].map(path =>
    catalog.files.file_preserved.replace("{path}", path).replace("{backup}", path + ".broken")
      .replace("{error}", fixture.input.diskFull)).join("\n");
  const startup = { en: reasons(en), ja: reasons(ja) };
  const validation = { en: en.layout.InvalidGroup, ja: ja.layout.InvalidGroup };
  const denied = {
    en: en.layout.layout_save_failed.replace("{error}", fixture.input.diskFull),
    ja: ja.layout.layout_save_failed.replace("{error}", fixture.input.diskFull),
  };
  vi.spyOn(ipc, "desktop").mockResolvedValue({
    language: { preference: "en", locale: "en" }, layout: null, update: null, warning: startup,
    settings: { ...savedSettings, errors: [validation] }, retained: { tab: 0, group: 0 },
  });
  vi.spyOn(ipc, "setLanguage").mockResolvedValue({ preference: "ja", locale: "ja" });
  const save = vi.spyOn(ipc, "save").mockRejectedValueOnce(validation).mockRejectedValueOnce(denied);

  try {
    await ws.attach();
    await expect(ws.saver!.flush(initial())).rejects.toBe(validation);
    await expect(ws.saver!.flush()).rejects.toBe(denied);
    expect(ws.messages).toEqual([validation.en, startup.en, validation.en, denied.en]);
    const ids = ws.alerts.map(alert => alert.id);
    expect(new Set(ids).size).toBe(4);

    await ws.setLanguage("ja");
    save.mockRejectedValueOnce({ ja: denied.ja, en: denied.en });
    await expect(ws.saver!.flush()).rejects.toEqual(denied);
    expect(ws.messages).toEqual([validation.ja, startup.ja, validation.ja, denied.ja]);
    expect(ws.alerts.map(alert => alert.id)).toEqual(ids);

    ws.settingsSaved(savedSettings);
    expect(ws.messages).toEqual([startup.ja, validation.ja, denied.ja]);
  } finally { ws.stop(); }
});

test("a native language save failure follows the language when a later save works", async () => {
  const ws = new Workspace();
  ws.ready = true;
  const failure = {
    en: en.language.language_save.replace("{error}", fixture.input.diskFull),
    ja: ja.language.language_save.replace("{error}", fixture.input.diskFull),
  };
  vi.spyOn(ipc, "setLanguage").mockRejectedValueOnce(failure).mockResolvedValue({ preference: "en", locale: "en" });
  await ws.setLanguage("en");
  expect(ws.messages).toEqual([failure.ja]);
  const id = ws.alerts[0]!.id;
  await ws.setLanguage("en");
  expect(ws.alerts).toEqual([{ id, text: failure.en }]);
});

test.each([
  ["en", "ja", fixture.ja.done, fixture.ja.question, fixture.ja.signIn],
  ["ja", "en", fixture.en.done, fixture.en.question, fixture.en.signIn],
] as const)("unread state and action survive renderer reload from %s to %s", async (from, to, done, question, auth) => {
  const source = new Workspace();
  source.language = { preference: from, locale: from };
  source.settings.enabled = false;
  const doneId = await openTab(source, { shell: "wsl", directory: "~", name: fixture.input.finishedTab });
  const waitId = await openTab(source, { shell: "wsl", directory: "~", name: fixture.input.waitingTab });
  source.openNotices();
  source.sessions.get(doneId)!.event({ state: "done", msg: fixture.input.taskOutput });
  source.sessions.get(waitId)!.event({ state: "blocked", kind: "question", msg: fixture.input.externalQuestion });
  source.sessions.get(waitId)!.event({ state: "blocked", kind: "auth" });
  const sessions: Existing[] = source.sessions.tabs.map(({ key, shell, state, kind }) =>
    ({ key, shell, state, kind, exited: false, modes: "" }));
  vi.mocked(ipc.attach).mockResolvedValue({ epoch: 8, sessions });
  const notices = source.notices.list;
  expect(notices).toMatchObject([
    { status: "blocked", kind: "question", unread: true },
    { status: "done", unread: true },
  ]);
  expect(notices.map(n => n.label)).not.toContain(done);
  expect(notices.map(n => n.label)).not.toContain(question);
  const reloaded = new Workspace();
  vi.spyOn(ipc, "desktop").mockResolvedValue({
    language: { preference: to, locale: to }, layout: JSON.parse(JSON.stringify(source.layout)),
    settings: source.settings, notices, update: null, retained: { tab: 0, group: 0 },
  });

  try {
    await reloaded.attach();
    expect(reloaded.notices.unread).toBe(2);
    expect(reloaded.sessions.get(waitId)?.stateNotice).toBe(notices[0]!.id);
    expect(reloaded.sessions.get(doneId)?.stateNotice).toBe(notices[1]!.id);
    const html = render(Notices, { props: { ws: reloaded } }).body;
    expect(html).toContain(done);
    expect(html).toContain(question);
    expect(html).toContain(auth);
    expect(html).toContain(fixture.input.taskOutput);
    expect(reloaded.nextAttention?.id).toBe(waitId);
    reloaded.focused = true;
    reloaded.attention();
    expect(reloaded.active?.id).toBe(waitId);
    expect(reloaded.notices.unread).toBe(1);
    expect(reloaded.nextAttention?.id).toBe(doneId);
  } finally {
    source.stop();
    reloaded.stop();
  }
});

test.each(["ja", "en"] as const)("preview dates use the active %s locale", (locale: Locale) => {
  const date = new Date(2026, 11, 26, 0, 5, 12);
  expect(modified(date.getTime(), locale)).toBe(date.toLocaleString(locale, { hourCycle: "h23" }));
});

test("an English webview can read a connection failure before the desktop answers", async () => {
  vi.stubGlobal("window", { navigator: { language: "en-US" } });
  vi.mocked(ipc.attach).mockRejectedValue(new Error(fixture.input.offline));
  const ws = new Workspace();
  await ws.attach();
  expect(ws.messages[0]).toContain(fixture.en.connectionFailure);
  ws.stop();
});
