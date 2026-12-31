import { afterEach, beforeEach, test, vi, expect } from "vitest";
import { Window } from "@tauri-apps/api/window";
import { Terminal } from "@xterm/xterm";
import { render } from "svelte/server";
import Changes from "../../src/components/Changes.svelte";
import GitLine from "../../src/components/GitLine.svelte";
import NewTab from "../../src/components/NewTab.svelte";
import TabStrip from "../../src/components/TabStrip.svelte";
import { Workspace } from "../../src/lib/workspace.svelte";
import { ipc, type Checked, type GitReport, type Repository } from "../../src/lib/ipc";
import { Saver } from "../../src/lib/layout";
import { initial, type Profile } from "../../src/lib/model";
import { defaults, type Settings } from "../../src/lib/settings";
import { NoticeSound } from "../../src/lib/notice-sound";
import { noticeLabel } from "../../src/lib/notices.svelte";
import { operationTabName } from "../../src/lib/operation-message";
import { deferred } from "./deferred";
import { open as openTab } from "./open";
import fixture from "../fixtures/workspace.json";
import gitFixture from "../fixtures/git.json";
import settingsWarnings from "../fixtures/settings-warnings.json";
import operationAlerts from "../fixtures/operation-alerts.json";
import notices from "../fixtures/async-notices.json";

function stubDisplay() {
  vi.stubGlobal("ResizeObserver", class { observe() {} disconnect() {} });
  vi.stubGlobal("getComputedStyle", () => ({ visibility: "hidden" }));
  vi.spyOn(Terminal.prototype, "open").mockImplementation(() => {});
}

beforeEach(() => {
  vi.stubGlobal("document", { getElementById: () => null, querySelector: () => null });
  vi.spyOn(ipc, "letters").mockResolvedValue({ on: false, list: [] });
  vi.spyOn(ipc, "validate").mockImplementation(async profile => profile.directory);
  vi.spyOn(ipc, "checkFolder").mockImplementation(async profile => profile);
  vi.spyOn(ipc, "rememberFolder").mockResolvedValue();
  vi.spyOn(ipc, "setExitAccepted").mockResolvedValue();
});
afterEach(() => { vi.useRealTimers(); vi.restoreAllMocks(); vi.unstubAllGlobals(); });

test("link destinations are dispatched once with the directory of the printed line", async () => {
  const ws = new Workspace();
  const tab = ws.sessions.get(ws.repeat()!)!;
  const location = tab.git.location({ directory: "C:\\old" });
  tab.event({ cwd: "C:\\new" });
  const browser = vi.spyOn(ipc, "openWeb").mockResolvedValue();
  const image = vi.spyOn(ipc, "openImage").mockReturnValue(new Promise(() => {}));
  ws.follow(tab, location, ["https://example.invalid/file.png"], true);
  ws.follow(tab, location, ["unknown:a.png"], true);
  ws.follow(tab, location, ["file://server/file.png"], true);
  expect(ws.messages.join("")).toContain(fixture.links.refused);
  expect(browser).toHaveBeenCalledExactlyOnceWith("https://example.invalid/file.png");
  expect(image).toHaveBeenCalledExactlyOnceWith(location, ["file://server/file.png"]);
  const candidates = [fixture.links.terminalOutput, fixture.links.leadingCandidate, "a.png"];
  ws.follow(tab, location, candidates, false);
  expect(image).toHaveBeenLastCalledWith(location, candidates);
  expect(image).toHaveBeenCalledTimes(2);
});

test("a live link refusal keeps its identity and does not duplicate across languages", async () => {
  const ws = new Workspace();
  ws.language = { preference: "en", locale: "en" };
  ws.ready = true;
  const tab = ws.sessions.get(ws.repeat()!)!;
  vi.spyOn(ipc, "setLanguage").mockImplementation(async preference => ({
    preference, locale: preference === "ja" ? "ja" : "en",
  }));
  const refuse = () => ws.follow(tab, tab.git.location(), ["unknown:a.png"], true);
  refuse();
  const original = ws.alerts[0]!;
  expect(original.text).toBe(operationAlerts.en.refusedLink);
  await ws.setLanguage("ja");
  refuse();
  expect(ws.sessions.get(tab.key.id)).toBe(tab);
  expect(ws.alerts).toEqual([{ id: original.id, text: operationAlerts.ja.refusedLink }]);

  ws.report(operationAlerts.ja.refusedLink);
  await ws.setLanguage("en");
  expect(ws.alerts.map(alert => alert.text)).toEqual([
    operationAlerts.en.refusedLink, operationAlerts.ja.refusedLink,
  ]);
  expect(ws.alerts[0]!.id).toBe(original.id);
  ws.dismissAlert(original);
  expect(ws.messages).toEqual([operationAlerts.ja.refusedLink]);
});

test("terminal launch alerts translate the heading and retain literal names and details", async () => {
  const ws = new Workspace();
  ws.language = { preference: "en", locale: "en" };
  ws.ready = true;
  vi.spyOn(ipc, "setLanguage").mockResolvedValue({ preference: "ja", locale: "ja" });
  const named = ws.sessions.get(ws.repeat()!)!;
  ws.active!.name = operationAlerts.name;
  ws.failed(named, operationAlerts.detail, true);

  const orphan = { id: 401, shell: "pwsh", directory: "~", name: operationAlerts.name } as const;
  ws.sessions.start(orphan);
  const unattached = ws.sessions.get(orphan.id)!;
  ws.failed(unattached, operationAlerts.detail, true);

  ws.openNotices();
  ws.reportOperation({ key: "terminalStartFailed", name: operationTabName(ws.active), detail: operationAlerts.detail });
  const original = ws.alerts;
  const texts = (locale: "en" | "ja") => [
    operationAlerts[locale].terminalStartFailed,
    operationAlerts[locale].terminalStartFailedUnnamed,
    operationAlerts[locale].terminalStartFailedAutomatic,
  ].map(text => text + " " + operationAlerts.detail);
  expect(ws.messages).toEqual(texts("en"));
  await ws.setLanguage("ja");
  expect(ws.messages).toEqual(texts("ja"));
  expect(ws.alerts.map(alert => alert.id)).toEqual(original.map(alert => alert.id));
});

test("the ambiguous-request alert updates the fallback tab label and ignores stale generations", async () => {
  const ws = new Workspace();
  ws.language = { preference: "en", locale: "en" };
  ws.ready = true;
  vi.spyOn(ipc, "setLanguage").mockResolvedValue({ preference: "ja", locale: "ja" });
  ws.sessions.start({ id: 401, shell: "pwsh", directory: "~", name: operationAlerts.name });
  const { generation } = ws.sessions.get(401)!.key;
  ws.reportAmbiguousRequests(401, generation + 1);
  expect(ws.alerts).toEqual([]);
  ws.reportAmbiguousRequests(401, generation);
  const original = ws.alerts[0]!;
  expect(original.text).toContain(operationAlerts.en.ambiguousTitle);
  await ws.setLanguage("ja");
  ws.reportAmbiguousRequests(401, generation);
  expect(ws.alerts).toHaveLength(1);
  expect(ws.alerts[0]!.id).toBe(original.id);
  expect(ws.alerts[0]!.text).toContain(operationAlerts.ja.ambiguousTitle);
});

test("a running or exited tab opens its last folder in File Explorer and reports a refusal", async () => {
  const ws = new Workspace();
  const tab = ws.sessions.get(ws.repeat()!)!;
  const open = vi.spyOn(ipc, "openFolder").mockResolvedValue();
  tab.event({ cwd: "C:\\work" });
  ws.openFolder(tab);
  expect(open).toHaveBeenLastCalledWith(expect.objectContaining({ key: tab.key, directory: "C:\\work" }));
  tab.exit(0);
  open.mockRejectedValueOnce("refused");
  ws.openFolder(tab);
  expect(open).toHaveBeenCalledTimes(2);
  expect(open).toHaveBeenLastCalledWith(expect.objectContaining({ key: tab.key, directory: "C:\\work" }));
  await vi.waitFor(() => expect(ws.messages).toEqual(["refused"]));
});

const repository: Repository = {
  kind: "repository", root: "/app", branch: "main", detached: false, upstream: null, ahead: null, behind: null,
  staged: 0, unstaged: 0, untracked: 0, conflicted: 0,
  files: { conflicted: [], staged: [], unstaged: [], untracked: [] },
};
const gitTimeout = { kind: "timeout", seconds: gitFixture.timeout.seconds } as const;

function gitTabs(count: number) {
  vi.useFakeTimers();
  const ws = new Workspace();
  ws.settings.new_tab = { shell: "wsl:Ubuntu", directory: "/app" };
  const tabs = Array.from({ length: count }, () => ws.sessions.get(ws.repeat()!)!);
  for (const { git } of tabs) {
    git.show(true, false);
    git.start();
  }
  return { ws, tabs, flush: () => vi.advanceTimersByTimeAsync(100) };
}

test("showing Git of a tab selects it and reads its state again, but not after a timeout", async () => {
  const { ws, tabs: [a, b], flush } = gitTabs(2);
  const git = vi.spyOn(ipc, "git").mockResolvedValue({ kind: "noRepository", reason: "" });
  await flush();
  expect(ws.view).toBeUndefined();
  git.mockClear().mockResolvedValue(repository);
  ws.showGit(ws.tabs[0]!);
  await flush();
  expect(ws.active!.id).toBe(a!.key.id);
  expect(ws.view).toBe("git");
  expect(git.mock.calls.map(([location]) => location.key.id)).toEqual([a!.key.id]);
  expect(a!.git.repo).toEqual(repository);
  expect(b!.git.repo).toBeUndefined();
  git.mockClear().mockResolvedValue(gitTimeout);
  ws.show("git");
  await flush();
  expect(git).toHaveBeenCalledOnce();
  ws.show("git");
  await flush();
  expect(git).toHaveBeenCalledOnce();
});

test("the Git timeout follows a live language change in both views", async () => {
  const { ws, tabs: [tab], flush } = gitTabs(1);
  const git = vi.spyOn(ipc, "git").mockResolvedValue(repository);
  vi.spyOn(ipc, "setLanguage").mockImplementation(async preference => ({
    preference, locale: preference === "ja" ? "ja" : "en",
  }));
  ws.ready = true;
  const views = () => [
    render(GitLine, { props: { tab, entry: ws.active!, locale: ws.locale } }).body,
    render(Changes, { props: { ws } }).body,
  ];
  const checkReason = (reason: string) => {
    for (const view of views()) expect(view).toContain(reason);
  };
  const clearReason = (reason: string) => {
    for (const view of views()) expect(view).not.toContain(reason);
  };

  try {
    await ws.setLanguage("en");
    await flush();
    git.mockResolvedValueOnce(gitTimeout);
    tab!.git.request();
    await flush();
    checkReason(gitFixture.timeout.en);
    expect(tab!.git.repo).toEqual(repository);
    expect(git).toHaveBeenCalledTimes(2);

    await ws.setLanguage("ja");
    await flush();
    expect(git).toHaveBeenCalledTimes(2);
    checkReason(gitFixture.timeout.ja);
    clearReason(gitFixture.timeout.en);

    await ws.setLanguage("en");
    await flush();
    checkReason(gitFixture.timeout.en);
    clearReason(gitFixture.timeout.ja);
    expect(git).toHaveBeenCalledTimes(2);

    git.mockResolvedValueOnce({ kind: "failed", reason: gitFixture.errors.details });
    tab!.git.request(true);
    await flush();
    checkReason(gitFixture.errors.details);
    clearReason(gitFixture.timeout.en);
    expect(git).toHaveBeenCalledTimes(3);
    await ws.setLanguage("ja");
    await flush();
    checkReason(gitFixture.errors.details);
    clearReason(gitFixture.timeout.ja);
    expect(git).toHaveBeenCalledTimes(3);

    tab!.git.request();
    await flush();
    clearReason(gitFixture.errors.details);
    expect(tab!.git.repo).toEqual(repository);
    expect(git).toHaveBeenCalledTimes(4);
  } finally { ws.stop(); }
});

test("search comes to the front without reading Git, also from behind an image", async () => {
  const { ws, tabs: [tab], flush } = gitTabs(1);
  const git = vi.spyOn(ipc, "git").mockResolvedValue({ kind: "noRepository", reason: "" });
  await flush();
  git.mockClear();
  ws.ready = true;
  const event = { key: "F", ctrlKey: true, shiftKey: true, preventDefault: vi.fn(), stopPropagation: vi.fn() };
  ws.key(event as unknown as KeyboardEvent);
  expect(event.preventDefault).toHaveBeenCalledOnce();
  expect(ws.view).toBe("search");
  await flush();
  expect(git).not.toHaveBeenCalled();

  vi.spyOn(ipc, "openImage").mockResolvedValue({ path: "a.png", info: { id: "1", width: 1, height: 1, size: 1, modified: 0 } });
  await ws.openImage(tab!.git.location(), ["a.png"]);
  expect(ws.view).toBe("image");
  ws.search.set({ scope: "tab" });
  const again = vi.spyOn(ws.search, "again");
  // The line of a result stays in view beside its tab.
  ws.selectResult(tab!.key.id);
  expect(ws.view).toBe("search");
  expect(ws.search.scope).toBe("tab");
  expect(again).not.toHaveBeenCalled();
  ws.show("image");
  ws.show("search");
  expect(ws.view).toBe("search");
  expect(ws.search.scope).toBe("all");
  expect(again).toHaveBeenCalledOnce();
  ws.show("git");
  await flush();
  expect(git).toHaveBeenCalledOnce();
  ws.show("search");
  ws.closeView();
  expect(ws.view).toBe("image");
});

test("a decision about trust sends the place of the question and asks again in every tab", async () => {
  const { ws, tabs: [a, b], flush } = gitTabs(2);
  const git = vi.spyOn(ipc, "git").mockResolvedValueOnce({ kind: "untrusted", root: "/app" })
    .mockResolvedValue(gitTimeout);
  const trust = vi.spyOn(ipc, "trustFolder").mockResolvedValue();
  await flush();
  expect(b!.git.reason).toEqual(gitTimeout);
  a!.event({ cwd: "/app" });
  const location = a!.git.location();
  ws.askTrust(a!);
  expect(ws.confirm).toMatchObject({ message: fixture.trust.confirm, action: fixture.trust.confirmAction, place: "/app" });
  expect(ws.confirm?.environment).toBe(ws.words.wslDistribution("Ubuntu"));
  // Cancelling runs nothing of the question.
  ws.confirm = undefined;
  await flush();
  expect(trust).not.toHaveBeenCalled();

  ws.askTrust(a!);
  const { accept } = ws.confirm!;
  ws.confirm = undefined;
  a!.event({ cwd: "/elsewhere" });
  await flush();
  git.mockClear().mockResolvedValue(repository);
  accept();
  await flush();
  expect(trust).toHaveBeenCalledExactlyOnceWith(location, "/app", true);
  expect(git).toHaveBeenCalledTimes(2);
  expect(a!.git.repo).toEqual(repository);
  expect(b!.git.repo).toEqual(repository);
  expect(b!.git.reason).toBe("");
});

test.each([
  { kind: "failed", reason: "unavailable", trustedRoot: "/app" },
  { ...gitTimeout, trustedRoot: "/app" },
] as const)("trust can be withdrawn after the first status returns $kind", async report => {
  const { ws, tabs: [tab], flush } = gitTabs(1);
  const git = vi.spyOn(ipc, "git").mockResolvedValue(report);
  const trust = vi.spyOn(ipc, "trustFolder").mockResolvedValue();
  tab!.event({ cwd: "/app/sub" });
  await flush();
  expect(tab!.git.repo).toBeUndefined();
  git.mockResolvedValue({ kind: "untrusted", root: "/app" });
  ws.stopTrusting(tab!, "/app");
  expect(trust).toHaveBeenCalledExactlyOnceWith(expect.objectContaining({ directory: "/app/sub" }), "/app", false);
  expect(tab!.git.trustedRoot).toBeUndefined();
  await flush();
  expect(tab!.git.untrusted).toBe("/app");
});

test("a menu opened before a new root appeared cannot revoke trust in that root", async () => {
  const { ws, tabs: [tab], flush } = gitTabs(1);
  vi.spyOn(ipc, "git").mockResolvedValueOnce({ ...gitTimeout, trustedRoot: "/app" })
    .mockResolvedValue({ ...repository, root: "/other" });
  const trust = vi.spyOn(ipc, "trustFolder").mockResolvedValue();
  await flush();
  const root = tab!.git.trustedRoot!;
  tab!.event({ cwd: "/other" });
  await flush();
  expect(tab!.git.trustedRoot).toBe("/other");
  ws.stopTrusting(tab!, root);
  expect(trust).not.toHaveBeenCalled();
});

test("an answer from before the approval cannot bring back Git off", async () => {
  const { ws, tabs: [tab], flush } = gitTabs(1);
  const late = deferred<GitReport>();
  const git = vi.spyOn(ipc, "git").mockResolvedValueOnce({ kind: "untrusted", root: "/app" });
  vi.spyOn(ipc, "trustFolder").mockResolvedValue();
  await flush();
  ws.askTrust(tab!);
  git.mockReturnValueOnce(late.promise).mockReturnValue(new Promise(() => {}));
  tab!.git.request();
  await flush();
  ws.confirm!.accept();
  await flush();
  tab!.git.untrusted = undefined;
  late.resolve({ kind: "untrusted", root: "/app" });
  await flush();
  expect(tab!.git.untrusted).toBeUndefined();
  expect(git).toHaveBeenCalledTimes(3);
});

test("withdrawing trust hides the state at once and reports a decision that was not stored", async () => {
  const { ws, tabs: [a, b, other], flush } = gitTabs(3);
  const git = vi.spyOn(ipc, "git").mockImplementation(async ({ key }) =>
    key.id === other!.key.id ? { ...repository, root: "/other" } : repository);
  await flush();
  const answer = deferred<void>();
  const trust = vi.spyOn(ipc, "trustFolder").mockReturnValue(answer.promise);
  ws.stopTrusting(a!, "/app");
  expect(ws.confirm).toBeUndefined();
  expect(trust).toHaveBeenCalledExactlyOnceWith(expect.objectContaining({ key: a!.key, directory: "/app" }), "/app", false);
  expect([a, b, other].map(tab => tab!.git.repo?.root)).toEqual([undefined, undefined, "/other"]);
  git.mockResolvedValue({ kind: "untrusted", root: "/app" });
  answer.reject(fixture.trust.notStored);
  await flush();
  expect(ws.messages).toEqual([fixture.trust.notStored]);
  expect([a, b].map(tab => tab!.git.untrusted)).toEqual(["/app", "/app"]);
});

test.each([
  ["wsl", "/saved", "file://host/tmp/a%0Ab"],
  ["wsl:Ubuntu", "/saved", "C:\\work"],
  ["powershell", "C:\\saved", "/var/www"],
  ["pwsh", "C:\\saved", "C:\\work\tfiles"],
] as const)("repeat falls back to the %s start directory for %s with report %s", (shell, directory, cwd) => {
  const ws = new Workspace();
  ws.settings.new_tab = { shell, directory };
  const id = ws.repeat()!;
  ws.sessions.get(id)!.event({ cwd });
  ws.settings.new_tab = { shell: "powershell", directory: "~" };
  ws.repeat();
  expect(ws.active).toMatchObject({ shell, directory });
});

test("cancelling a menu or confirmation keeps a restored sidebar row focused", () => {
  const ws = new Workspace();
  const focus = vi.spyOn(ws, "focus");
  const matches = vi.fn().mockReturnValue(true);
  vi.stubGlobal("document", { ...document, activeElement: { matches } });
  ws.focusAfterCancel();
  expect(matches).toHaveBeenCalledWith('nav [role="treeitem"]');
  expect(focus).not.toHaveBeenCalled();

  matches.mockReturnValue(false);
  ws.focusAfterCancel();
  expect(focus).toHaveBeenCalledOnce();
});

test.each(["Enter", " "])("holding %j cannot activate the control focused by the first press", key => {
  const ws = new Workspace();
  const preventDefault = vi.fn();
  const stopPropagation = vi.fn();
  const press = (target: EventTarget, repeat: boolean, isComposing = false) => ws.key({
    key, target, repeat, isComposing, preventDefault, stopPropagation,
  } as unknown as KeyboardEvent);
  const first = new EventTarget();
  const next = new EventTarget();
  press(first, false);
  press(first, true);
  press(next, true, true);
  expect(preventDefault).not.toHaveBeenCalled();
  press(next, true);
  expect(preventDefault).toHaveBeenCalledOnce();
  expect(stopPropagation).toHaveBeenCalledOnce();
  press(next, false);
  press(next, true);
  expect(preventDefault).toHaveBeenCalledOnce();
});

test("held new and close shortcuts are consumed without repeating", () => {
  const ws = new Workspace();
  ws.ready = true;
  const preventDefault = vi.fn();
  const press = (key: string, repeat: boolean) => ws.key({
    key, ctrlKey: true, shiftKey: true, repeat, preventDefault: () => preventDefault(), stopPropagation() {},
  } as KeyboardEvent);
  press("T", true);
  expect(ws.creating).toBeUndefined();
  press("T", false);
  const request = ws.creating!;
  expect(request.group).toBe(ws.current);
  press("T", false);
  expect(ws.creating).toBe(request);
  expect(ws.tabs).toHaveLength(0);
  ws.creating = undefined;
  ws.repeat();
  press("W", true);
  expect(ws.confirm).toBeUndefined();
  press("W", false);
  expect(ws.confirm).toBeDefined();
  expect(preventDefault).toHaveBeenCalledTimes(4);
});

test("Ctrl+Shift+D copies the shell and current folder, not the name or command, directly below the tab", async () => {
  const start = vi.spyOn(ipc, "start").mockResolvedValue(null);
  const ws = new Workspace();
  ws.ready = true;
  await openTab(ws, { shell: "wsl:Ubuntu", directory: "/start", command: "claude", name: "agent" });
  const source = ws.active!;
  const last = ws.repeat()!;
  ws.select(source.id);
  ws.sessions.get(source.id)!.event({ cwd: "/work" });
  const press = (repeat: boolean) => ws.key({
    key: "D", ctrlKey: true, shiftKey: true, repeat, preventDefault() {}, stopPropagation() {},
  } as KeyboardEvent);
  press(false);
  const copy = ws.active!;
  expect(ws.tabs.map(t => t.id)).toEqual([source.id, copy.id, last]);
  press(true);
  expect(ws.tabs).toHaveLength(3);
  expect(copy).toMatchObject({ shell: "wsl:Ubuntu", name: "Ubuntu" });
  expect(ws.sessions.get(copy.id)!.repeatDirectory).toBe("/work");
  expect(copy.command).toBeUndefined();
  expect(ws.sessions.get(copy.id)).toBeDefined();
  expect(start).not.toHaveBeenCalled();
});

test("a duplicate stays in the group of its tab, while a new tab still goes to the end", () => {
  const ws = new Workspace();
  const first = ws.repeat()!;
  const source = ws.active!;
  const last = ws.repeat()!;
  ws.newGroup();
  ws.editing = undefined;
  ws.repeat(ws.layout.groups[1]);
  const copy = ws.duplicate(source)!;
  expect(ws.layout.groups[0]!.tabs.map(t => t.id)).toEqual([first, copy, last]);
  const added = ws.repeat(ws.layout.groups[0]!, source)!;
  expect(ws.layout.groups[0]!.tabs.map(t => t.id)).toEqual([first, copy, last, added]);
});

test("duplicating does nothing without a tab or on the notification list", () => {
  const ws = new Workspace();
  ws.ready = true;
  const preventDefault = vi.fn();
  const press = () => ws.key({
    key: "D", ctrlKey: true, shiftKey: true, preventDefault: () => preventDefault(), stopPropagation() {},
  } as KeyboardEvent);
  press();
  expect(ws.tabs).toHaveLength(0);
  ws.openNotices();
  press();
  expect(ws.duplicate(ws.active)).toBeUndefined();
  expect(ws.tabs).toHaveLength(1);
  expect(preventDefault).toHaveBeenCalledTimes(2);
});

test("settings messages clear on repair and dismissed errors wait for recovery or a change", async () => {
  vi.useFakeTimers();
  const ws = new Workspace();
  const settings = { ...ws.settings, errors: [fixture.settings.syntaxError] };
  vi.spyOn(ipc, "attach").mockResolvedValue({ epoch: 1, sessions: [] });
  vi.spyOn(ipc, "desktop").mockResolvedValue({
    language: ws.language, layout: null, settings, warning: "layout", update: null, retained: { tab: 0, group: 0 },
  });
  vi.spyOn(ipc, "poll").mockReturnValue(new Promise(() => {}));
  vi.spyOn(ipc, "save").mockResolvedValue();
  const read = vi.spyOn(ipc, "settings").mockResolvedValue(settings);
  const check = () => vi.advanceTimersByTimeAsync(1000);
  try {
    await ws.attach();
    expect(ws.messages).toEqual([fixture.settings.syntaxError, "layout"]);
    ws.dismissAlert(ws.alerts[0]!);
    await check();
    expect(ws.messages).toEqual(["layout"]);
    read.mockResolvedValueOnce({ ...settings, errors: ["other"] });
    await check();
    expect(ws.messages).toEqual(["layout", "other"]);
    read.mockResolvedValueOnce({ ...settings, errors: [] });
    await check();
    expect(ws.messages).toEqual(["layout"]);
    read.mockRejectedValue(fixture.settings.unreadable);
    await check();
    expect(ws.messages).toEqual(["layout", fixture.settings.unreadable]);
    ws.dismissAlert(ws.alerts[1]!);
    await check();
    expect(ws.messages).toEqual(["layout"]);
    read.mockResolvedValueOnce(null);
    await check();
    await check();
    expect(ws.messages).toEqual(["layout", fixture.settings.unreadable]);
    read.mockResolvedValueOnce(null);
    await check();
    expect(ws.messages).toEqual(["layout"]);
  } finally { ws.stop(); }
});

test("problems of written keys join the messages about the settings and go away with them", async () => {
  vi.useFakeTimers();
  const ws = new Workspace();
  ws.language = { preference: "ja", locale: "ja" };
  const settings = { ...ws.settings, keys: { new_tab: ["T"], search: ["F9"], paste: ["f9"], nothing: ["F8"] }, errors: [fixture.settings.syntaxError] };
  vi.spyOn(ipc, "attach").mockResolvedValue({ epoch: 1, sessions: [] });
  vi.spyOn(ipc, "desktop").mockResolvedValue({
    language: ws.language, layout: null, settings, update: null, retained: { tab: 0, group: 0 },
  });
  vi.spyOn(ipc, "poll").mockReturnValue(new Promise(() => {}));
  vi.spyOn(ipc, "save").mockResolvedValue();
  const read = vi.spyOn(ipc, "settings").mockResolvedValue(null);
  const check = () => vi.advanceTimersByTimeAsync(1000);
  const wrong = fixture.shortcuts.wrong;
  const double = fixture.shortcuts.duplicate;
  const unknown = fixture.shortcuts.unknown;
  try {
    await ws.attach();
    expect(ws.messages).toEqual([fixture.settings.syntaxError, wrong, double, unknown]);
    ws.dismissAlert(ws.alerts.find(alert => alert.text === double)!);
    read.mockResolvedValueOnce({ ...settings, errors: [] });
    await check();
    expect(ws.messages).toEqual([wrong, unknown]);
    read.mockResolvedValueOnce({ ...settings, keys: { new_tab: ["Alt+T"] }, errors: [] });
    await check();
    expect(ws.messages).toEqual([]);
    expect(ws.withKey("A", "new_tab")).toBe(fixture.shortcuts.namedTitle);
  } finally { ws.stop(); }
});

function warningWorkspace(settings: (base: Settings) => Settings) {
  vi.useFakeTimers();
  const ws = new Workspace();
  vi.spyOn(ipc, "attach").mockResolvedValue({ epoch: 1, sessions: [] });
  vi.spyOn(ipc, "desktop").mockResolvedValue({
    language: { preference: "en", locale: "en" }, layout: null, settings: settings(ws.settings),
    warning: settingsWarnings.input.ordinary, update: null, retained: { tab: 0, group: 0 },
  });
  vi.spyOn(ipc, "setLanguage").mockImplementation(async preference => ({
    preference, locale: preference === "ja" ? "ja" : "en",
  }));
  vi.spyOn(ipc, "poll").mockReturnValue(new Promise(() => {}));
  vi.spyOn(ipc, "save").mockResolvedValue();
  const read = vi.spyOn(ipc, "settings").mockResolvedValue(null);
  return { ws, read, check: () => vi.advanceTimersByTimeAsync(1000) };
}

test.each(["success", "error", "newer"])("new tabs use the current profile icon after review and a settings poll: %s", async result => {
  const icon = 'glyph:["X",""]';
  const newer = 'glyph:["Z",""]';
  const preset = { name: "A", command: "a" };
  vi.spyOn(ipc, "agentReviews").mockResolvedValue([{
    id: "1", agent: "codex", conversation: "a", tab: 1, generation: 1,
    preview: { type: "icon", target: "profile", name: preset.name, before: null, after: icon },
  }]);
  vi.spyOn(ipc, "reviewAgentRequest").mockResolvedValue("saved");
  const { ws, read, check } = warningWorkspace(base => ({ ...base, profiles: [preset], agent_settings: true }));
  try {
    await ws.attach();
    const prior = deferred<Settings>();
    read.mockReturnValueOnce(prior.promise);
    if (result !== "success") read.mockRejectedValueOnce(new Error());
    else read.mockResolvedValueOnce({ ...ws.settings, profiles: [{ ...preset, icon }] });
    await check();
    expect(read).toHaveBeenCalledOnce();
    await ws.reviews.configure(true);
    ws.reviews.open();
    const deciding = ws.reviews.decide(ws.reviews.request!, true);
    await vi.advanceTimersByTimeAsync(0);
    prior.resolve(result === "newer" ? { ...ws.settings, profiles: [{ ...preset, icon: newer }] } : ws.settings);
    await deciding;
    expect(ws.reviews.outcome).toBe("saved");
    ws.reviews.close();
    expect(ws.settings.profiles[0]?.icon).toBe(result === "newer" ? newer : icon);
  } finally { ws.stop(); }
});

test("live settings and shortcut warnings translate in place and return only after repair", async () => {
  const { input, expected } = settingsWarnings;
  const withWarnings = (base: Settings): Settings => ({
    ...base, keys: input.keys, errors: [{ ...input.font }, input.legacy, { ...input.font }],
  });
  const { ws, read, check } = warningWorkspace(withWarnings);
  const displayed = () => ws.alerts.map(alert => alert.text);
  try {
    await ws.attach();
    ws.openNotices();
    const tab = ws.active;
    expect(displayed()).toEqual([expected.font.en, expected.legacy, expected.key.en, expected.ordinary]);
    const ids = ws.alerts.map(alert => alert.id);

    const settings = ws.settings;
    await ws.setLanguage("ja");
    expect(displayed()).toEqual([expected.font.ja, expected.legacy, expected.key.ja, expected.ordinary]);
    expect(ws.alerts.map(alert => alert.id)).toEqual(ids);
    expect(ws.settings).toBe(settings);
    expect(ws.active).toBe(tab);
    expect(read).not.toHaveBeenCalled();

    ws.dismissAlert(ws.alerts[0]!);
    ws.dismissAlert(ws.alerts[1]!);
    read.mockResolvedValueOnce(withWarnings(settings));
    await check();
    await ws.setLanguage("en");
    expect(displayed()).toEqual([expected.legacy, expected.ordinary]);

    read.mockResolvedValueOnce({ ...settings, errors: [], keys: {} });
    await check();
    expect(displayed()).toEqual([expected.ordinary]);
    await ws.setLanguage("ja");
    read.mockResolvedValueOnce(withWarnings(settings));
    await check();
    expect(displayed()).toEqual([expected.ordinary, expected.font.ja, expected.legacy, expected.key.ja]);
  } finally { ws.stop(); }
});

test("a settings read warning follows the language and dismissal survives polling until recovery", async () => {
  const { input, expected } = settingsWarnings;
  const { ws, read, check } = warningWorkspace(base => base);
  const displayed = () => ws.alerts.map(alert => alert.text);
  try {
    await ws.attach();
    read.mockImplementation(async () => { throw { ...input.read }; });
    await check();
    expect(displayed()).toEqual([expected.ordinary, expected.read.en]);
    const original = ws.alerts[1]!;
    await ws.setLanguage("ja");
    expect(displayed()).toEqual([expected.ordinary, expected.read.ja]);
    expect(ws.alerts[1]!.id).toBe(original.id);
    expect(read).toHaveBeenCalledTimes(1);

    ws.dismissAlert(original);
    await check();
    await ws.setLanguage("en");
    expect(displayed()).toEqual([expected.ordinary]);

    read.mockResolvedValueOnce(null);
    await check();
    await check();
    expect(displayed()).toEqual([expected.ordinary, expected.read.en]);
    read.mockResolvedValueOnce(null);
    await check();
    expect(displayed()).toEqual([expected.ordinary]);
  } finally { ws.stop(); }
});

test("a new tab opens with the key of the settings, and the old key stays with the program", () => {
  const ws = new Workspace();
  ws.ready = true;
  const press = (key: string, more = {}) => {
    const event = { key, preventDefault: vi.fn(), stopPropagation: vi.fn(), ...more };
    ws.key(event as unknown as KeyboardEvent);
    expect(event.stopPropagation).toHaveBeenCalledTimes(event.preventDefault.mock.calls.length);
    return event.preventDefault.mock.calls.length > 0;
  };
  ws.settings.keys = { new_tab: ["Alt+N"], close_tab: [] };
  expect(press("T", { ctrlKey: true, shiftKey: true })).toBe(false);
  expect(press("W", { ctrlKey: true, shiftKey: true })).toBe(false);
  // These belong to the terminal and to the rows of the sidebar.
  for (const key of ["F2", "Delete"]) expect(press(key)).toBe(false);
  expect(press("v", { ctrlKey: true })).toBe(false);
  expect(ws.creating).toBeUndefined();
  expect(press("n", { altKey: true, repeat: true })).toBe(true);
  expect(ws.creating).toBeUndefined();
  expect(press("n", { altKey: true })).toBe(true);
  expect(ws.creating).toBeDefined();
});

test("only a rename immediately after clicking a tab belongs to the row", () => {
  const ws = new Workspace();
  ws.ready = true;
  ws.repeat();
  const tab = ws.active!;
  const press = (key: string, more = {}) => {
    const event = { key, preventDefault: vi.fn(), stopPropagation: vi.fn(), ...more };
    ws.key(event as unknown as KeyboardEvent);
    expect(event.stopPropagation).toHaveBeenCalledTimes(event.preventDefault.mock.calls.length);
    return event.preventDefault.mock.calls.length > 0;
  };
  ws.clickTab(tab);
  expect(press("F2")).toBe(true);
  expect(ws.editing).toBe(tab);
  ws.editing = undefined;
  for (const first of ["a", "Delete", "Process"]) {
    ws.clickTab(tab);
    expect(press(first, { isComposing: first === "Process" })).toBe(false);
    expect(press("F2")).toBe(false);
  }
  ws.clickTab(tab);
  ws.clearClick();
  expect(press("F2")).toBe(false);
  ws.clickTab(tab);
  ws.select(tab.id);
  expect(press("F2")).toBe(false);
  ws.settings.keys = { rename: ["Ctrl+F4"] };
  ws.clickTab(tab);
  expect(press("F2")).toBe(false);
  ws.clickTab(tab);
  expect(press("Control")).toBe(false);
  expect(press("F4", { ctrlKey: true })).toBe(true);
  expect(ws.editing).toBe(tab);
});

test("keys for the tabs go round and by position", () => {
  const ws = new Workspace();
  ws.ready = true;
  ws.settings.keys = { next_tab: ["F6"], previous_tab: ["F7"], tab_2: ["Alt+2"] };
  const ids = [ws.repeat()!, ws.repeat()!, ws.repeat()!];
  const press = (key: string, altKey = false) => {
    ws.key({ key, altKey, preventDefault() {}, stopPropagation() {} } as unknown as KeyboardEvent);
    return ids.indexOf(ws.layout.active!);
  };
  expect([press("F6"), press("F6"), press("F7"), press("F7"), press("2", true)]).toEqual([0, 1, 0, 2, 1]);
});

test("the titles of the sidebar show the first key of the settings, or none", () => {
  const ws = new Workspace();
  ws.language = { preference: "en", locale: "en" };
  ws.ready = true;
  const titles = () => [...render(TabStrip, { props: { ws } }).body.matchAll(/title="([^"]*)"/g)].map(match => match[1]);
  expect(titles()).toEqual(expect.arrayContaining([
    fixture.shortcuts.newTab, fixture.shortcuts.nextAttention, fixture.shortcuts.search, fixture.shortcuts.openImage,
  ]));
  ws.settings.keys = { new_tab: ["Alt+N", "F9"], search: [], rename: ["F4"] };
  expect(titles()).toEqual(expect.arrayContaining([fixture.shortcuts.remappedNewTab, fixture.shortcuts.searchWithoutKey]));
  expect(ws.withKey(fixture.shortcuts.renameWithoutKey, "rename")).toBe(fixture.shortcuts.remappedRename);
});

test("the hint of a link names the key that copies", () => {
  const ws = new Workspace();
  ws.language = { preference: "en", locale: "en" };
  ws.repeat();
  const tab = ws.sessions.tabs[0]!;
  expect(tab.targetHint).toBe("");
  Reflect.set(tab, "linkHint", "copyLinkHint");
  expect(tab.targetHint).toBe(fixture.links.defaultCopyHint);
  ws.settings.keys = { copy: ["F8"] };
  expect(tab.targetHint).toBe(fixture.links.remappedCopyHint);
  ws.settings.keys = { copy: [] };
  expect(tab.targetHint).toBe(fixture.links.openHint);
});

test("the sidebar restores an update, replaces it on an event and follows the setting", async () => {
  vi.useFakeTimers();
  const ws = new Workspace();
  const sidebar = () => render(TabStrip, { props: { ws } }).body;
  vi.spyOn(ipc, "attach").mockResolvedValue({ epoch: 1, sessions: [] });
  vi.spyOn(ipc, "desktop").mockResolvedValue({ language: ws.language, layout: null, settings: ws.settings, retained: { tab: 0, group: 0 },
    update: { version: "0.2.0", important: false, notes: fixture.update.ordinaryNotes, problem: null } });
  vi.spyOn(ipc, "poll").mockReturnValue(new Promise(() => {}));
  vi.spyOn(ipc, "save").mockResolvedValue();
  vi.spyOn(ipc, "settings").mockResolvedValueOnce({ ...ws.settings, auto_update: false })
    .mockResolvedValueOnce({ ...ws.settings, auto_update: true });
  try {
    expect(sidebar()).not.toContain(fixture.update.restart);
    await ws.attach();
    const ordinary = sidebar();
    expect(ordinary).toContain('aria-live="polite"');
    expect(ordinary).toContain(fixture.update.available);
    expect(ordinary).toContain(fixture.update.applyOnRestart);
    expect(ordinary).toContain(fixture.update.restart);
    expect(ordinary).not.toContain(fixture.update.ordinaryNotes);
    ws.pendingUpdate = { version: "0.3.0", important: true, notes: fixture.update.richNotes, problem: null };
    const important = sidebar();
    expect(important).not.toContain("0.2.0");
    expect(important).toContain(fixture.update.important);
    expect(important).toContain(fixture.update.escapedNotes);
    expect(important).toContain(fixture.update.applyOnRestart);
    await vi.advanceTimersByTimeAsync(1000);
    expect(sidebar()).not.toContain(fixture.update.restart);
    await vi.advanceTimersByTimeAsync(1000);
    expect(sidebar()).toContain(fixture.update.important);
    ws.pendingUpdate = { version: "0.3.0", important: true, notes: fixture.update.repairNotes, problem: "previousFailure" };
    const problem = sidebar();
    expect(problem).toContain(fixture.update.previousFailure);
    ws.language = { preference: "en", locale: "en" };
    expect(sidebar()).toContain(fixture.update.previousFailureEnglish);
    ws.pendingUpdate = { ...ws.pendingUpdate, problem: { inUse: ["a.exe", "b.exe"] } };
    expect(sidebar()).toContain(fixture.update.closeBlockingPrograms);
    expect(problem).not.toContain(fixture.update.applyOnRestart);
    expect(problem).toContain(fixture.update.restart);
  } finally { ws.stop(); }
});

test("an update event received before desktop answers wins", async () => {
  const ws = new Workspace();
  vi.spyOn(ipc, "attach").mockResolvedValue({ epoch: 1, sessions: [] });
  vi.spyOn(ipc, "poll").mockReturnValue(new Promise(() => {}));
  vi.spyOn(ipc, "desktop").mockImplementation(async () => {
    ws.pendingUpdate = { version: "0.3.0", important: false, notes: "", problem: null };
    return { language: ws.language, layout: null, settings: ws.settings, retained: { tab: 0, group: 0 },
      update: { version: "0.2.0", important: true, notes: "old", problem: null } };
  });
  try {
    await ws.attach();
    expect(ws.update).toEqual({ version: "0.3.0", important: false, notes: "", problem: null });
  } finally { ws.stop(); }
});

test("a restored layout is inert and a rejected dialog entry does not create a tab", async () => {
  const ws = new Workspace();
  const layout = initial();
  const saved = { id: 9, name: "A", shell: "pwsh" as const, directory: "~", command: "dir" };
  layout.groups[0]!.tabs.push(saved);
  layout.active = saved.id;
  vi.spyOn(ipc, "attach").mockResolvedValue({ epoch: 1, sessions: [] });
  vi.spyOn(ipc, "desktop").mockResolvedValue({ language: ws.language, layout, update: null, retained: { tab: 0, group: 0 }, settings: {
    app: { font_families: [] }, terminal: defaults, new_tab: saved, profiles: [], sounds: ws.settings.sounds, sound_volume: 40, enabled: true, agent_text: true, auto_update: true, agent_settings: false, agent_replies: false, codex_questions: false, ai: null, keys: {}, errors: [],
  } });
  vi.spyOn(ipc, "poll").mockReturnValue(new Promise(() => {}));
  vi.mocked(ipc.checkFolder).mockRejectedValue(fixture.launch.badPath);
  try {
    await ws.attach();
    expect(ws.active?.command).toBe("dir");
    expect(ws.sessions.tabs).toHaveLength(0);
    await expect(openTab(ws, saved)).rejects.toBe(fixture.launch.badPath);
    expect(ws.tabs).toHaveLength(1);
    expect(ws.sessions.tabs).toHaveLength(0);
  } finally { ws.stop(); }
});

test("copy errors stay visible on the last screen after a shell exits", async () => {
  const ws = new Workspace();
  stubDisplay();
  vi.spyOn(ipc, "start").mockResolvedValue(null);
  vi.spyOn(ipc, "copy").mockRejectedValue("busy");
  const attach = vi.spyOn(Terminal.prototype, "attachCustomKeyEventHandler");
  const tab = ws.sessions.get(ws.repeat()!)!;
  const display = tab.mount(new EventTarget() as HTMLElement);
  try {
    tab.exit(0);
    vi.spyOn(display.terminal, "hasSelection").mockReturnValue(true);
    vi.spyOn(display.terminal, "getSelection").mockReturnValue("text");
    attach.mock.calls[0]![0]({ type: "keydown", key: "c", ctrlKey: true, preventDefault() {} } as KeyboardEvent);
    await Promise.resolve();
    expect(tab.error).toContain("busy");
  } finally { display.dispose(); }
});

test("the dialog starts and saves the folder that a path from home stands for", async () => {
  const ws = new Workspace();
  ws.saver = new Saver(1, ws.report);
  const save = vi.spyOn(ipc, "save").mockResolvedValue();
  const start = vi.spyOn(ipc, "start").mockResolvedValue(null);
  vi.mocked(ipc.checkFolder).mockResolvedValueOnce({ shell: "wsl:Ubuntu", directory: "/home/me/dev/app" });
  stubDisplay();
  const id = await openTab(ws, { shell: "wsl", directory: "~/dev/app" });
  const display = ws.sessions.get(id)!.mount(new EventTarget() as HTMLElement);
  try {
    expect(ipc.checkFolder).toHaveBeenCalledExactlyOnceWith({ shell: "wsl", directory: "~/dev/app" }, false);
    expect(ipc.validate).not.toHaveBeenCalled();
    expect(ipc.rememberFolder).toHaveBeenCalledExactlyOnceWith("wsl:Ubuntu", "/home/me/dev/app", undefined);
    await vi.waitFor(() => expect(start).toHaveBeenCalledOnce());
    expect(start.mock.calls[0]![2]).toEqual({ shell: "wsl:Ubuntu", directory: "/home/me/dev/app" });
    await vi.waitFor(() => expect(save).toHaveBeenCalled());
    expect(save.mock.calls[0]![1]!.groups[0]!.tabs[0]).toMatchObject({ shell: "wsl", directory: "/home/me/dev/app" });
  } finally {
    display.dispose();
    ws.saver.stop();
  }
});

test("profiles and trust use the live distribution after the WSL default changes", async () => {
  const ws = new Workspace();
  const checked = { shell: "wsl:Ubuntu" as const, directory: "/app" };
  const id = ws.open({ shell: "wsl", directory: "/app" }, checked, ws.current);
  const tab = ws.sessions.get(id)!;
  tab.event({ cwd: "/app" });
  ws.defaultWsl = "wsl:Debian";
  tab.git.untrusted = "/app";
  ws.askTrust(tab);
  expect(ws.confirm?.environment).toBe(ws.words.wslDistribution("Ubuntu"));
  ws.confirm = undefined;
  await ws.openProfile(claude);
  expect(ipc.checkFolder).toHaveBeenCalledWith(checked, true);
  expect(ws.tabs[0]!.shell).toBe("wsl");
  ws.duplicate(ws.tabs[0]);
  expect(ws.active?.shell).toBe("wsl:Ubuntu");
});

test("no shell starts elsewhere if the folder disappears during the question", async () => {
  const ws = new Workspace();
  const start = vi.spyOn(ipc, "start").mockResolvedValue(null);
  vi.mocked(ipc.validate).mockRejectedValueOnce(fixture.profile.gone);
  stubDisplay();
  const checked = { shell: "wsl:Ubuntu" as const, directory: "/app", undecided: { path: "/app", repository: true } };
  const id = ws.open({ shell: "wsl", directory: "/app", command: "claude" }, checked, ws.current, true);
  const display = ws.sessions.get(id)!.mount(new EventTarget() as HTMLElement);
  try {
    await vi.waitFor(() => expect(ws.messages.join()).toContain(fixture.profile.gone));
    expect(ipc.validate).toHaveBeenCalledExactlyOnceWith({ shell: "wsl:Ubuntu", directory: "/app" }, undefined);
    expect(start).not.toHaveBeenCalled();
  } finally { display.dispose(); }
});

test.each(["quitting", "confirm"])("dialog open asks for a retry when %s starts during validation", async reason => {
  const ws = new Workspace();
  const opening = openTab(ws, ws.settings.new_tab);
  if (reason === "quitting") ws.quitting = true;
  else ws.confirm = { message: fixture.exit.exampleQuestion, action: fixture.exit.exampleAction, accept() {} };
  await expect(opening).rejects.toThrow(fixture.profile.retryOpen);
  expect(ws.tabs).toHaveLength(0);
  expect(ws.sessions.tabs).toHaveLength(0);
});

test("a group removed during the check gets no tab", async () => {
  const ws = new Workspace();
  ws.newGroup();
  ws.editing = undefined;
  const group = ws.layout.groups[1]!;
  const opening = openTab(ws, ws.settings.new_tab, group);
  ws.deleteGroup(group);
  await expect(opening).rejects.toThrow(fixture.profile.groupRemoved);
  expect(ws.tabs).toHaveLength(0);
  expect(ipc.rememberFolder).not.toHaveBeenCalled();
});

test("a decision is stored for the place of the question and asks Git again, also if storing fails", async () => {
  const { ws, tabs: [other], flush } = gitTabs(1);
  const git = vi.spyOn(ipc, "git").mockResolvedValue({ kind: "untrusted", root: "/app" });
  await flush();
  const remember = vi.mocked(ipc.rememberFolder).mockRejectedValueOnce(fixture.trust.notStored);
  const checked = { shell: "wsl:Ubuntu" as const, directory: "/app/web", undecided: { path: "/app", repository: true } };
  git.mockResolvedValue(repository);
  const id = ws.open({ shell: "wsl", directory: "~/web", command: "claude" }, checked, ws.current, true);
  expect(ws.active).toMatchObject({ id, shell: "wsl", directory: "/app/web", command: "claude", name: "WSL" });
  await flush();
  expect(remember).toHaveBeenCalledExactlyOnceWith("wsl:Ubuntu", "/app/web", { path: "/app", trusted: true });
  expect(ws.messages).toEqual([fixture.trust.notStored]);
  expect(ws.tabs).toHaveLength(2);
  expect(other!.git.repo).toEqual(repository);
});

test("opening a place that needs no decision records only the folder", async () => {
  const { ws, flush } = gitTabs(1);
  const git = vi.spyOn(ipc, "git").mockResolvedValue(repository);
  await flush();
  git.mockClear();
  await openTab(ws, { shell: "pwsh", directory: "C:\\work" });
  await flush();
  expect(ipc.rememberFolder).toHaveBeenCalledExactlyOnceWith("pwsh", "C:\\work", undefined);
  expect(git).not.toHaveBeenCalled();
});

test("the dialog offers the folder of every tab and says which ones a shell reported", () => {
  const ws = new Workspace();
  ws.openNotices();
  const tabs = ["/a", "/b", "/c"].map(directory => {
    ws.settings.new_tab = { shell: "wsl:Ubuntu", directory };
    return ws.sessions.get(ws.repeat(ws.current, ws.tabs[0])!)!;
  });
  for (const tab of tabs) {
    tab.started = true;
    tab.event({ cwd: "/now" + tab.key.id });
  }
  tabs[1]!.event({ prompt: "A" });
  tabs[2]!.exit(0);
  ws.current.tabs.push({ id: 9, name: "A", shell: "pwsh", directory: "C:\\work" });
  expect(ws.places()).toEqual([
    { shell: "wsl:Ubuntu", directory: "/now2", reported: true },
    { shell: "wsl:Ubuntu", directory: "/b" },
    { shell: "wsl:Ubuntu", directory: "/c" },
    { shell: "pwsh", directory: "C:\\work" },
  ]);
});

test("a check of the default distribution names it", async () => {
  const ws = new Workspace();
  vi.mocked(ipc.checkFolder).mockResolvedValue({ shell: "wsl:Ubuntu", directory: "/a" });
  await ws.checkPlace({ shell: "wsl:Debian", directory: "/a" });
  expect(ws.defaultWsl).toBeUndefined();
  await ws.checkPlace({ shell: "wsl", directory: "/a" }, true);
  expect(ipc.checkFolder).toHaveBeenLastCalledWith({ shell: "wsl", directory: "/a" }, true);
  expect(ws.defaultWsl).toBe("wsl:Ubuntu");
});

const claude = { name: fixture.profile.claude, command: "claude" };
const ubuntu = { shell: "wsl:Ubuntu", directory: "/start" } as const;

// A tab with the shell and start folder, in the state that the case names.
function profileTab(state: string, start: Profile = ubuntu) {
  const ws = new Workspace();
  ws.settings.new_tab = { ...start };
  if (state === "notices") ws.openNotices();
  else if (state === fixture.profile.notStarted) {
    ws.current.tabs.push({ id: 9, name: "A", ...start });
    ws.select(9);
  } else if (state !== "none") {
    const tab = ws.sessions.get(ws.repeat()!)!;
    tab.started = true;
    if (state !== "silent") tab.event({ cwd: start.shell.startsWith("wsl") ? "/now" : "C:\\now" });
    if (state === "unknown") tab.event({ prompt: "A" });
  }
  ws.settings.new_tab = { shell: "powershell", directory: "C:\\default" };
  return ws;
}

const windows = { shell: "pwsh", directory: "C:\\start" } as const;
test.each<[string, string, Profile | undefined, Partial<Profile>, Profile & { reported?: boolean }]>([
  [fixture.profile.ownFolder, "running", undefined, { shell: "wsl:Debian", directory: "~/dev" }, { shell: "wsl:Debian", directory: "~/dev" }],
  [fixture.profile.ownFolderNoTab, "none", undefined, { shell: "wsl", directory: "~" }, { shell: "wsl", directory: "~" }],
  [fixture.profile.reportedFolder, "running", undefined, {}, { shell: "wsl:Ubuntu", directory: "/now", reported: true }],
  [fixture.profile.startFolder, fixture.profile.notStarted, undefined, {}, { shell: "wsl:Ubuntu", directory: "/start" }],
  [fixture.profile.sameDistribution, "running", undefined, { shell: "wsl:ubuntu" }, { shell: "wsl:ubuntu", directory: "/now", reported: true }],
  [fixture.profile.otherPowerShell, "running", windows, { shell: "powershell" }, { shell: "powershell", directory: "C:\\now", reported: true }],
])("a profile opens at %s (%s)", async (_, state, start, fields, { shell, directory, reported }) => {
  const ws = profileTab(state, start);
  const count = ws.tabs.length;
  const preset = { ...claude, ...fields };
  const summary = ws.profileDescription(preset);
  expect(summary).toContain(claude.command);
  expect(summary).toContain(ws.shellLabel(shell));
  expect(summary).toContain(directory);
  await ws.openProfile(preset);
  expect(ipc.checkFolder).toHaveBeenCalledExactlyOnceWith({ shell, directory }, !!reported);
  expect(ws.creating).toBeUndefined();
  expect(ws.tabs).toHaveLength(count + 1);
  expect(ws.active).toMatchObject({ shell, directory, command: "claude", name: fixture.profile.claude });
  expect(ipc.rememberFolder).toHaveBeenCalledExactlyOnceWith(shell, directory, undefined);
  expect(ws.messages).toEqual([]);
});

test.each<[string, Partial<Profile>, Profile & { reported?: boolean }, string | undefined]>([
  ["none", {}, { shell: "powershell", directory: "C:\\default" }, undefined],
  ["none", { shell: "wsl" }, { shell: "wsl", directory: "~" }, undefined],
  ["notices", {}, { shell: "powershell", directory: "C:\\default" }, undefined],
  ["notices", { shell: "wsl" }, { shell: "wsl", directory: "~" }, undefined],
  ["silent", {}, { shell: "wsl:Ubuntu", directory: "/start", reported: false }, fixture.profile.unknownFolder],
  ["unknown", {}, { shell: "wsl:Ubuntu", directory: "/now", reported: true }, fixture.profile.unknownFolder],
  ["running", { shell: "wsl:Debian" }, { shell: "wsl:Debian", directory: "~" }, fixture.profile.otherEnvironment],
  ["running", { shell: "wsl" }, { shell: "wsl", directory: "~" }, fixture.profile.otherEnvironment],
  [fixture.profile.notStarted, { shell: "pwsh" }, { shell: "pwsh", directory: "C:\\default" }, fixture.profile.otherEnvironment],
])("a profile without a usable folder asks for one (%s, %j)", async (state, fields, place, problem) => {
  const ws = profileTab(state);
  const count = ws.tabs.length;
  const preset = { ...claude, ...fields };
  expect(ws.profileDescription(preset)).toContain(ws.words.startDirectory);
  await ws.openProfile(preset);
  expect(ipc.checkFolder).not.toHaveBeenCalled();
  expect(ws.tabs).toHaveLength(count);
  expect(ws.creating).toMatchObject({ group: ws.current, preset, place });
  if (problem) expect(render(NewTab, { props: { ws, request: ws.creating! } }).body).toContain(problem);
  else expect(ws.creating!.problem).toBeUndefined();
});

test("a profile whose folder is refused or undecided opens the dialog, filled in", async () => {
  const ws = profileTab("running");
  const place = { shell: "wsl:Ubuntu", directory: "/now", reported: true };
  vi.mocked(ipc.checkFolder).mockRejectedValueOnce("refused");
  await ws.openProfile(claude);
  expect(ws.creating).toEqual({ group: ws.current, preset: claude, place, problem: "refused", checked: undefined });
  ws.creating = undefined;
  const checked = { shell: "wsl:Ubuntu" as const, directory: "/now", undecided: { path: "/", repository: true } };
  vi.mocked(ipc.checkFolder).mockResolvedValueOnce(checked);
  await ws.openProfile(claude);
  expect(ws.creating).toEqual({ group: ws.current, preset: claude, place, checked });
  expect(ws.tabs).toHaveLength(1);
  expect(ipc.rememberFolder).not.toHaveBeenCalled();
});

test("the profile dialog translates its current-folder warning when a pending language change finishes", async () => {
  const ws = profileTab("silent");
  ws.language = { preference: "en", locale: "en" };
  ws.ready = true;
  const change = deferred<Awaited<ReturnType<typeof ipc.setLanguage>>>();
  vi.spyOn(ipc, "setLanguage").mockReturnValue(change.promise);
  const pending = ws.setLanguage("ja");
  await ws.openProfile(claude);
  const request = ws.creating!;
  const dialog = () => render(NewTab, { props: { ws, request } }).body;
  expect(dialog()).toContain(operationAlerts.en.folderUnknown);

  change.resolve({ preference: "ja", locale: "ja" });
  await pending;
  expect(ws.creating).toBe(request);
  expect(dialog()).toContain(operationAlerts.ja.folderUnknown);
  expect(dialog()).not.toContain(operationAlerts.en.folderUnknown);
});

test("opening a profile and duplicating its tab take independent copies of the icon", async () => {
  const ws = profileTab("running");
  const icon = 'glyph:["A",""]';
  const preset = { ...claude, icon };
  await ws.openProfile(preset);
  const original = ws.active!;
  preset.icon = "";
  expect(original.icon).toBe(icon);
  ws.duplicate(original);
  original.icon = undefined;
  expect(ws.active!.icon).toBe(icon);
  expect(ws.active!.command).toBeUndefined();
  ws.repeat();
  expect(ws.active!.icon).toBeUndefined();
});

test("two quick clicks on a profile open one tab", async () => {
  const ws = profileTab("running");
  await Promise.all([ws.openProfile(claude), ws.openProfile(claude)]);
  expect(ipc.checkFolder).toHaveBeenCalledOnce();
  expect(ws.tabs).toHaveLength(2);
  ws.select(1);
  await ws.openProfile(claude);
  expect(ws.tabs).toHaveLength(3);
});

test.each(["group", "question", "dialog", fixture.profile.renaming])("a profile gives way to what began during its check: %s", async reason => {
  const ws = profileTab("running");
  ws.newGroup();
  ws.editing = undefined;
  const group = ws.current;
  const answer = deferred<Checked>();
  vi.mocked(ipc.checkFolder).mockReturnValueOnce(answer.promise);
  const opening = ws.openProfile(claude);
  const question = { message: fixture.exit.exampleQuestion, action: fixture.exit.exampleAction, accept() {} };
  if (reason === "group") {
    ws.deleteGroup(group);
    ws.confirm!.accept();
    ws.confirm = undefined;
  } else if (reason === "question") ws.confirm = question;
  else if (reason === "dialog") ws.newTab();
  else ws.editing = ws.active;
  const { creating } = ws;
  answer.resolve({ ...ubuntu, ...(reason.startsWith("undecided") && { undecided: { path: "/start", repository: false } }) });
  await opening;
  expect(ws.tabs).toHaveLength(1);
  expect(ws.creating).toBe(creating);
  expect(ws.messages).toEqual([reason === "group"
    ? fixture.profile.removedDestination
    : fixture.profile.tryAgain]);
});

test("a failed list of distributions is asked for again", async () => {
  const ws = new Workspace();
  const list = vi.spyOn(ipc, "distributions").mockRejectedValueOnce("failed").mockResolvedValue(["Ubuntu"]);
  await ws.loadDistributions();
  expect([ws.distributions, ws.distributionsFailed]).toEqual([undefined, true]);
  await ws.loadDistributions();
  expect([ws.distributions, ws.distributionsFailed]).toEqual([["Ubuntu"], false]);
  expect(list).toHaveBeenCalledTimes(2);
});

test("notification activation selects before showing the window and leaves the previous tab unread", async () => {
  const ws = new Workspace();
  const target = ws.repeat()!;
  const old = ws.repeat()!;
  for (const tab of ws.sessions.tabs) tab.outputUnread = true;
  vi.spyOn(ipc, "selected").mockImplementation(async request => {
    expect(request).toBe(12);
    expect(ws.layout.active).toBe(target);
    ws.focused = true;
    ws.seen();
  });
  await ws.activate(target, 12);
  expect(ws.sessions.get(target)?.unread).toBe(false);
  expect(ws.sessions.get(old)?.unread).toBe(true);
  expect(ws.messages).toEqual([]);
});

test("attention starts at the manual selection, follows new waits and skips exited or resolved ones", () => {
  vi.spyOn(ipc, "keepNotices").mockResolvedValue();
  const ws = new Workspace();
  ws.ready = ws.focused = true;
  ws.settings.enabled = false;
  const start = () => ws.sessions.get(ws.repeat()!)!;
  const a = start(), b = start(), error = start(), result = start();
  ws.openNotices();
  a.event({ state: "blocked", msg: fixture.notice.reviewMessage });
  b.event({ state: "blocked", msg: fixture.notice.question });
  error.event({ state: "error", msg: fixture.notice.errorMessage });
  result.event({ state: "done", msg: fixture.notice.resultMessage });
  ws.select(a.key.id);
  expect(ws.nextAttention?.id).toBe(b.key.id);
  ws.key({ key: "A", ctrlKey: true, shiftKey: true, preventDefault() {}, stopPropagation() {} } as KeyboardEvent);
  expect(ws.active?.id).toBe(b.key.id);
  expect(ws.nextAttention?.id).toBe(error.key.id);
  a.event({ state: "working" });
  a.event({ state: "blocked", msg: fixture.notice.repeatMessage });
  const jump = () => {
    const target = ws.nextAttention;
    ws.attention();
    expect(ws.active).toBe(target);
    return target?.id;
  };
  expect([jump(), jump(), jump(), jump()]).toEqual([1, 3, 4, 1]);
  ws.openNotices();
  expect([jump(), jump()]).toEqual([1, 2]);
  a.exit(0);
  expect(ws.nextAttention).toBeUndefined();
  b.event({ state: "working" });
  ws.openNotices();
  expect(ws.nextAttention).toBeUndefined();
});

test("focus and visibility control unread state, agent text can be disabled and activation opens a group", async () => {
  vi.useFakeTimers();
  const notice = vi.spyOn(ipc, "notice").mockResolvedValue();
  const ws = new Workspace();
  ws.settings.agent_text = false;
  ws.focused = true;
  await openTab(ws, { name: "A", shell: "wsl", directory: "~" });
  const a = ws.sessions.tabs[0]!;
  a.event({ state: "done" });
  expect(a.unread).toBe(false);
  ws.focused = false;
  a.event({ state: "done", msg: "hidden" });
  expect(a.unread).toBe(false);
  a.event({ state: "working" });
  a.event({ state: "done", msg: "hidden" });
  expect(a.unread).toBe(true);
  await vi.waitFor(() => expect(notice).toHaveBeenCalledExactlyOnceWith(
    1, { lines: ["A", fixture.notice.done] },
    { epoch: 0, owner: { generation: a.key.generation, status: "done", entry: a.stateNotice } },
  ));
  ws.focused = true;
  ws.seen();
  expect(a.unread).toBe(false);
  await vi.waitFor(() => expect(notice).toHaveBeenLastCalledWith(1, null, { epoch: 0 }));
  ws.newGroup();
  ws.editing = undefined;
  await openTab(ws, { shell: "pwsh", directory: "~" }, ws.layout.groups[1]!);
  a.event({ state: "blocked", kind: "auth" });
  a.event({ state: "blocked", kind: "question" });
  await vi.advanceTimersByTimeAsync(300);
  expect(ws.notices.cards).toMatchObject([{ kind: "question", entry: { tab: 1 } }]);
  expect(noticeLabel(ws.notices.cards[0]!.entry, ws.locale)).toBe(fixture.notice.question);
  expect(notice).toHaveBeenCalledTimes(2);
  expect(ws.notices.list[0]).toMatchObject({ label: fixture.notice.question, kind: "question", unread: true });
  ws.layout.groups[0]!.collapsed = true;
  ws.attention();
  expect(ws.active?.id).toBe(1);
  expect(a.state).toBe("blocked");
  expect(ws.layout.groups[0]!.collapsed).toBe(false);
  expect(ws.notices.cards).toHaveLength(0);
  expect(notice).toHaveBeenCalledTimes(2);
});

test("window close counts running sessions once and a prompt tab closes without a question", async () => {
  vi.spyOn(ipc, "background").mockResolvedValue([]);
  const ws = new Workspace();
  const destroy = vi.fn().mockResolvedValue(undefined);
  await openTab(ws, { shell: "pwsh", directory: "~" });
  await openTab(ws, { shell: "powershell", directory: "~" });
  const prompt = ws.sessions.tabs[0]!;
  prompt.event({ prompt: "A" });
  prompt.event({ state: "shell" });
  await ws.close(ws.tabs[0]!);
  expect(ws.confirm).toBeUndefined();
  expect(ws.sessions.tabs).toHaveLength(1);
  await ws.requestExit(destroy);
  expect(ws.confirm?.message).toContain(fixture.exit.singleTab);
  ws.confirm?.accept();
  await vi.waitFor(() => expect(destroy).toHaveBeenCalledOnce());
});

function promptTab(ws: Workspace) {
  const tab = ws.sessions.get(ws.repeat()!)!;
  tab.event({ prompt: "A" });
  return tab;
}

test("restart skips the question for ended and unstarted tabs and never destroys the window", async () => {
  const ws = new Workspace();
  promptTab(ws).exit(0);
  ws.current.tabs.push({ id: 2, name: "A", shell: "pwsh", directory: "~" });
  vi.spyOn(ipc, "background").mockResolvedValue([]);
  const destroy = vi.spyOn(Window.prototype, "destroy").mockResolvedValue();
  const restart = vi.spyOn(ipc, "restartToUpdate").mockResolvedValue();
  await Promise.all([ws.restartToUpdate(), ws.restartToUpdate()]);
  expect(ipc.background).not.toHaveBeenCalled();
  expect(ws.confirm).toBeUndefined();
  expect(restart).toHaveBeenCalledExactlyOnceWith();
  expect(destroy).not.toHaveBeenCalled();
});

test("cancelling a restart at an idle prompt keeps the session and saves nothing", async () => {
  const ws = new Workspace();
  const tab = promptTab(ws);
  ws.saver = new Saver(1, ws.report);
  vi.spyOn(ipc, "background").mockResolvedValue([]);
  const save = vi.spyOn(ipc, "save").mockResolvedValue();
  const restart = vi.spyOn(ipc, "restartToUpdate").mockResolvedValue();
  await ws.restartToUpdate();
  expect(ws.confirm?.message).toBe(fixture.update.confirm);
  expect(ws.confirm?.action).toBe(fixture.update.confirmAction);
  ws.confirm = undefined;
  expect(ws.quitting).toBe(false);
  expect(ws.sessions.get(tab.key.id)).toBe(tab);
  expect(save).not.toHaveBeenCalled();
  expect(restart).not.toHaveBeenCalled();
});

test("restart counts foreground and background work once and waits for the layout to be saved", async () => {
  const ws = new Workspace();
  const a = promptTab(ws), b = promptTab(ws), c = promptTab(ws);
  promptTab(ws);
  a.event({ prompt: "C" });
  c.event({ prompt: "C" });
  vi.spyOn(ipc, "background").mockResolvedValue([a.key.id, b.key.id]);
  const restart = vi.spyOn(ipc, "restartToUpdate").mockResolvedValue();
  ws.saver = new Saver(1, ws.report);
  let saved!: () => void;
  const save = vi.spyOn(ipc, "save").mockReturnValue(new Promise(resolve => saved = resolve));
  await ws.restartToUpdate();
  expect(ws.confirm?.message).toBe(fixture.update.confirmWithThreeTabs);
  expect(ws.confirm?.action).toBe(fixture.update.confirmAction);
  expect(save).not.toHaveBeenCalled();
  expect(ipc.setExitAccepted).not.toHaveBeenCalled();
  ws.confirm!.accept();
  await vi.waitFor(() => expect(save).toHaveBeenCalledExactlyOnceWith(1, expect.objectContaining({ active: 4 }), true));
  expect(ipc.setExitAccepted).toHaveBeenCalledExactlyOnceWith(ws.sessions.epoch, 1, true);
  expect(vi.mocked(ipc.setExitAccepted).mock.invocationCallOrder[0]).toBeLessThan(save.mock.invocationCallOrder[0]!);
  expect(restart).not.toHaveBeenCalled();
  saved();
  await vi.waitFor(() => expect(restart).toHaveBeenCalledExactlyOnceWith());
});

test("restart asks again before discarding unsaved changes", async () => {
  const ws = new Workspace();
  promptTab(ws);
  ws.saver = new Saver(1, ws.report);
  vi.spyOn(ipc, "background").mockResolvedValue([]);
  vi.spyOn(ipc, "save").mockRejectedValue("failed");
  const restart = vi.spyOn(ipc, "restartToUpdate").mockResolvedValue();
  await ws.restartToUpdate();
  await ws.confirm!.accept();
  expect(ws.confirm?.message).toBe(fixture.update.confirmUnsaved);
  expect(ws.confirm?.action).toBe(fixture.update.confirmUnsavedAction);
  expect(restart).not.toHaveBeenCalled();
  expect(ws.acceptsNotifications).toBe(true);
  expect(vi.mocked(ipc.setExitAccepted).mock.calls).toEqual([[0, 1, true], [0, 2, false]]);
  await ws.confirm!.accept();
  expect(ipc.setExitAccepted).toHaveBeenLastCalledWith(0, 3, true);
  expect(restart).toHaveBeenCalledExactlyOnceWith();
});

test("an unanswered notification command cannot hold up exit", async () => {
  vi.useFakeTimers();
  const ws = new Workspace();
  const accepted = deferred<void>();
  vi.mocked(ipc.setExitAccepted).mockReturnValueOnce(accepted.promise);
  const destroy = vi.fn().mockResolvedValue(undefined);
  const exiting = ws.requestExit(destroy);
  await vi.advanceTimersByTimeAsync(999);
  expect(ws.acceptsNotifications).toBe(false);
  expect(ipc.setExitAccepted).toHaveBeenCalledExactlyOnceWith(0, 1, true);
  expect(destroy).not.toHaveBeenCalled();
  await vi.advanceTimersByTimeAsync(1);
  await exiting;
  expect(destroy).toHaveBeenCalledOnce();
  accepted.resolve();
});

test("a rejected restart reports the reason and leaves the page usable", async () => {
  const ws = new Workspace();
  const focus = vi.spyOn(ws, "focus");
  vi.spyOn(ipc, "background").mockResolvedValue([]);
  vi.spyOn(ipc, "restartToUpdate").mockRejectedValue(fixture.update.filesUnavailable);
  await ws.restartToUpdate();
  await vi.waitFor(() => expect(ws.quitting).toBe(false));
  expect(ws.messages).toEqual([fixture.update.filesUnavailable]);
  expect(focus).toHaveBeenCalled();
  expect(ws.repeat()).toBe(1);
});

test("a close during reattachment waits for restored tabs or leaves the native question in charge", async () => {
  const ws = new Workspace();
  const ack = vi.spyOn(ipc, "acknowledgeClose").mockResolvedValue(true);
  const destroy = vi.fn().mockResolvedValue(undefined);
  await ws.windowClose(1, Promise.resolve(), destroy);
  expect(ack).not.toHaveBeenCalled();
  const restored = Promise.resolve().then(() => {
    ws.repeat();
    ws.ready = true;
  });
  await ws.windowClose(2, restored, destroy);
  expect(ack).toHaveBeenCalledExactlyOnceWith(2);
  expect(ws.confirm).toBeDefined();
  ws.confirm = undefined;
  ack.mockResolvedValue(false);
  await ws.windowClose(3, restored, destroy);
  expect(ack).toHaveBeenLastCalledWith(3);
  expect(ws.confirm).toBeUndefined();
  expect(ipc.setExitAccepted).not.toHaveBeenCalled();
  expect(destroy).not.toHaveBeenCalled();
});

test("window close keeps its questions for running programs and a failed save", async () => {
  const ws = new Workspace();
  ws.repeat();
  ws.saver = new Saver(1, ws.report);
  vi.spyOn(ipc, "background").mockResolvedValue([]);
  vi.spyOn(ipc, "save").mockRejectedValue("failed");
  const destroy = vi.fn().mockResolvedValue(undefined);
  await ws.requestExit(destroy);
  expect(ws.confirm?.message).toBe(fixture.exit.confirmOneTab);
  expect(ws.confirm?.action).toBe(fixture.exit.confirmAction);
  await ws.confirm!.accept();
  expect(ws.confirm?.message).toBe(fixture.exit.confirmUnsaved);
  expect(ws.confirm?.action).toBe(fixture.exit.confirmUnsavedAction);
  expect(destroy).not.toHaveBeenCalled();
  await ws.confirm!.accept();
  expect(destroy).toHaveBeenCalledOnce();
});

test.each(["background", "failure", "started"])("a prompt close asks once for %s", async reason => {
  const ws = new Workspace();
  const tab = promptTab(ws);
  const entry = ws.active!;
  const close = vi.spyOn(ws.sessions, "close");
  const check = vi.spyOn(ipc, "background").mockResolvedValue(reason === "background" ? [entry.id] : []);
  if (reason === "failure") check.mockRejectedValue("failed");
  const pending = ws.close(entry);
  if (reason === "started") tab.event({ prompt: "C" });
  await ws.close(entry);
  await pending;
  const question = ws.confirm;
  expect(question?.message).toContain(entry.name);
  await ws.close(entry);
  expect(ws.confirm).toBe(question);
  expect(check).toHaveBeenCalledExactlyOnceWith(0, [tab.key]);
  expect(close).not.toHaveBeenCalled();
  question!.accept();
  expect(close).toHaveBeenCalledExactlyOnceWith(tab);
  expect(ws.tabs).toHaveLength(0);
});

test("closing two prompt tabs at once checks and closes each once", async () => {
  const ws = new Workspace();
  const a = promptTab(ws), b = promptTab(ws);
  const check = vi.spyOn(ipc, "background").mockResolvedValue([]);
  const close = vi.spyOn(ws.sessions, "close");
  await Promise.all([ws.close(ws.tabs[0]!), ws.close(ws.tabs[1]!)]);
  expect(check.mock.calls).toEqual([[0, [a.key]], [0, [b.key]]]);
  expect(close).toHaveBeenCalledTimes(2);
  expect(ws.tabs).toHaveLength(0);
  expect(ws.confirm).toBeUndefined();
});

test.each([true, false])("concurrent checks keep the first question when the second tab has work=%s", async work => {
  const ws = new Workspace();
  const a = promptTab(ws), b = promptTab(ws);
  ws.tabs[0]!.name = fixture.exit.firstTabName;
  vi.spyOn(ipc, "background").mockResolvedValueOnce([a.key.id]).mockResolvedValueOnce(work ? [b.key.id] : []);
  await Promise.all([ws.close(ws.tabs[0]!), ws.close(ws.tabs[1]!)]);
  expect(ws.confirm?.message).toContain(fixture.exit.firstTabName);
  expect(ws.sessions.get(a.key.id)).toBe(a);
  expect(ws.sessions.get(b.key.id)).toBe(work ? b : undefined);
});

test.each([true, false])("exit supersedes a pending tab close with work=%s", async work => {
  const ws = new Workspace();
  const tab = promptTab(ws);
  const destroy = vi.fn().mockResolvedValue(undefined);
  const close = vi.spyOn(ws.sessions, "close");
  const check = vi.spyOn(ipc, "background").mockResolvedValueOnce([]).mockResolvedValue(work ? [tab.key.id] : []);
  await Promise.all([ws.close(ws.active!), ws.requestExit(destroy), ws.requestExit(destroy)]);
  expect(check).toHaveBeenCalledTimes(2);
  expect(close).not.toHaveBeenCalled();
  if (work) {
    expect(ws.confirm?.message).toContain(fixture.exit.singleTab);
    expect(destroy).not.toHaveBeenCalled();
    ws.confirm!.accept();
  } else expect(ws.confirm).toBeUndefined();
  await vi.waitFor(() => expect(destroy).toHaveBeenCalledOnce());
});

test("a late tab check cannot close the tab after exit is cancelled", async () => {
  const ws = new Workspace();
  const tab = promptTab(ws);
  let finish!: (ids: number[]) => void;
  vi.spyOn(ipc, "background").mockReturnValueOnce(new Promise(resolve => finish = resolve))
    .mockResolvedValueOnce([tab.key.id]);
  const pending = ws.close(ws.active!);
  await ws.requestExit(vi.fn());
  expect(ws.confirm?.message).toContain(fixture.exit.singleTab);
  ws.confirm = undefined;
  finish([]);
  await pending;
  expect(ws.sessions.get(tab.key.id)).toBe(tab);
  expect(ws.confirm).toBeUndefined();
});

test("a tab that exits during a double close is removed once without asking", async () => {
  const ws = new Workspace();
  const tab = promptTab(ws);
  const check = vi.spyOn(ipc, "background").mockResolvedValue([tab.key.id]);
  const close = vi.spyOn(ws.sessions, "close");
  const first = ws.close(ws.active!);
  const second = ws.close(ws.active!);
  tab.exit(0);
  await Promise.all([first, second]);
  expect(check).toHaveBeenCalledOnce();
  expect(close).toHaveBeenCalledOnce();
  expect(ws.confirm).toBeUndefined();
  expect(ws.tabs).toHaveLength(0);
});

test("a late close answer cannot close a replacement session with the same key", async () => {
  const ws = new Workspace();
  const tab = promptTab(ws);
  vi.spyOn(ipc, "background").mockResolvedValue([]);
  const pending = ws.close(ws.active!);
  void ws.sessions.close(tab);
  ws.start(ws.active!);
  const replacement = ws.sessions.get(tab.key.id);
  await pending;
  expect(replacement).not.toBe(tab);
  expect(ws.sessions.get(tab.key.id)).toBe(replacement);
  expect(ws.tabs).toHaveLength(1);
  expect(ws.confirm).toBeUndefined();
});

test("exit checks all tabs together, counts current work once and blocks new starts", async () => {
  const ws = new Workspace();
  const a = promptTab(ws), b = promptTab(ws), c = promptTab(ws), d = promptTab(ws);
  const check = vi.spyOn(ipc, "background").mockResolvedValue([a.key.id, b.key.id]);
  const destroy = vi.fn().mockResolvedValue(undefined);
  const pending = ws.requestExit(destroy);
  void ws.requestExit(destroy);
  expect(ws.repeat()).toBeUndefined();
  b.exit(0);
  c.event({ prompt: "C" });
  await pending;
  expect(check).toHaveBeenCalledExactlyOnceWith(0, [a.key, b.key, c.key, d.key]);
  expect(ws.confirm?.message).toContain(fixture.exit.twoTabs);
  expect(ws.repeat()).toBeUndefined();
  expect(destroy).not.toHaveBeenCalled();
  ws.confirm!.accept();
  await vi.waitFor(() => expect(destroy).toHaveBeenCalledOnce());
});

test("exit asks after a failed check and closes once after a clean retry", async () => {
  const ws = new Workspace();
  promptTab(ws);
  vi.spyOn(ipc, "background").mockRejectedValueOnce("failed").mockResolvedValue([]);
  const destroy = vi.fn().mockResolvedValue(undefined);
  await ws.requestExit(destroy);
  expect(ws.confirm?.message).toContain(fixture.exit.singleTab);
  expect(destroy).not.toHaveBeenCalled();
  ws.confirm = undefined;
  await Promise.all([ws.requestExit(destroy), ws.requestExit(destroy)]);
  expect(ws.confirm).toBeUndefined();
  expect(destroy).toHaveBeenCalledOnce();
});

test("notification failure is reported once and leaves unread marks intact", async () => {
  vi.useFakeTimers();
  const ws = new Workspace();
  const notify = vi.spyOn(ipc, "notice").mockRejectedValue("disabled");
  await openTab(ws, { shell: "wsl", directory: "~" });
  const tab = ws.sessions.tabs[0]!;
  tab.event({ state: "done" });
  await vi.advanceTimersByTimeAsync(300);
  await vi.waitFor(() => expect(ws.messages).toHaveLength(1));
  ws.dismissAlert(ws.alerts[0]!);
  tab.event({ state: "error" });
  await vi.advanceTimersByTimeAsync(300);
  await vi.waitFor(() => expect(notify).toHaveBeenCalledTimes(2));
  expect(ws.messages).toHaveLength(0);
  expect(tab.unread).toBe(true);
});

test("removing a nonempty group waits for confirmation and does not end its sessions", async () => {
  const ws = new Workspace();
  await openTab(ws, { shell: "wsl", directory: "~" });
  const tab = ws.sessions.tabs[0]!;
  ws.newGroup();
  ws.editing = undefined;
  ws.deleteGroup(ws.layout.groups[0]!);
  expect(ws.layout.groups).toHaveLength(2);
  ws.confirm?.accept();
  expect(ws.layout.groups).toHaveLength(1);
  expect(ws.active?.id).toBe(tab.key.id);
  expect(ws.sessions.get(tab.key.id)).toBe(tab);
});

async function questionTab() {
  vi.useFakeTimers();
  stubDisplay();
  vi.spyOn(ipc, "start").mockResolvedValue(null);
  vi.spyOn(ipc, "keepNotices").mockResolvedValue();
  const send = vi.spyOn(ipc, "input").mockResolvedValue(true);
  const ws = new Workspace();
  const other = ws.sessions.get(ws.repeat()!)!;
  const tab = ws.sessions.get(ws.repeat()!)!;
  const display = tab.mount(new EventTarget() as HTMLElement);
  const { terminal } = display;
  const press = (key = "ArrowLeft", repeat = false) => {
    const data = key === "Enter" ? "\r" : "\x1b[1;2D";
    const domEvent = { key, shiftKey: key === "ArrowLeft", repeat };
    Reflect.get(terminal, "_core")._onKey.fire({ key: data, domEvent });
    terminal.input(data, true);
  };
  ws.focused = true;
  tab.event({ state: "working" });
  await vi.advanceTimersByTimeAsync(0);
  return { ws, tab, other, send, press, question: { notice: { text: notices.question } },
    cards: () => ws.notices.cards.map(card => card.entry.id),
    close() { ws.stop(); display.dispose(); } };
}

test("opening a standard question in place dismisses only its popup", async () => {
  const { ws, tab, other, question, press, cards, close } = await questionTab();
  try {
    other.event(question);
    tab.event(question);
    await vi.advanceTimersByTimeAsync(300);
    const previous = cards();
    expect(previous).toHaveLength(2);
    tab.event(question);
    await vi.advanceTimersByTimeAsync(300);
    press("Enter");
    press("ArrowLeft", true);
    await vi.advanceTimersByTimeAsync(0);
    expect(cards()).toHaveLength(3);
    press();
    press("Enter");
    await vi.advanceTimersByTimeAsync(0);
    expect(cards()).toEqual(previous);
    expect(ws.notices.questions).toHaveLength(3);
    expect(tab.state).toBe("working");
    press();
    await vi.advanceTimersByTimeAsync(0);
    expect(cards()).toEqual(previous);

    tab.event(question);
    await vi.advanceTimersByTimeAsync(300);
    tab.event({ state: "blocked", kind: "question", msg: notices.body });
    press();
    await vi.advanceTimersByTimeAsync(0);
    expect(ws.notices.cards[0]?.entry).toMatchObject({ status: "blocked", kind: "question" });
    tab.event({ state: "working" });
    press();
    await vi.advanceTimersByTimeAsync(0);
    expect(cards()).toEqual([ws.notices.questions[0]!.id, ...previous]);
  } finally {
    close();
  }
});

test("a delayed key closes the popup visible at keydown and preserves pending questions and sound", async () => {
  const { ws, tab, question, send, press, cards, close } = await questionTab();
  try {
    ws.settings.sounds.question = true;
    const play = vi.spyOn(NoticeSound.prototype, "play").mockImplementation(() => {});
    tab.event(question);
    press();
    await vi.advanceTimersByTimeAsync(300);
    const first = ws.notices.questions[0]!.id;
    expect(cards()).toEqual([first]);
    const accepted = deferred<boolean>();
    send.mockReturnValueOnce(accepted.promise);
    tab.event(question);
    press();
    await vi.advanceTimersByTimeAsync(300);
    const second = ws.notices.questions[0]!.id;
    expect(cards()).toEqual([second, first]);
    expect(play).toHaveBeenCalledTimes(2);
    accepted.resolve(true);
    await vi.advanceTimersByTimeAsync(0);
    expect(cards()).toEqual([second]);
    expect(ws.notices.questions).toHaveLength(2);
  } finally {
    close();
  }
});

test("a dropped, rejected or retrying key leaves the question visible until accepted", async () => {
  const { tab, question, send, press, cards, close } = await questionTab();
  try {
    tab.event(question);
    await vi.advanceTimersByTimeAsync(300);
    const paste = deferred<undefined>();
    tab.input.paste(() => paste.promise);
    press();
    paste.resolve(undefined);
    await vi.advanceTimersByTimeAsync(0);
    expect(send).not.toHaveBeenCalled();
    expect(cards()).toHaveLength(1);
    send.mockRejectedValueOnce(new Error()).mockResolvedValueOnce(false);
    press();
    await vi.advanceTimersByTimeAsync(0);
    expect(cards()).toHaveLength(1);
    press();
    await vi.advanceTimersByTimeAsync(7);
    expect(cards()).toHaveLength(1);
    await vi.advanceTimersByTimeAsync(1);
    expect(send).toHaveBeenCalledTimes(3);
    expect(cards()).toEqual([]);
  } finally {
    close();
  }
});

test.each(["shell", "working"])("a key retried after returning to %s leaves the previous question visible", async target => {
  const { tab, question, send, press, cards, close } = await questionTab();
  try {
    tab.event(question);
    await vi.advanceTimersByTimeAsync(300);
    send.mockResolvedValueOnce(false);
    press();
    await vi.advanceTimersByTimeAsync(0);
    if (target === "shell") tab.event({ prompt: "D" });
    else {
      tab.event({ state: "done" });
      tab.event({ state: "working" });
    }
    await vi.advanceTimersByTimeAsync(8);
    expect(send).toHaveBeenCalledTimes(2);
    expect(cards()).toHaveLength(1);
  } finally {
    close();
  }
});

test("selecting text at the shell prompt leaves a previous question visible", async () => {
  const { tab, question, press, cards, close } = await questionTab();
  try {
    tab.event(question);
    await vi.advanceTimersByTimeAsync(300);
    tab.event({ prompt: "D" });
    press();
    await vi.advanceTimersByTimeAsync(0);
    expect(cards()).toHaveLength(1);
    tab.event({ prompt: "C" });
    press();
    await vi.advanceTimersByTimeAsync(0);
    expect(cards()).toHaveLength(1);
  } finally {
    close();
  }
});

function pasteTabs() {
  stubDisplay();
  vi.spyOn(ipc, "start").mockResolvedValue(null);
  const read = vi.spyOn(ipc, "paste").mockResolvedValue(fixture.paste.linesWithTrailingNewline);
  const send = vi.spyOn(ipc, "input").mockResolvedValue(true);
  const ws = new Workspace();
  const make = () => {
    const tab = ws.sessions.get(ws.repeat()!)!;
    const host = new EventTarget();
    const { terminal } = tab.mount(host as HTMLElement);
    const focus = vi.fn();
    // The headless test has no DOM. paste clears this field after sending the text.
    Object.assign(Reflect.get(terminal, "_core"), { textarea: { value: "", focus } });
    const rightClick = async () => {
      for (const type of ["mousedown", "contextmenu"]) {
        host.dispatchEvent(Object.assign(new Event(type), { button: 2, shiftKey: false }));
      }
      await new Promise(resolve => setTimeout(resolve));
    };
    return { tab, focus, rightClick };
  };
  return { ws, read, send, first: make(), second: make(),
    close() { for (const tab of ws.sessions.tabs) { tab.stop(); tab.display?.dispose(); } } };
}

test("an accepted paste goes to the tab of the click and a cancelled one nowhere", async () => {
  const { ws, send, first, close } = pasteTabs();
  try {
    ws.select(first.tab.key.id);
    await first.rightClick();
    expect(ws.confirm?.message).toBe(fixture.paste.confirmEnding);
    expect(ws.confirm?.action).toBe(fixture.paste.confirmAction);
    expect(ws.confirm?.detail).toBe(fixture.paste.lines);
    const { cancel } = ws.confirm!;
    ws.confirm = undefined;
    cancel!();
    await new Promise(resolve => setTimeout(resolve));
    expect(send).not.toHaveBeenCalled();

    await first.rightClick();
    const { accept } = ws.confirm!;
    ws.confirm = undefined;
    first.focus.mockClear();
    accept();
    await vi.waitFor(() => expect(send).toHaveBeenCalledExactlyOnceWith(
      ws.sessions.epoch, first.tab.key, fixture.paste.linesWithCarriageReturns, false, 0));
    await vi.waitFor(() => expect(first.focus).toHaveBeenCalled());
  } finally { close(); }
});

test("a long paste shortens only the displayed line and still sends the full text", async () => {
  const { ws, read, send, first, close } = pasteTabs();
  try {
    ws.select(first.tab.key.id);
    const prefix = "x".repeat(255);
    const long = prefix + fixture.paste.emoji + "a".repeat(8000);
    const next = "b".repeat(256);
    read.mockResolvedValueOnce(long + "\r\n" + next);
    await first.rightClick();
    expect(ws.confirm?.message).toBe(fixture.paste.confirmTwoLines);
    expect(ws.confirm?.shortened).toBe(true);
    expect(ws.confirm?.detail).toBe(prefix + "…\n" + next);
    ws.confirm!.accept();
    await vi.waitFor(() => expect(send).toHaveBeenCalledExactlyOnceWith(
      ws.sessions.epoch, first.tab.key, long + "\r" + next, false, 0));
  } finally { close(); }
});

test.each([fixture.paste.interruptedByTab, fixture.paste.interruptedByDialog, fixture.paste.interruptedByQuestion, fixture.paste.interruptedByRename, "quitting", "exited"])(
  "a paste that needs a question is dropped during: %s", async reason => {
  const { ws, read, send, first, second, close } = pasteTabs();
  try {
    ws.select(first.tab.key.id);
    const question = { message: fixture.exit.exampleQuestion, action: fixture.exit.exampleAction, accept() {} };
    if (reason === fixture.paste.interruptedByTab) ws.select(second.tab.key.id);
    else if (reason === fixture.paste.interruptedByDialog) ws.newTab();
    else if (reason === fixture.paste.interruptedByQuestion) ws.confirm = question;
    else if (reason === fixture.paste.interruptedByRename) ws.editing = ws.active;
    else if (reason === "quitting") ws.quitting = true;
    else first.tab.exit(0);
    await first.rightClick();
    expect(read).toHaveBeenCalledOnce();
    expect(ws.confirm).toBe(reason === fixture.paste.interruptedByQuestion ? question : undefined);
    expect(send).not.toHaveBeenCalled();
    // Nothing is lost without a word, except in a tab that has ended.
    expect(ws.alerts.some(alert => alert.text.includes(fixture.paste.retry))).toBe(!["quitting", "exited"].includes(reason));
  } finally { close(); }
});

test.each([
  ["a\nb\r", true, fixture.paste.confirmEnding, "a\nb"],
  ["a\nb\r\n", true, fixture.paste.confirmEnding, "a\nb"],
  ["a\nb", true, fixture.paste.confirmTwoLines, "a\nb"],
  ["a\r\n", true, fixture.paste.confirmSingleLine, "a"],
  ["a\r\nb\rc\nd\n\n", false, fixture.paste.confirmFiveLines, "a\nb\nc\nd\n"],
  ["1\n2\n3\n4\n5\n6", false, fixture.paste.confirmSixLines, fixture.paste.truncatedPreview],
])("the paste question for %j counts lines and shows the first five", (text, runs, message, detail) => {
  const { ws, first, close } = pasteTabs();
  try {
    ws.select(first.tab.key.id);
    void ws.askPaste(first.tab, text, runs);
    expect(ws.confirm?.message).toBe(message);
    expect(ws.confirm?.detail).toBe(detail);
  } finally { close(); }
});
