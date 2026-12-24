import { afterEach, beforeEach, expect, test, vi } from "vitest";
import { render } from "svelte/server";
import { tick } from "svelte";
import Notices from "../../src/components/Notices.svelte";
import TabStrip from "../../src/components/TabStrip.svelte";
import { Workspace } from "../../src/lib/workspace.svelte";
import { ipc } from "../../src/lib/ipc";
import { expose } from "../../src/lib/e2e";
import { initial, moveTab } from "../../src/lib/model";

beforeEach(() => {
  vi.stubGlobal("document", { getElementById: () => null, querySelector: () => null });
  vi.spyOn(ipc, "keepNotices").mockResolvedValue();
  vi.spyOn(ipc, "notice").mockResolvedValue();
});
afterEach(() => { vi.restoreAllMocks(); vi.unstubAllGlobals(); vi.useRealTimers(); });

function terminal(ws: Workspace, name = "A") {
  const tab = ws.sessions.get(ws.repeat()!)!;
  ws.active!.name = name;
  return tab;
}

const states = [
  ["done", "完了"], ["blocked", "承認待ち"], ["error", "エラー"],
] as const;

test.each(states)("an untitled message and %s in one burst give one entry and one toast", async (state, label) => {
  vi.useFakeTimers();
  const ws = new Workspace();
  const tab = terminal(ws);
  tab.event({ notice: { text: "本文" } });
  if (state === "error") tab.event({ notice: { text: "返答", answer: true } });
  expect(ws.notices.list).toEqual([]);
  expect(ipc.notice).not.toHaveBeenCalled();
  tab.event({ state, msg: state === "done" ? undefined : "詳細" });
  expect(ws.notices.list).toMatchObject([{ tab: 1, label, text: "本文", state: true, unread: true }]);
  await vi.advanceTimersByTimeAsync(300);
  expect(ws.notices.unread).toBe(1);
  expect(ipc.notice).toHaveBeenCalledExactlyOnceWith(1, { lines: ["A", label, "本文"] });
});

test.each(states)("%s marks the tab immediately and joins the following untitled message", async (state, label) => {
  vi.useFakeTimers();
  const ws = new Workspace();
  const tab = terminal(ws);
  tab.event({ state });
  expect(tab.unread).toBe(true);
  vi.advanceTimersByTime(299);
  expect(ws.notices.list).toEqual([]);
  expect(ipc.notice).not.toHaveBeenCalled();
  tab.event({ notice: { text: "本文" } });
  expect(ws.notices.list).toMatchObject([{ tab: 1, label, text: "本文", state: true, unread: true }]);
  expect(ipc.notice).toHaveBeenCalledExactlyOnceWith(1, { lines: ["A", label, "本文"] });
  await vi.advanceTimersByTimeAsync(300);
  expect(ws.notices.list).toHaveLength(1);
  expect(ipc.notice).toHaveBeenCalledTimes(1);
});

test.each(states)("%s without text keeps its label through exit and arrives at 300 ms", async (state, label) => {
  vi.useFakeTimers();
  const ws = new Workspace();
  const tab = terminal(ws);
  tab.event({ state });
  vi.advanceTimersByTime(100);
  tab.exit(1);
  vi.advanceTimersByTime(199);
  expect(ws.notices.list).toEqual([]);
  expect(ipc.notice).not.toHaveBeenCalled();
  await vi.advanceTimersByTimeAsync(1);
  expect(ws.notices.list).toMatchObject([{ tab: 1, label, text: "", state: true, unread: true }]);
  expect(ipc.notice).toHaveBeenCalledExactlyOnceWith(1, { lines: ["A", label] });
});

test("a state change releases the previous notice even when the new state is silent", async () => {
  vi.useFakeTimers();
  const ws = new Workspace();
  const tab = terminal(ws);
  tab.event({ state: "blocked", kind: "auth" });
  vi.advanceTimersByTime(100);
  tab.event({ state: "blocked", kind: "question" });
  expect(ws.notices.list).toEqual([]);
  tab.event({ state: "working" });
  expect(ws.notices.list).toMatchObject([{ label: "認証待ち", text: "" }]);
  expect(ipc.notice).toHaveBeenCalledExactlyOnceWith(1, { lines: ["A", "認証待ち"] });
  await vi.advanceTimersByTimeAsync(300);
  expect(ws.notices.list).toHaveLength(1);
  expect(ipc.notice).toHaveBeenCalledTimes(1);
});

test("a new state gets its own wait and takes only its tab's message", async () => {
  vi.useFakeTimers();
  const ws = new Workspace();
  const a = terminal(ws);
  const b = terminal(ws, "B");
  a.event({ state: "done" });
  vi.advanceTimersByTime(200);
  a.event({ state: "blocked" });
  b.event({ notice: { text: "別" } });
  await vi.advanceTimersByTimeAsync(299);
  a.event({ notice: { text: "承認" } });
  await vi.advanceTimersByTimeAsync(300);
  expect(ws.notices.list.map(n => [n.tab, n.label, n.text])).toEqual([
    [2, "", "別"], [1, "承認待ち", "承認"], [1, "完了", ""],
  ]);
  expect(vi.mocked(ipc.notice).mock.calls).toEqual([
    [1, { lines: ["A", "完了"] }], [1, { lines: ["A", "承認待ち", "承認"] }], [2, { lines: ["B", "別"] }],
  ]);
});

test("a state with details and a titled message each release a waiting state first", async () => {
  vi.useFakeTimers();
  const ws = new Workspace();
  const tab = terminal(ws);
  tab.event({ state: "done" });
  tab.event({ state: "error", msg: "失敗" });
  expect(ws.notices.list.map(n => [n.label, n.text])).toEqual([["エラー", "失敗"], ["完了", ""]]);
  await vi.advanceTimersByTimeAsync(100);
  tab.event({ state: "blocked" });
  tab.event({ notice: { title: "結果", text: "本文" } });
  expect(ws.notices.list.map(n => n.label)).toEqual(["結果", "承認待ち", "エラー", "完了"]);
  await vi.advanceTimersByTimeAsync(300);
  expect(vi.mocked(ipc.notice).mock.calls).toEqual([
    [1, { lines: ["A", "完了"] }], [1, { lines: ["A", "エラー", "失敗"] }],
    [1, { lines: ["A", "承認待ち"] }], [1, { lines: ["A", "結果", "本文"] }],
  ]);
});

test.each(["", "本文"])("a waiting state delivered in view is read without a toast (text=%s)", async text => {
  vi.useFakeTimers();
  const ws = new Workspace();
  const tab = terminal(ws);
  tab.event({ state: "error" });
  vi.advanceTimersByTime(299);
  ws.focused = true;
  ws.seen();
  if (text) tab.event({ notice: { text } });
  await vi.advanceTimersByTimeAsync(1);
  expect(tab.unread).toBe(false);
  expect(ws.notices.list).toMatchObject([{ label: "エラー", text, state: true, unread: false }]);
  expect(ipc.notice).not.toHaveBeenCalled();
});

test("a question alone waits in its own tab and checks focus at delivery", async () => {
  vi.useFakeTimers();
  const ws = new Workspace();
  const a = terminal(ws);
  ws.focused = true;
  a.event({ state: "working" });
  a.event({ notice: { text: "続行？" } });
  vi.advanceTimersByTime(1);
  const b = terminal(ws, "B");
  ws.focused = false;
  b.event({ state: "done" });
  vi.advanceTimersByTime(298);
  expect(ws.notices.list).toEqual([]);
  expect(ipc.notice).not.toHaveBeenCalled();
  await vi.advanceTimersByTimeAsync(1);
  expect(ws.notices.list).toMatchObject([{ tab: 1, text: "続行？", label: "", unread: true, state: false }]);
  expect(ipc.notice).toHaveBeenCalledExactlyOnceWith(1, { lines: ["A", "続行？"] });
  await vi.advanceTimersByTimeAsync(1);
  expect(ws.notices.list).toMatchObject([{ tab: 2, text: "" }, { tab: 1, text: "続行？" }]);
  expect(ipc.notice).toHaveBeenCalledTimes(2);
  expect(ipc.notice).toHaveBeenLastCalledWith(2, { lines: ["B", "完了"] });
  expect(a.state).toBe("working");
  expect(a.unread).toBe(false);
});

test("a watched tab leaves the waiting message alone and forgets the answer on the state change", async () => {
  vi.useFakeTimers();
  const ws = new Workspace();
  const tab = terminal(ws);
  tab.event({ notice: { text: "本文" } });
  tab.event({ notice: { text: "返答", answer: true } });
  ws.focused = true;
  tab.event({ state: "blocked", msg: "承認" });
  vi.advanceTimersByTime(299);
  expect(ws.notices.list).toEqual([]);
  await vi.advanceTimersByTimeAsync(1);
  expect(ws.notices.list).toMatchObject([{ label: "", text: "本文", unread: false }]);
  expect(ipc.notice).not.toHaveBeenCalled();
  expect(tab.unread).toBe(false);
  ws.focused = false;
  tab.event({ state: "done" });
  await vi.advanceTimersByTimeAsync(300);
  expect(ipc.notice).toHaveBeenCalledExactlyOnceWith(1, { lines: ["A", "完了"] });
});

test("a second message releases the first and a titled message releases both in order", async () => {
  vi.useFakeTimers();
  const ws = new Workspace();
  const tab = terminal(ws);
  tab.event({ notice: { text: "一" } });
  vi.advanceTimersByTime(200);
  tab.event({ notice: { text: "二" } });
  expect(ws.notices.list).toMatchObject([{ text: "一" }]);
  await vi.advanceTimersByTimeAsync(100);
  expect(ipc.notice).toHaveBeenCalledExactlyOnceWith(1, { lines: ["A", "一"] });
  tab.event({ notice: { title: "結果", text: "三" } });
  expect(ws.notices.list.map(n => n.text)).toEqual(["三", "二", "一"]);
  await vi.advanceTimersByTimeAsync(300);
  expect(vi.mocked(ipc.notice).mock.calls).toEqual([
    [1, { lines: ["A", "一"] }], [1, { lines: ["A", "二"] }], [1, { lines: ["A", "結果", "三"] }],
  ]);
  expect(ws.notices.unread).toBe(3);
});

test("two answers before done keep only the newest, even across a repeated state report", async () => {
  vi.useFakeTimers();
  const ws = new Workspace();
  const tab = terminal(ws);
  tab.event({ state: "working" });
  tab.event({ notice: { answer: true, text: "初稿" } });
  tab.event({ notice: { answer: true, text: "最終稿" } });
  tab.event({ state: "working", msg: "作業" });
  await vi.advanceTimersByTimeAsync(1000);
  expect(tab.unread).toBe(false);
  expect(ws.notices.list).toEqual([]);
  expect(ipc.notice).not.toHaveBeenCalled();
  tab.event({ state: "done" });
  expect(ws.notices.list).toMatchObject([{ label: "完了", text: "最終稿", unread: true, state: true }]);
  expect(ipc.notice).toHaveBeenCalledExactlyOnceWith(1, { lines: ["A", "完了", "最終稿"] });
});

test.each(["blocked", "working"] as const)("an answer expires on a change to %s", async state => {
  vi.useFakeTimers();
  const ws = new Workspace();
  const tab = terminal(ws);
  tab.event({ notice: { answer: true, text: "古い" } });
  tab.event({ state });
  await tick();
  tab.event({ state: "done" });
  await vi.advanceTimersByTimeAsync(300);
  const labels = state === "working" ? ["完了"] : ["承認待ち", "完了"];
  expect(vi.mocked(ipc.notice).mock.calls).toEqual(labels.map(label => [1, { lines: ["A", label] }]));
  expect(ws.notices.list.map(n => n.text)).toEqual(labels.map(() => ""));
});

test("state text takes precedence over answers and is never repeated as unread message text", async () => {
  vi.useFakeTimers();
  const ws = new Workspace();
  const tab = terminal(ws);
  tab.event({ state: "blocked", kind: "question", msg: "続行？" });
  await tick();
  tab.event({ notice: { answer: true, text: "代替" } });
  tab.event({ state: "done", msg: "詳細" });
  await tick();
  tab.event({ state: "error" });
  await vi.advanceTimersByTimeAsync(300);
  expect(vi.mocked(ipc.notice).mock.calls).toEqual([
    [1, { lines: ["A", "質問", "続行？"] }], [1, { lines: ["A", "完了", "詳細"] }], [1, { lines: ["A", "エラー"] }],
  ]);
  expect(ws.notices.list.map(n => n.text)).toEqual(["", "詳細", "続行？"]);
});

test.each([true, false])("agent text enabled=%s controls state details and answers but keeps messages", async enabled => {
  vi.useFakeTimers();
  const ws = new Workspace();
  ws.settings.agent_text = enabled;
  const tab = terminal(ws);
  tab.event({ notice: { answer: true, text: "返答" } });
  tab.event({ state: "done" });
  await tick();
  tab.event({ state: "blocked", msg: "承認" });
  await tick();
  tab.event({ notice: { text: "本文" } });
  vi.advanceTimersByTime(299);
  tab.event({ state: "error", msg: "失敗" });
  expect(ws.notices.list.map(n => n.text)).toEqual(["本文", enabled ? "承認" : "", enabled ? "返答" : ""]);
  expect(vi.mocked(ipc.notice).mock.calls).toEqual([
    [1, { lines: enabled ? ["A", "完了", "返答"] : ["A", "完了"] }],
    [1, { lines: enabled ? ["A", "承認待ち", "承認"] : ["A", "承認待ち"] }],
    [1, { lines: ["A", "エラー", "本文"] }],
  ]);
});

test.each([{ notice: { text: "本文" } }, { state: "done" }] as const)("closing a tab cancels delivery of %j", async event => {
  vi.useFakeTimers();
  const ws = new Workspace();
  const tab = terminal(ws);
  const notify = vi.spyOn(ws, "notify");
  tab.event(event);
  tab.exit(0);
  await ws.close(ws.active!);
  await vi.advanceTimersByTimeAsync(300);
  expect(ws.tabs).toHaveLength(0);
  expect(ws.notices.list).toEqual([]);
  expect(ws.messages).toEqual([]);
  expect(notify).not.toHaveBeenCalled();
  expect(ipc.notice).not.toHaveBeenCalled();
});

test("a message in view goes straight to read history without a mark or toast", () => {
  const ws = new Workspace();
  ws.focused = true;
  const tab = terminal(ws);
  tab.event({ state: "blocked", kind: "question", msg: "続行？" });
  const refresh = vi.spyOn(tab.git, "stateChanged");
  const request = vi.spyOn(tab.git, "request");
  tab.event({ notice: { title: "結果", text: "出力" } });
  expect(tab.unread).toBe(false);
  expect(ipc.notice).not.toHaveBeenCalled();
  expect(ws.notices.list).toEqual([
    { id: 1, tab: 1, name: "A", label: "結果", text: "出力", unread: false, state: false, time: expect.any(Number) },
  ]);
  expect([tab.state, tab.kind, tab.msg]).toEqual(["blocked", "question", "続行？"]);
  expect(refresh).not.toHaveBeenCalled();
  expect(request).not.toHaveBeenCalled();
});

test("disabled notifications or a pending exit still record messages and notifying transitions, without a toast", () => {
  vi.useFakeTimers();
  const ws = new Workspace();
  const tab = terminal(ws);
  ws.settings.enabled = false;
  tab.event({ notice: { text: "本文" } });
  vi.advanceTimersByTime(300);
  expect(ws.notices.has(1)).toBe(true);
  tab.event({ state: "working" });
  tab.event({ state: "blocked", kind: "auth" });
  tab.event({ state: "blocked", kind: "question" });
  tab.event({ state: "done", msg: "詳細" });
  expect(tab.unread).toBe(true);
  expect(ws.notices.list.map(n => [n.label, n.text])).toEqual([["完了", "詳細"], ["認証待ち", ""], ["", "本文"]]);
  expect(ws.notices.unread).toBe(3);
  const other = terminal(ws);
  ws.settings.enabled = true;
  ws.quitting = true;
  other.event({ notice: { text: "終了中" } });
  vi.advanceTimersByTime(300);
  other.event({ state: "error" });
  vi.advanceTimersByTime(300);
  expect(ws.notices.list.slice(0, 2).map(n => [n.tab, n.label, n.text, n.unread]))
    .toEqual([[2, "エラー", "", true], [2, "", "終了中", true]]);
  expect(ipc.notice).not.toHaveBeenCalled();
});

test("a message to a finished tab that was seen marks it unread but does not ask for attention again", () => {
  vi.useFakeTimers();
  const ws = new Workspace();
  const a = terminal(ws);
  a.event({ state: "done" });
  vi.advanceTimersByTime(300);
  ws.focused = true;
  ws.seen();
  const b = terminal(ws, "B");
  const marks = () => render(TabStrip, { props: { ws } }).body.split('aria-label="未読"').length - 1;
  expect(marks()).toBe(0);
  a.event({ notice: { text: "追記" } });
  vi.advanceTimersByTime(300);
  expect(marks()).toBe(1);
  ws.attention();
  expect(ws.active!.id).toBe(b.key.id);
  a.event({ state: "error" });
  ws.attention();
  expect(ws.active!.id).toBe(a.key.id);
  expect(marks()).toBe(0);
});

test("state toasts carry only the latest unseen text from their own tab until seen", async () => {
  vi.useFakeTimers();
  const ws = new Workspace();
  const a = terminal(ws);
  const b = terminal(ws, "B");
  ws.focused = true;
  a.event({ notice: { text: "前" } });
  vi.advanceTimersByTime(300);
  expect(ws.notices.has(1)).toBe(true);
  expect(ipc.notice).toHaveBeenCalledWith(1, { lines: ["A", "前"] });
  await tick();
  a.event({ notice: { title: "結果", text: "最新" } });
  expect(ipc.notice).toHaveBeenLastCalledWith(1, { lines: ["A", "結果", "最新"] });
  ws.focused = false;
  b.event({ notice: { text: "別" } });
  vi.advanceTimersByTime(300);
  a.event({ state: "blocked", msg: "承認" });
  await tick();
  expect(ipc.notice).toHaveBeenLastCalledWith(1, { lines: ["A", "承認待ち", "承認"] });
  a.event({ state: "done" });
  await vi.advanceTimersByTimeAsync(300);
  expect(ipc.notice).toHaveBeenLastCalledWith(1, { lines: ["A", "完了", "最新"] });
  ws.select(1);
  expect(ws.notices.unread).toBe(5);
  ws.focused = true;
  ws.seen();
  expect(ws.notices.list.filter(n => n.unread).map(n => n.tab)).toEqual([2]);
  await tick();
  expect(ipc.notice).toHaveBeenLastCalledWith(1, null);
  ws.focused = false;
  a.event({ state: "error" });
  await vi.advanceTimersByTimeAsync(300);
  expect(ipc.notice).toHaveBeenLastCalledWith(1, { lines: ["A", "エラー"] });
});

test("only the newest 200 entries survive a burst and follow the first save even if it fails", async () => {
  vi.useFakeTimers();
  const ws = new Workspace();
  let reject!: () => void;
  const keep = vi.mocked(ipc.keepNotices);
  keep.mockReturnValueOnce(new Promise((_, fail) => reject = () => fail("lost")));
  const tab = terminal(ws);
  ws.settings.enabled = false;
  for (let i = 1; i <= 201; i++) tab.event({ notice: { text: String(i) } });
  vi.advanceTimersByTime(300);
  expect(keep).toHaveBeenCalledExactlyOnceWith(0, [expect.objectContaining({ text: "1", unread: true })]);
  expect(ws.notices.unread).toBe(200);
  expect(ws.notices.list.map(n => n.id)).toEqual(Array.from({ length: 200 }, (_, i) => 201 - i));
  ws.focused = true;
  ws.seen();
  reject();
  await tick();
  expect(keep).toHaveBeenCalledTimes(2);
  expect(keep).toHaveBeenLastCalledWith(0, ws.notices.list);
  expect(ws.notices.unread).toBe(0);
  expect(ws.messages).toEqual([]);
});

test("reload restores unread tabs before seeing the active one and reserves closed ids", async () => {
  vi.useFakeTimers();
  const ws = new Workspace();
  const layout = initial();
  layout.active = 1;
  const notices = [1, 47, 2].map((tab, i) => ({
    id: 9 - i, name: "A", tab, text: "前", label: "", time: 1, unread: tab !== 47, state: false,
  }));
  vi.spyOn(ipc, "desktop").mockResolvedValue({ settings: ws.settings, layout, notices });
  vi.spyOn(ipc, "attach").mockResolvedValue({ epoch: 7, sessions: [1, 2].map(id => ({
    key: { id, generation: 5 }, shell: "wsl", state: "working", modes: "", exited: false,
  })) });
  vi.spyOn(ipc, "poll").mockReturnValue(new Promise(() => {}));
  vi.spyOn(ipc, "save").mockResolvedValue();
  ws.focused = true;
  try {
    await ws.attach();
    expect(ws.tabs.map(t => ws.notices.has(t.id))).toEqual([false, true]);
    expect(ws.notices.list.map(n => n.unread)).toEqual([false, false, true]);
    expect(ipc.keepNotices).toHaveBeenCalledExactlyOnceWith(7, ws.notices.list);
    expect(ws.repeat()).toBe(48);
    ws.sessions.get(2)!.event({ state: "done" });
    vi.advanceTimersByTime(300);
    expect(ws.notices.list[0]?.id).toBe(10);
    expect(ipc.notice).toHaveBeenLastCalledWith(2, { lines: ["WSL", "完了", "前"] });
  } finally { ws.stop(); }
});

test("the bell counts unread entries and the list shows plain text, local times and closed tabs", async () => {
  vi.useFakeTimers();
  vi.setSystemTime(new Date(2026, 0, 1, 23, 59));
  const ws = new Workspace();
  const list = () => render(Notices, { props: { ws } }).body;
  const sidebar = () => render(TabStrip, { props: { ws } }).body;
  expect(list()).toContain("通知はありません");
  expect(sidebar()).toContain('aria-label="通知の一覧"');
  const tab = terminal(ws, "元の名前");
  const entry = ws.active!;
  tab.event({ notice: { text: "<img>" } });
  vi.advanceTimersByTime(300);
  vi.setSystemTime(new Date(2026, 0, 2, 8, 5));
  tab.event({ notice: { title: "報告", text: "今日" } });
  entry.name = "新しい名前";
  ws.openNotices();
  const html = list();
  expect(html).toContain("新しい名前");
  expect(html).toContain('aria-label="未読"');
  expect(html).toContain("08:05");
  expect(html).toContain("2026/1/1 23:59");
  expect(html).toContain("&lt;img");
  expect(html.indexOf("今日")).toBeLessThan(html.indexOf("&lt;img"));
  expect(sidebar()).toContain('aria-label="通知の一覧（未読 2 件）"');
  tab.exit(0);
  await ws.close(entry);
  expect(ws.notices.unread).toBe(0);
  expect(list()).toContain("閉じたタブ");
  expect(list()).toContain("元の名前");
  expect(list()).toContain("<button disabled");
  expect(sidebar()).not.toMatch(/未起動|directory|Git の状態を更新/);
});

test("the exposed history follows the read state of the selected tab", () => {
  vi.useFakeTimers();
  vi.stubGlobal("window", {});
  const ws = new Workspace();
  const tab = terminal(ws);
  expose(ws);
  tab.event({ notice: { text: "確認" } });
  vi.advanceTimersByTime(300);
  expect(window.__tavluk?.notices).toEqual([{ id: 1, tab: 1, label: "", text: "確認", unread: true }]);
  ws.openNotices();
  ws.focused = true;
  window.__tavluk!.select(1);
  expect(window.__tavluk?.notices[0]?.unread).toBe(false);
});

test("the bell selects the same renamed, moved list after a layout reload without starting a process", async () => {
  const ws = new Workspace();
  ws.openNotices();
  const list = ws.active!;
  expect(list).toMatchObject({ kind: "notices", name: "通知", shell: "powershell", directory: "~" });
  list.name = "履歴";
  ws.newGroup();
  ws.editing = undefined;
  const group = ws.layout.groups[1]!;
  moveTab(ws.layout, list, group);
  ws.settings.new_tab = { shell: "wsl", directory: "/work" };
  ws.repeat(ws.layout.groups[0]);
  group.collapsed = true;
  const restored = new Workspace();
  vi.spyOn(ipc, "desktop").mockResolvedValue({ layout: JSON.parse(JSON.stringify(ws.layout)), settings: ws.settings });
  vi.spyOn(ipc, "attach").mockResolvedValue({ epoch: 3, sessions: [] });
  vi.spyOn(ipc, "poll").mockReturnValue(new Promise(() => {}));
  const focus = vi.fn();
  vi.stubGlobal("document", { getElementById: (id: string) => id === "notices" ? { focus } : null, querySelector: () => null });
  try {
    await restored.attach();
    restored.openNotices();
    await tick();
    expect(focus).toHaveBeenCalled();
    expect(restored.active).toEqual(list);
    expect(restored.current).toMatchObject({ id: group.id, collapsed: false });
    expect(restored.tabs).toHaveLength(2);
    expect(restored.sessions.canStart(restored.active!)).toBe(false);
    restored.start(restored.active!);
    await restored.startAll(restored.current);
    restored.chooseImage();
    expect(restored.openingImage).toBeUndefined();
    expect(restored.messages).toEqual([]);
    expect(restored.sessions.tabs).toHaveLength(0);
    const target = restored.current;
    restored.select(restored.tabs[0]!.id);
    restored.repeat(target, restored.tabs[1]);
    expect(restored.active).toMatchObject(ws.settings.new_tab);
    expect(restored.current).toBe(target);
  } finally { restored.stop(); }
});

test("shortcuts navigate and close the list and start new tabs with the configured profile in its group", () => {
  const ws = new Workspace();
  ws.ready = true;
  const press = (key: string) => ws.key({
    key, ctrlKey: true, shiftKey: key !== "Tab", preventDefault() {}, stopPropagation() {},
  } as KeyboardEvent);
  terminal(ws);
  ws.newGroup();
  ws.editing = undefined;
  const group = ws.layout.groups[1]!;
  ws.repeat(group);
  ws.openNotices();
  const list = ws.active!;
  expect(ws.current).toBe(group);
  ws.settings.new_tab = { shell: "pwsh", directory: "C:\\work" };
  press("T");
  expect(ws.current).toBe(group);
  expect(ws.active).toMatchObject(ws.settings.new_tab);
  press("3");
  expect(ws.active).toBe(list);
  press("Tab");
  expect(ws.active).toBe(ws.tabs[3]);
  press("2");
  press("Tab");
  expect(ws.active).toBe(list);
  press("W");
  expect(ws.confirm).toBeUndefined();
  expect(ws.tabs).not.toContain(list);
  expect(ws.sessions.tabs).toHaveLength(3);
});
