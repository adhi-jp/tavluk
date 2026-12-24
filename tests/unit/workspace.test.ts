import { afterEach, beforeEach, test, vi, expect } from "vitest";
import { Workspace } from "../../src/lib/workspace.svelte";
import { ipc } from "../../src/lib/ipc";
import { initial } from "../../src/lib/model";
import { defaults } from "../../src/lib/settings";

beforeEach(() => {
  vi.stubGlobal("document", { getElementById: () => null, querySelector: () => null });
  vi.spyOn(ipc, "validate").mockImplementation(async profile => profile.directory);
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
  const settings = { terminal: defaults, new_tab: ws.settings.new_tab, enabled: true, agent_text: true, ai: null, errors: ["syntax"] };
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
    terminal: defaults, new_tab: saved, enabled: true, agent_text: true, ai: null, errors: [],
  } });
  vi.spyOn(ipc, "poll").mockReturnValue(new Promise(() => {}));
  vi.mocked(ipc.validate).mockRejectedValue("bad path");
  try {
    await ws.attach();
    expect(ws.active?.command).toBe("dir");
    expect(ws.sessions.tabs).toHaveLength(0);
    await expect(ws.open(saved)).rejects.toBe("bad path");
    expect(ws.tabs).toHaveLength(1);
    expect(ws.sessions.tabs).toHaveLength(0);
  } finally { ws.stop(); }
});

test.each(["quitting", "confirm"])("dialog open asks for a retry when %s starts during validation", async reason => {
  const ws = new Workspace();
  const opening = ws.open(ws.settings.new_tab);
  if (reason === "quitting") ws.quitting = true;
  else ws.confirm = { message: "終了しますか？", action: "終了", accept() {} };
  await expect(opening).rejects.toThrow("もう一度「開く」を押してください。");
  expect(ws.tabs).toHaveLength(0);
  expect(ws.sessions.tabs).toHaveLength(0);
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
  a.event({ state: "blocked", msg: "確認" });
  b.event({ state: "blocked", msg: "質問" });
  error.event({ state: "error", msg: "失敗" });
  result.event({ state: "done", msg: "結果" });
  ws.select(a.key.id);
  expect(ws.nextAttention?.id).toBe(b.key.id);
  ws.key({ key: "A", ctrlKey: true, shiftKey: true, preventDefault() {}, stopPropagation() {} } as KeyboardEvent);
  expect(ws.active?.id).toBe(b.key.id);
  expect(ws.nextAttention?.id).toBe(error.key.id);
  a.event({ state: "working" });
  a.event({ state: "blocked", msg: "もう一度" });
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
  await vi.waitFor(() => expect(notice.mock.calls).toEqual([[1, { lines: ["A", "完了"] }]]));
  ws.focused = true;
  ws.seen();
  expect(a.unread).toBe(false);
  await vi.waitFor(() => expect(notice).toHaveBeenLastCalledWith(1, null));
  ws.newGroup();
  ws.editing = undefined;
  await ws.open({ shell: "pwsh", directory: "~" }, ws.layout.groups[1]!);
  a.event({ state: "blocked", kind: "auth" });
  a.event({ state: "blocked", kind: "question" });
  await vi.advanceTimersByTimeAsync(300);
  expect(notice).toHaveBeenLastCalledWith(1, { lines: ["A", "質問"] });
  expect(ws.notices.list[0]?.label).toBe("認証待ち");
  ws.layout.groups[0]!.collapsed = true;
  ws.attention();
  expect(ws.active?.id).toBe(1);
  expect(a.state).toBe("blocked");
  expect(ws.layout.groups[0]!.collapsed).toBe(false);
  await vi.waitFor(() => expect(notice).toHaveBeenCalledTimes(4));
});

test("window close counts running sessions once and a prompt tab closes without a question", async () => {
  vi.spyOn(ipc, "background").mockResolvedValue([]);
  const ws = new Workspace();
  const destroy = vi.fn().mockResolvedValue(undefined);
  await ws.open({ shell: "pwsh", directory: "~" });
  await ws.open({ shell: "powershell", directory: "~" });
  const prompt = ws.sessions.tabs[0]!;
  prompt.event({ prompt: "A" });
  prompt.event({ state: "shell" });
  await ws.close(ws.tabs[0]!);
  expect(ws.confirm).toBeUndefined();
  expect(ws.sessions.tabs).toHaveLength(1);
  await ws.requestExit(destroy);
  expect(ws.confirm?.message).toContain("1 個");
  ws.confirm?.accept();
  await vi.waitFor(() => expect(destroy).toHaveBeenCalledOnce());
});

function promptTab(ws: Workspace) {
  const tab = ws.sessions.get(ws.repeat()!)!;
  tab.event({ prompt: "A" });
  return tab;
}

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
  ws.tabs[0]!.name = "first";
  vi.spyOn(ipc, "background").mockResolvedValueOnce([a.key.id]).mockResolvedValueOnce(work ? [b.key.id] : []);
  await Promise.all([ws.close(ws.tabs[0]!), ws.close(ws.tabs[1]!)]);
  expect(ws.confirm?.message).toContain("first");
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
    expect(ws.confirm?.message).toContain("1 個");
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
  expect(ws.confirm?.message).toContain("1 個");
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
  expect(ws.confirm?.message).toContain("2 個");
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
  expect(ws.confirm?.message).toContain("1 個");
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
  await ws.open({ shell: "wsl", directory: "~" });
  const tab = ws.sessions.tabs[0]!;
  tab.event({ state: "done" });
  await vi.advanceTimersByTimeAsync(300);
  await vi.waitFor(() => expect(ws.messages).toHaveLength(1));
  ws.messages = [];
  tab.event({ state: "error" });
  await vi.advanceTimersByTimeAsync(300);
  await vi.waitFor(() => expect(notify).toHaveBeenCalledTimes(2));
  expect(ws.messages).toHaveLength(0);
  expect(tab.unread).toBe(true);
});

test("removing a nonempty group waits for confirmation and does not end its sessions", async () => {
  const ws = new Workspace();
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
