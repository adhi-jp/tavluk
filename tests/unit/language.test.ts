import { afterEach, beforeEach, expect, test, vi } from "vitest";
import { render } from "svelte/server";
import TabStrip from "../../src/components/TabStrip.svelte";
import Notices from "../../src/components/Notices.svelte";
import { ipc, type Existing } from "../../src/lib/ipc";
import type { Language, Locale } from "../../src/lib/language";
import { initial, rename, type Entry, type Layout } from "../../src/lib/model";
import { modified } from "../../src/lib/preview.svelte";
import { Workspace } from "../../src/lib/workspace.svelte";
import { open as openTab } from "./open";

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
    expect(ws.current.name).toBe("Main");
    expect(sidebar(ws)).toContain("Windows (system)");
    expect(sidebar(ws)).toMatch(/value="en" lang="en"[^>]*>English/);
    expect(sidebar(ws)).toMatch(/value="ja" lang="ja"[^>]*>日本語/);
    expect(sidebar(ws)).toContain('aria-label="Open settings"');
    const id = await openTab(ws, { shell: "wsl", directory: "~", name: "実装" });
    const tab = ws.sessions.get(id)!;
    tab.event({ state: "blocked", kind: "auth", msg: "External message" });
    ws.openNotices();

    await ws.setLanguage("ja");
    expect(sidebar(ws)).toContain('aria-label="設定を開く"');
    expect(sidebar(ws)).toContain("認証待ち");
    expect(sidebar(ws)).toContain("実装");
    expect(ws.current.name).toBe("メイン");
    expect(ws.active?.name).toBe("通知");
    ws.newGroup();
    expect(ws.layout.groups.at(-1)?.name).toBe("グループ 2");
    ws.editing = undefined;

    await ws.setLanguage("en");
    expect(ws.layout.groups.at(-1)?.name).toBe("Group 2");
    expect(sidebar(ws)).toContain("Sign-in needed");
    expect(ws.tabs.find(t => t.id === id)?.name).toBe("実装");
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
      { id: 1, name: "メイン", collapsed: false, tabs: [tab(1, "通知", { kind: "notices" }), tab(2, "通知")] },
      { id: 3, name: "グループ 3", collapsed: false, tabs: [] },
    ] });
    expect(names(ws)).toEqual(["Main", "Group 3", "Notifications", "通知"]);
    await ws.setLanguage("ja");
    expect(names(ws)).toEqual(["メイン", "グループ 3", "通知", "通知"]);
  } finally { ws.stop(); }
});

test("a change of language renames only the names that Tavluk gave", async () => {
  const ws = new Workspace();
  try {
    await open(ws, { ...initial(), active: 1, groups: [
      { id: 1, name: "メイン", autoName: false, collapsed: false,
        tabs: [tab(1, "通知", { kind: "notices", autoName: false })] },
      { id: 2, name: "グループ 2", autoName: true, collapsed: false, tabs: [] },
    ] });
    expect(names(ws)).toEqual(["メイン", "Group 2", "通知"]);
    await ws.setLanguage("ja");
    expect(names(ws)).toEqual(["メイン", "グループ 2", "通知"]);
  } finally { ws.stop(); }
});

test("confirming a suggested name keeps it following the language, a typed name stays", async () => {
  const ws = new Workspace();
  try {
    await open(ws, initial("en"));
    ws.newGroup();
    const [main, added] = ws.layout.groups;
    rename(added!, " Group 2 ");
    rename(added!, "");
    ws.openNotices();
    await ws.setLanguage("ja");
    expect(names(ws)).toEqual(["メイン", "グループ 2", "通知"]);
    rename(main!, "Main");
    rename(added!, "仕事");
    rename(ws.active!, "Inbox");
    await ws.setLanguage("en");
    expect(names(ws)).toEqual(["Main", "仕事", "Inbox"]);
    await ws.setLanguage("ja");
    expect(names(ws)).toEqual(["Main", "仕事", "Inbox"]);
  } finally { ws.stop(); }
});

test("the layout shown before the desktop answers uses the start-up language", () => {
  vi.stubGlobal("window", { navigator: { language: "en-US" } });
  expect(new Workspace().current.name).toBe("Main");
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
  expect(sidebar(ws)).toContain('aria-label="設定を開く"');
  await ws.setLanguage("ja");
  expect(set).toHaveBeenCalledExactlyOnceWith("en");

  fail("disk full");
  await saving;
  expect(ws.language).toEqual({ preference: "system", locale: "ja" });
  expect(ws.savingLanguage).toBe(false);
  expect(ws.messages).toEqual(["disk full"]);
  const retry = ws.setLanguage("en");
  const id = ws.repeat()!;
  await ws.close(ws.tabs.find(t => t.id === id)!);
  await retry;
  expect(ws.confirm?.action).toBe("End and close");
  expect(ws.confirm?.message).toContain("Windows PowerShell");
  expect(sidebar(ws)).toContain('aria-label="Open settings"');
  expect(set.mock.calls).toEqual([["en"], ["en"]]);
});

test.each([
  ["en", "ja", "完了", "質問", "認証待ち"],
  ["ja", "en", "Done", "Question", "Sign-in needed"],
] as const)("unread state and action survive renderer reload from %s to %s", async (from, to, done, question, auth) => {
  const source = new Workspace();
  source.language = { preference: from, locale: from };
  source.settings.enabled = false;
  const doneId = await openTab(source, { shell: "wsl", directory: "~", name: "作業" });
  const waitId = await openTab(source, { shell: "wsl", directory: "~", name: "確認" });
  source.openNotices();
  source.sessions.get(doneId)!.event({ state: "done", msg: "Task output" });
  source.sessions.get(waitId)!.event({ state: "blocked", kind: "question", msg: "External question" });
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
    expect(html).toContain("Task output");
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
  vi.mocked(ipc.attach).mockRejectedValue(new Error("offline"));
  const ws = new Workspace();
  await ws.attach();
  expect(ws.messages[0]).toContain("Could not connect to the terminal");
  ws.stop();
});
