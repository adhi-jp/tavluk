import { afterEach, beforeEach, test, vi, expect } from "vitest";
import { Workspace } from "../../src/lib/workspace.svelte";
import { ipc } from "../../src/lib/ipc";
import { initial } from "../../src/lib/model";
import { defaults } from "../../src/lib/settings";

beforeEach(() => {
  vi.stubGlobal("document", { getElementById: () => null, querySelector: () => null });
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
  expect(ws.messages.join("")).toContain("開けません");
  expect(browser).toHaveBeenCalledExactlyOnceWith("https://example.invalid/file.png");
  expect(image).toHaveBeenCalledExactlyOnceWith(location, ["file://server/file.png"]);
  const candidates = ["created output a.png", "output a.png", "a.png"];
  ws.follow(tab, location, candidates, false);
  expect(image).toHaveBeenLastCalledWith(location, candidates);
  expect(image).toHaveBeenCalledTimes(2);
});

test("repeat uses the source shell's last directory, including from another group's menu", () => {
  const ws = new Workspace();
  ws.settings.new_tab = { shell: "wsl:Ubuntu", directory: "/saved" };
  const id = ws.repeat()!;
  const source = ws.active!;
  ws.repeat();
  expect(ws.active?.directory).toBe("/saved");
  const tab = ws.sessions.get(id)!;
  tab.event({ cwd: "file://host/tmp/a%20b" });
  tab.event({ prompt: "C" });
  ws.newGroup();
  ws.editing = undefined;
  ws.repeat(ws.layout.groups[1], source);
  expect(ws.active).toMatchObject({ shell: "wsl:Ubuntu", directory: "/tmp/a b" });
  expect(source.directory).toBe("/saved");
  ws.sessions.get(ws.active!.id)!.event({ cwd: "/changed" });
  ws.repeat();
  expect(ws.active?.directory).toBe("/changed");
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

test("held new and close shortcuts are consumed without repeating", () => {
  const ws = new Workspace();
  ws.ready = true;
  const preventDefault = vi.fn();
  const press = (key: string, repeat: boolean) => ws.key({
    key, ctrlKey: true, shiftKey: true, repeat, preventDefault: () => preventDefault(), stopPropagation() {},
  } as KeyboardEvent);
  press("T", false);
  press("T", true);
  expect(ws.tabs).toHaveLength(1);
  press("W", true);
  expect(ws.confirm).toBeUndefined();
  press("W", false);
  expect(ws.confirm).toBeDefined();
  expect(preventDefault).toHaveBeenCalledTimes(4);
});

test("settings messages clear on repair and dismissed errors wait for recovery or a change", async () => {
  vi.useFakeTimers();
  const ws = new Workspace();
  const settings = { terminal: defaults, new_tab: ws.settings.new_tab, enabled: true, errors: ["syntax"] };
  vi.spyOn(ipc, "attach").mockResolvedValue({ epoch: 1, sessions: [] });
  vi.spyOn(ipc, "desktop").mockResolvedValue({ layout: null, settings, warning: "layout" });
  vi.spyOn(ipc, "poll").mockReturnValue(new Promise(() => {}));
  vi.spyOn(ipc, "save").mockResolvedValue();
  const read = vi.spyOn(ipc, "settings").mockResolvedValue(settings);
  const check = () => vi.advanceTimersByTimeAsync(1000);
  try {
    await ws.attach();
    expect(ws.messages).toEqual(["syntax", "layout"]);
    ws.messages = ["layout"];
    await check();
    expect(ws.messages).toEqual(["layout"]);
    read.mockResolvedValueOnce({ ...settings, errors: ["other"] });
    await check();
    expect(ws.messages).toEqual(["layout", "other"]);
    read.mockResolvedValueOnce({ ...settings, errors: [] });
    await check();
    expect(ws.messages).toEqual(["layout"]);
    read.mockRejectedValue("unreadable");
    await check();
    expect(ws.messages).toEqual(["layout", "unreadable"]);
    ws.messages = ["layout"];
    await check();
    expect(ws.messages).toEqual(["layout"]);
    read.mockResolvedValueOnce(null);
    await check();
    await check();
    expect(ws.messages).toEqual(["layout", "unreadable"]);
    read.mockResolvedValueOnce(null);
    await check();
    expect(ws.messages).toEqual(["layout"]);
  } finally { ws.stop(); }
});

test("a restored layout is inert and a rejected dialog entry does not create a tab", async () => {
  const ws = new Workspace();
  const layout = initial();
  const saved = { id: 9, name: "A", shell: "pwsh" as const, directory: "~", command: "dir" };
  layout.groups[0]!.tabs.push(saved);
  layout.active = saved.id;
  vi.spyOn(ipc, "attach").mockResolvedValue({ epoch: 1, sessions: [] });
  vi.spyOn(ipc, "desktop").mockResolvedValue({ layout, settings: {
    terminal: defaults, new_tab: saved, enabled: true, errors: [],
  } });
  vi.spyOn(ipc, "poll").mockReturnValue(new Promise(() => {}));
  vi.spyOn(ipc, "validate").mockRejectedValue("bad path");
  try {
    await ws.attach();
    expect(ws.active?.command).toBe("dir");
    expect(ws.sessions.tabs).toHaveLength(0);
    await expect(ws.open(saved)).rejects.toBe("bad path");
    expect(ws.tabs).toHaveLength(1);
    expect(ws.sessions.tabs).toHaveLength(0);
  } finally { ws.stop(); }
});

test("notification activation selects before showing the window and leaves the previous tab unread", async () => {
  const ws = new Workspace();
  const target = ws.repeat()!;
  const old = ws.repeat()!;
  for (const tab of ws.sessions.tabs) tab.unread = true;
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

test("focus and visibility control unread state, notifications exclude messages and activation opens a group", async () => {
  vi.spyOn(ipc, "validate").mockResolvedValue();
  const notice = vi.spyOn(ipc, "notice").mockResolvedValue();
  const ws = new Workspace();
  ws.focused = true;
  await ws.open({ name: "A", shell: "wsl", directory: "~" });
  const a = ws.sessions.tabs[0]!;
  a.event({ state: "done" });
  expect(a.unread).toBe(false);
  ws.focused = false;
  a.event({ state: "done", msg: "hidden" });
  expect(a.unread).toBe(false);
  a.event({ state: "working" });
  a.event({ state: "done", msg: "hidden" });
  expect(a.unread).toBe(true);
  await vi.waitFor(() => expect(notice.mock.calls).toEqual([[1, { name: "A", label: "完了" }]]));
  ws.focused = true;
  ws.seen();
  expect(a.unread).toBe(false);
  await vi.waitFor(() => expect(notice).toHaveBeenLastCalledWith(1, null));
  ws.newGroup();
  ws.editing = undefined;
  await ws.open({ shell: "pwsh", directory: "~" }, ws.layout.groups[1]!);
  a.event({ state: "blocked", kind: "auth" });
  a.event({ state: "blocked", kind: "question" });
  ws.layout.groups[0]!.collapsed = true;
  ws.attention();
  expect(ws.active?.id).toBe(1);
  expect(a.state).toBe("blocked");
  expect(ws.layout.groups[0]!.collapsed).toBe(false);
  await vi.waitFor(() => expect(notice).toHaveBeenCalledTimes(4));
});

test("window close counts running sessions once and a prompt tab closes without a question", async () => {
  vi.spyOn(ipc, "validate").mockResolvedValue();
  const ws = new Workspace();
  const destroy = vi.fn().mockResolvedValue(undefined);
  await ws.open({ shell: "pwsh", directory: "~" });
  await ws.open({ shell: "powershell", directory: "~" });
  const prompt = ws.sessions.tabs[0]!;
  prompt.event({ prompt: "A" });
  prompt.event({ state: "shell" });
  ws.close(ws.tabs[0]!);
  expect(ws.confirm).toBeUndefined();
  expect(ws.sessions.tabs).toHaveLength(1);
  ws.requestExit(destroy);
  expect(ws.confirm?.message).toContain("1 個");
  ws.confirm?.accept();
  await vi.waitFor(() => expect(destroy).toHaveBeenCalledOnce());
});

test("notification failure is reported once and leaves unread marks intact", async () => {
  const ws = new Workspace();
  vi.spyOn(ipc, "validate").mockResolvedValue();
  const notify = vi.spyOn(ipc, "notice").mockRejectedValue("disabled");
  await ws.open({ shell: "wsl", directory: "~" });
  const tab = ws.sessions.tabs[0]!;
  tab.event({ state: "done" });
  await vi.waitFor(() => expect(ws.messages).toHaveLength(1));
  ws.messages = [];
  tab.event({ state: "error" });
  await vi.waitFor(() => expect(notify).toHaveBeenCalledTimes(2));
  expect(ws.messages).toHaveLength(0);
  expect(tab.unread).toBe(true);
});

test("removing a nonempty group waits for confirmation and does not end its sessions", async () => {
  const ws = new Workspace();
  vi.spyOn(ipc, "validate").mockResolvedValue();
  await ws.open({ shell: "wsl", directory: "~" });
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
