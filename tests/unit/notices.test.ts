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
    { id: 1, tab: 1, name: "A", label: "結果", text: "出力", unread: false, time: expect.any(Number) },
  ]);
  expect([tab.state, tab.kind, tab.msg]).toEqual(["blocked", "question", "続行？"]);
  expect(refresh).not.toHaveBeenCalled();
  expect(request).not.toHaveBeenCalled();
});

test("disabled notifications or a pending exit still record messages and notifying transitions, without a toast", () => {
  const ws = new Workspace();
  const tab = terminal(ws);
  ws.settings.enabled = false;
  tab.event({ notice: { text: "本文" } });
  expect(ws.notices.has(1)).toBe(true);
  tab.event({ state: "working" });
  tab.event({ state: "blocked", kind: "auth" });
  tab.event({ state: "blocked", kind: "question" });
  tab.event({ state: "done", msg: "詳細" });
  expect(tab.unread).toBe(true);
  expect(ws.notices.list.map(n => [n.label, n.text])).toEqual([["完了", ""], ["認証待ち", ""], ["", "本文"]]);
  expect(ws.notices.unread).toBe(3);
  const other = terminal(ws);
  ws.settings.enabled = true;
  ws.quitting = true;
  other.event({ notice: { text: "終了中" } });
  other.event({ state: "error" });
  expect(ws.notices.list.slice(0, 2).map(n => [n.tab, n.label, n.text, n.unread]))
    .toEqual([[2, "エラー", "", true], [2, "", "終了中", true]]);
  expect(ipc.notice).not.toHaveBeenCalled();
});

test("a message to a finished tab that was seen marks it unread but does not ask for attention again", () => {
  const ws = new Workspace();
  const a = terminal(ws);
  a.event({ state: "done" });
  ws.focused = true;
  ws.seen();
  const b = terminal(ws, "B");
  const marks = () => render(TabStrip, { props: { ws } }).body.split('aria-label="未読"').length - 1;
  expect(marks()).toBe(0);
  a.event({ notice: { text: "追記" } });
  expect(marks()).toBe(1);
  ws.attention();
  expect(ws.active!.id).toBe(b.key.id);
  a.event({ state: "error" });
  ws.attention();
  expect(ws.active!.id).toBe(a.key.id);
  expect(marks()).toBe(0);
});

test("state toasts carry only the latest unseen text from their own tab until seen", async () => {
  const ws = new Workspace();
  const a = terminal(ws);
  const b = terminal(ws, "B");
  ws.focused = true;
  a.event({ notice: { text: "前" } });
  expect(ws.notices.has(1)).toBe(true);
  expect(ipc.notice).toHaveBeenCalledWith(1, { lines: ["A", "前"] });
  await tick();
  a.event({ notice: { title: "結果", text: "最新" } });
  expect(ipc.notice).toHaveBeenLastCalledWith(1, { lines: ["A", "結果", "最新"] });
  ws.focused = false;
  b.event({ notice: { text: "別" } });
  a.event({ state: "blocked" });
  a.event({ state: "done" });
  await tick();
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
  await tick();
  expect(ipc.notice).toHaveBeenLastCalledWith(1, { lines: ["A", "エラー"] });
});

test("only the newest 200 entries survive a burst and follow the first save even if it fails", async () => {
  const ws = new Workspace();
  let reject!: () => void;
  const keep = vi.mocked(ipc.keepNotices);
  keep.mockReturnValueOnce(new Promise((_, fail) => reject = () => fail("lost")));
  const tab = terminal(ws);
  ws.settings.enabled = false;
  for (let i = 1; i <= 201; i++) tab.event({ notice: { text: String(i) } });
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
  const ws = new Workspace();
  const layout = initial();
  layout.active = 1;
  const notices = [1, 47, 2].map((tab, i) => ({
    id: 9 - i, name: "A", tab, text: "前", label: "", time: 1, unread: tab !== 47,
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
  vi.stubGlobal("window", {});
  const ws = new Workspace();
  const tab = terminal(ws);
  expose(ws);
  tab.event({ notice: { text: "確認" } });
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
