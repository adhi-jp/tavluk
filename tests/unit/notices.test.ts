import { noticeLabel } from "../../src/lib/notices.svelte";
import { afterEach, beforeEach, expect, test, vi } from "vitest";
import { render } from "svelte/server";
import { tick } from "svelte";
import Notices from "../../src/components/Notices.svelte";
import SettingsFields from "../../src/components/SettingsFields.svelte";
import TabStrip from "../../src/components/TabStrip.svelte";
import { Workspace } from "../../src/lib/workspace.svelte";
import { ipc } from "../../src/lib/ipc";
import { expose } from "../../src/lib/e2e";
import { initial, moveTab, rename } from "../../src/lib/model";
import { SettingsForm } from "../../src/lib/settings-form.svelte";
import { settingsForm } from "./settings-file";

beforeEach(() => {
  vi.stubGlobal("document", { getElementById: () => null, querySelector: () => null });
  vi.spyOn(ipc, "letters").mockResolvedValue({ on: false, list: [] });
  vi.spyOn(ipc, "keepNotices").mockResolvedValue();
  vi.spyOn(ipc, "notice").mockResolvedValue();
});
afterEach(() => { vi.restoreAllMocks(); vi.unstubAllGlobals(); vi.useRealTimers(); });

const ai = { url: "https://example.invalid/v1", entered: true };

test("only an entered AI key has a button and its field offers deletion only for a stored key", async () => {
  const ws = new Workspace();
  const list = () => render(Notices, { props: { ws } }).body;
  expect(list()).not.toContain("AI のキー");
  ws.settings.ai = { ...ai, entered: false };
  expect(list()).not.toContain("AI のキー");
  ws.settings.ai = ai;
  expect(list()).toMatch(/<button[^>]*>AI のキー<\/button>/);
  for (const [stored, fits] of [[false, false], [true, true], [true, false]] as const) {
    vi.spyOn(ipc, "settingsForm").mockResolvedValue(settingsForm({ values: { "notifications.ai.url": ai.url }, hasKey: stored, keyFits: fits }));
    const form = new SettingsForm(ws, "notifications", vi.fn());
    await form.read();
    const { body } = render(SettingsFields, { props: { ws, form } });
    expect(body).toContain(ai.url);
    const key = /<input[^>]*id="ai-key"[^>]*>/.exec(body)![0];
    expect(key).toContain('type="password"');
    expect(key).toContain('autocomplete="off"');
    expect(key).toContain(fits ? "登録済み" : "なし");
    expect(body.includes("登録したときの接続先にだけ使います")).toBe(stored && !fits);
    expect(body.includes("削除")).toBe(stored);
  }
});

function terminal(ws: Workspace, name = "A") {
  const tab = ws.sessions.get(ws.repeat()!)!;
  ws.active!.name = name;
  return tab;
}

const states = [
  ["done", "完了"], ["blocked", "承認待ち"], ["error", "エラー"],
] as const;

function done(tab: ReturnType<typeof terminal>, text: string) {
  tab.event({ state: "working" });
  tab.event({ notice: { text, answer: true } });
  tab.event({ state: "done" });
}

test("only blocked reports and their messages lose approval prefixes, a lone question gets its label", () => {
  vi.useFakeTimers();
  const ws = new Workspace();
  const tab = terminal(ws);
  const command = "Bash: `touch **a**`";
  tab.event({ state: "blocked", msg: "approve " + command });
  tab.event({ state: "error", msg: "answer: **a**" });
  tab.event({ state: "blocked", kind: "question", msg: "answer: X" });
  tab.event({ state: "working" });
  tab.event({ notice: { text: "Approval requested: " + command } });
  tab.event({ state: "blocked" });
  tab.event({ state: "working" });
  tab.event({ state: "blocked" });
  tab.event({ notice: { text: "Approval requested: X" } });
  tab.event({ notice: { title: "題", text: "Question: X" } });
  tab.event({ notice: { text: "Question: `X`" } });
  vi.advanceTimersByTime(300);
  expect(ws.notices.list.map(n => [noticeLabel(n, ws.locale), n.text]).reverse()).toEqual([
    ["承認待ち", command], ["エラー", "answer: **a**"], ["質問", "X"], ["承認待ち", command],
    ["承認待ち", "X"], ["題", "Question: X"], ["質問", "`X`"],
  ]);
});

test("the list shows the original at once and later the text of the toast in its place", async () => {
  const ws = new Workspace();
  const tab = terminal(ws);
  ws.settings.ai = ai;
  const write = vi.spyOn(ipc, "writeNotice").mockResolvedValue("**要約**\n" + "🐕".repeat(1000));
  const answer = "## 結果\n```\n  a\n```\n\n未検証\n" + "猫".repeat(3000);
  done(tab, answer);
  expect(write).toHaveBeenCalledExactlyOnceWith(answer);
  expect(ipc.notice).not.toHaveBeenCalled();
  const text = "結果\n  a\n未検証\n" + "猫".repeat(988) + "…";
  expect(ws.notices.list).toMatchObject([{ text, label: "完了", unread: true }]);
  const body = () => render(Notices, { props: { ws } }).body;
  expect(body()).toContain("結果\n  a\n未検証");
  expect(body()).not.toMatch(/完了（AI）|aria-expanded/);
  await tick();
  expect(ipc.notice).toHaveBeenCalledExactlyOnceWith(1, { lines: ["A", "完了（AI）", "要約\n" + "🐕".repeat(996) + "…"] });
  expect(ws.notices.list).toMatchObject([{ text, label: "完了", unread: true }]);
  const html = body();
  expect(html).toContain("完了（AI）");
  expect(html).toMatch(/<button[^>]*aria-expanded="false"[^>]*aria-controls="notice-1"[^>]*>[^]*?原文を表示<\/button>/);
  expect(html).toMatch(/<button[^>]*>タブを開く<\/button>/);
  expect(html).toMatch(/class="text[^>]*>要約\n🐕/);
  expect(body()).not.toContain("未検証");
  expect(ipc.keepNotices).toHaveBeenLastCalledWith(0, ws.notices.list);
});

test("only an enabled finished answer goes to the AI, including Codex in either order", async () => {
  vi.useFakeTimers();
  const ws = new Workspace();
  const tab = terminal(ws);
  const write = vi.spyOn(ipc, "writeNotice").mockResolvedValue(null);
  done(tab, "**既定**");
  expect(ipc.notice).toHaveBeenCalledWith(1, { lines: ["A", "完了", "既定"] });
  ws.settings.ai = ai;
  ws.settings.agent_text = false;
  done(tab, "非表示");
  ws.settings.agent_text = true;
  ws.settings.enabled = false;
  done(tab, "通知なし");
  ws.settings.enabled = true;
  tab.event({ state: "blocked", msg: "approve Bash: touch a" });
  tab.event({ state: "error", msg: "失敗" });
  tab.event({ notice: { text: "**単独**" } });
  await vi.advanceTimersByTimeAsync(300);
  tab.event({ state: "done", msg: "**詳細**" });
  tab.event({ state: "working" });
  tab.event({ notice: { text: "**別**" } });
  tab.event({ notice: { text: "返答", answer: true } });
  tab.event({ state: "done" });
  expect(ws.notices.list.slice(0, 4).map(n => n.text)).toEqual(["返答", "**別**", "**詳細**", "**単独**"]);
  await tick();
  expect(write).toHaveBeenCalledExactlyOnceWith("返答");
  write.mockClear();
  done(tab, "---\n***");
  expect(ws.notices.list[0]?.text).toBe("");
  await tick();
  expect(write).not.toHaveBeenCalled();
  tab.event({ state: "working" });
  tab.event({ notice: { text: "**先**" } });
  tab.event({ state: "done" });
  await tick();
  tab.event({ state: "working" });
  tab.event({ state: "done" });
  vi.advanceTimersByTime(299);
  tab.event({ notice: { text: "`後`" } });
  await vi.advanceTimersByTimeAsync(0);
  expect(write.mock.calls).toEqual([["**先**"], ["`後`"]]);
  expect(ws.notices.list.slice(0, 2).map(n => n.text)).toEqual(["後", "先"]);
  expect(ipc.notice).toHaveBeenLastCalledWith(1, { lines: ["A", "完了", "後"] });
  expect(ws.messages).toEqual([]);
});

test("one request at a time per tab lets another tab finish and shows the second original immediately", async () => {
  const ws = new Workspace();
  ws.settings.ai = ai;
  const a = terminal(ws);
  const b = terminal(ws, "B");
  const write = vi.spyOn(ipc, "writeNotice").mockResolvedValue("生成");
  done(a, "初回");
  done(b, "別");
  done(a, "**次**");
  expect(write.mock.calls).toEqual([["初回"], ["別"]]);
  expect(ipc.notice).toHaveBeenCalledExactlyOnceWith(1, { lines: ["A", "完了", "次"] });
  await tick();
  expect(vi.mocked(ipc.notice).mock.calls).toEqual([
    [1, { lines: ["A", "完了", "次"] }], [2, { lines: ["B", "完了（AI）", "生成"] }],
  ]);
});

test.each(["seen", "closed", "newer", "disabled"])("a late popup is suppressed when %s", async action => {
  const ws = new Workspace();
  ws.settings.ai = ai;
  const tab = terminal(ws);
  const write = vi.spyOn(ipc, "writeNotice").mockResolvedValue("古い");
  done(tab, "返答");
  if (action === "seen") {
    ws.focused = true;
    ws.seen();
    ws.focused = false;
  } else if (action === "closed") {
    tab.exit(0);
    await ws.close(ws.active!);
  } else if (action === "newer") tab.event({ state: "error", msg: "失敗" });
  else ws.settings.enabled = false;
  await tick();
  expect(write).toHaveBeenCalledExactlyOnceWith("返答");
  expect(vi.mocked(ipc.notice).mock.calls).toEqual(action === "newer" ? [[1, { lines: ["A", "エラー", "失敗"] }]] : []);
  expect(ws.notices.list.find(n => n.text === "返答")!.generated).toBe("古い");
  if (action === "closed") {
    const { body } = render(Notices, { props: { ws } });
    expect(body).toContain("閉じたタブ");
    expect(body).not.toMatch(/<button[^>]* disabled|タブを開く/);
  }
});

async function attachedWithAi() {
  vi.useFakeTimers();
  const ws = new Workspace();
  ws.settings.ai = ai;
  vi.spyOn(ipc, "attach").mockResolvedValue({ epoch: 1, sessions: [] });
  vi.spyOn(ipc, "desktop").mockResolvedValue({
    language: ws.language, layout: null, settings: ws.settings, update: null, retained: { tab: 0, group: 0 },
  });
  vi.spyOn(ipc, "poll").mockReturnValue(new Promise(() => {}));
  vi.spyOn(ipc, "save").mockResolvedValue();
  vi.spyOn(ipc, "settings").mockResolvedValue({ ...ws.settings });
  await ws.attach();
  return ws;
}

async function saveKey(ws: Workspace) {
  const file = settingsForm({ values: { "notifications.ai.url": ai.url, "notifications.ai.model": "m" } });
  vi.spyOn(ipc, "settingsForm").mockResolvedValue(file);
  const save = vi.spyOn(ipc, "saveSettings").mockResolvedValue({ form: { ...file, hasKey: true }, changed: [], invalid: [] });
  const form = new SettingsForm(ws, "notifications", vi.fn());
  await form.read();
  form.key = "new";
  await form.save();
  expect(save).toHaveBeenCalledExactlyOnceWith({ values: {}, stamps: file.stamps, aiKey: "new" });
}

test("failure falls back to the original and warns once until success, a settings change or a new key", async () => {
  const ws = await attachedWithAi();
  const write = vi.spyOn(ipc, "writeNotice").mockRejectedValue("モデルを確認してください。");
  try {
    const tab = terminal(ws);
    const finish = async () => { done(tab, "**結果**"); await tick(); };
    await finish();
    expect(ipc.notice).toHaveBeenLastCalledWith(tab.key.id, { lines: ["A", "完了", "結果"] });
    expect(ws.messages).toEqual(["通知文を生成できませんでした。原文を表示します。 モデルを確認してください。"]);
    ws.messages = [];
    await finish();
    expect(ws.messages).toEqual([]);
    write.mockResolvedValueOnce("要約").mockResolvedValueOnce("---");
    await finish();
    await finish();
    expect(ipc.notice).toHaveBeenLastCalledWith(tab.key.id, { lines: ["A", "完了", "結果"] });
    expect(ws.messages[0]).toContain("空");
    ws.messages = [];
    await vi.advanceTimersByTimeAsync(1000);
    await finish();
    expect(ws.messages).toHaveLength(1);
    ws.messages = [];
    await saveKey(ws);
    await finish();
    expect(ws.messages).toHaveLength(1);
    expect(write).toHaveBeenCalledTimes(6);
  } finally { ws.stop(); }
});

test.each(["settings", "key"])("an old failure after a change of %s leaves the next warning available", async change => {
  const ws = await attachedWithAi();
  let reject!: (reason: string) => void;
  const write = vi.spyOn(ipc, "writeNotice").mockRejectedValue("新しいエラー")
    .mockReturnValueOnce(new Promise((_, fail) => reject = fail));
  try {
    const tab = terminal(ws);
    done(tab, "**前**");
    expect(write).toHaveBeenCalledOnce();
    if (change === "settings") {
      vi.mocked(ipc.settings).mockResolvedValueOnce({ ...ws.settings, ai: { ...ai, url: ai.url + "/other" } });
      await vi.advanceTimersByTimeAsync(1000);
    } else {
      await saveKey(ws);
    }
    reject("古いエラー");
    await tick();
    expect(ws.messages).toEqual([]);
    expect(ipc.notice).toHaveBeenLastCalledWith(tab.key.id, { lines: ["A", "完了", "前"] });
    done(tab, "次");
    await tick();
    expect(ws.messages).toEqual(["通知文を生成できませんでした。原文を表示します。 新しいエラー"]);
  } finally { ws.stop(); }
});

test.each(states)("an untitled message and %s in one burst give one entry and one toast", async (state, label) => {
  vi.useFakeTimers();
  const ws = new Workspace();
  const tab = terminal(ws);
  tab.event({ notice: { text: "本文" } });
  if (state === "error") tab.event({ notice: { text: "返答", answer: true } });
  expect(ws.notices.list).toEqual([]);
  expect(ipc.notice).not.toHaveBeenCalled();
  tab.event({ state });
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
  if (state === "blocked") expect(ipc.notice).not.toHaveBeenCalled();
  else expect(ipc.notice).toHaveBeenCalledExactlyOnceWith(1, { lines: ["A", label] });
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
  expect(ipc.notice).not.toHaveBeenCalled();
  await vi.advanceTimersByTimeAsync(300);
  expect(ws.notices.list).toHaveLength(1);
  expect(ipc.notice).not.toHaveBeenCalled();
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
    [1, { lines: ["A", "承認待ち", "承認"] }], [2, { lines: ["B", "別"] }],
  ]);
});

test("a state with details and a titled message each release a waiting state first", async () => {
  vi.useFakeTimers();
  const ws = new Workspace();
  const tab = terminal(ws);
  tab.event({ state: "done" });
  tab.event({ state: "error", msg: "失敗" });
  expect(ws.notices.list.map(n => [noticeLabel(n, ws.locale), n.text])).toEqual([["エラー", "失敗"], ["完了", ""]]);
  await vi.advanceTimersByTimeAsync(100);
  tab.event({ state: "blocked" });
  tab.event({ notice: { title: "結果", text: "本文" } });
  expect(ws.notices.list.map(n => n.label)).toEqual(["結果", "承認待ち", "エラー", "完了"]);
  await vi.advanceTimersByTimeAsync(300);
  expect(vi.mocked(ipc.notice).mock.calls).toEqual([
    [1, { lines: ["A", "エラー", "失敗"] }], [1, null], [1, { lines: ["A", "承認待ち"] }],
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

test("a question received in view stays read even after leaving during pairing", async () => {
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
  expect(ws.notices.list).toMatchObject([{ tab: 1, text: "続行？", label: "", unread: false, state: false }]);
  expect(ipc.notice).not.toHaveBeenCalled();
  await vi.advanceTimersByTimeAsync(1);
  expect(ws.notices.list).toMatchObject([{ tab: 2, text: "" }, { tab: 1, text: "続行？" }]);
  expect(ipc.notice).toHaveBeenCalledExactlyOnceWith(2, { lines: ["B", "完了"] });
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
  expect(ipc.notice).toHaveBeenCalledExactlyOnceWith(1, { lines: ["A", "完了"] });
  expect(ws.notices.list.map(n => n.label).reverse()).toEqual(labels);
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
    [1, { lines: ["A", "質問", "続行？"] }], [1, { lines: ["A", "完了", "詳細"] }], [1, null], [1, { lines: ["A", "エラー"] }],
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
  expect(ws.notices.list.map(n => n.text)).toEqual([enabled ? "失敗" : "", "本文", enabled ? "承認" : "", enabled ? "返答" : ""]);
  expect(vi.mocked(ipc.notice).mock.calls).toEqual([
    [1, { lines: enabled ? ["A", "完了", "返答"] : ["A", "完了"] }],
    [1, { lines: enabled ? ["A", "承認待ち", "承認"] : ["A", "承認待ち"] }],
    [1, { lines: ["A", "エラー", enabled ? "失敗" : "本文"] }],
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
  expect(ws.notices.list.map(n => [noticeLabel(n, ws.locale), n.text])).toEqual([["完了", "詳細"], ["認証待ち", ""], ["", "本文"]]);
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

test("reading all keeps pending states, pending messages, live waits and unrelated output", async () => {
  vi.useFakeTimers();
  const ws = new Workspace();
  const wait = terminal(ws), result = terminal(ws), pending = terminal(ws), output = terminal(ws);
  wait.event({ state: "blocked", msg: "承認" });
  done(result, "結果");
  pending.event({ notice: { title: "進捗", text: "前" } });
  pending.event({ state: "error" });
  output.outputUnread = true;
  output.event({ notice: { title: "進捗", text: "後" } });
  output.event({ notice: { text: "未確定" } });
  ws.openNotices();
  await tick();
  expect(ws.notices.unread).toBe(4);
  ws.readAllNotices();
  expect(ws.notices.unread).toBe(0);
  expect(ws.notices.list).toHaveLength(4);
  await tick();
  expect(ipc.keepNotices).toHaveBeenLastCalledWith(0, ws.notices.list);
  expect(vi.mocked(ipc.notice).mock.calls.slice(-4)).toEqual([[1, null], [2, null], [3, null], [4, null]]);
  expect(ws.sessions.tabs.map(t => t.unread)).toEqual([false, false, true, true]);
  expect(ws.nextAttention?.id).toBe(wait.key.id);
  wait.event({ state: "working" });
  expect(ws.nextAttention?.id).toBe(pending.key.id);
  await vi.advanceTimersByTimeAsync(300);
  expect(ws.notices.list.filter(n => n.unread)).toMatchObject([{ text: "未確定" }, { label: "エラー" }]);
  expect(vi.mocked(ipc.notice).mock.calls.slice(-2)).toEqual([[3, { lines: ["A", "エラー"] }], [4, { lines: ["A", "未確定"] }]]);
  ws.readAllNotices();
  expect(output.unread).toBe(true);
  expect(ws.nextAttention).toBeUndefined();
});

test.each([true, false])("bulk read stays available after eviction, other messages in view=%s", async focused => {
  const ws = new Workspace();
  const a = terminal(ws), b = terminal(ws);
  done(a, "結果");
  ws.focused = focused;
  for (let i = 0; i < 200; i++) b.event({ notice: { title: "途中", text: String(i) } });
  ws.openNotices();
  await tick();
  const list = () => render(Notices, { props: { ws } }).body;
  expect(ws.notices.unread).toBe(focused ? 0 : 200);
  expect(ws.notices.has(a.key.id)).toBe(false);
  expect(ws.nextAttention?.id).toBe(a.key.id);
  expect(list()).toMatch(/class="read-all" aria-disabled="false"/);
  ws.readAllNotices();
  await tick();
  expect(list()).toMatch(/class="read-all" aria-disabled="true"/);
  expect(a.unread).toBe(false);
  expect(ws.nextAttention).toBeUndefined();
  expect(vi.mocked(ipc.notice).mock.calls.filter(([, toast]) => !toast)).toEqual(focused ? [[1, null]] : [[1, null], [2, null]]);
});

test("reading all during generation retains the summary without replaying the result", async () => {
  const ws = new Workspace();
  const tab = terminal(ws);
  ws.settings.ai = ai;
  vi.spyOn(ipc, "writeNotice").mockResolvedValue("要約");
  done(tab, "結果");
  ws.readAllNotices();
  await tick();
  expect(ws.notices.list).toMatchObject([{ generated: "要約", unread: false }]);
  expect(ipc.notice).not.toHaveBeenCalled();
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
  vi.spyOn(ipc, "desktop").mockResolvedValue({
    language: ws.language, settings: ws.settings, layout, notices, update: null, retained: { tab: 0, group: 0 },
  });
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
    ws.focused = false;
    ws.sessions.get(2)!.event({ state: "done" });
    vi.advanceTimersByTime(300);
    expect(ws.notices.list[0]?.id).toBe(10);
    expect(ipc.notice).toHaveBeenLastCalledWith(2, { lines: ["WSL", "完了", "前"] });
  } finally { ws.stop(); }
});

test("reattachment restores only matching marks and keeps an urgent banner ahead of later messages", async () => {
  vi.useFakeTimers();
  const ws = new Workspace();
  const layout = initial();
  layout.active = 1;
  const reports = ["done", "blocked", "error", "done", "error", "blocked"] as const;
  const sessions = reports.map((state, i) => ({
    state, key: { id: i + 1, generation: 5 }, shell: "wsl" as const, modes: "", exited: i === 5,
    kind: state === "blocked" ? "question" as const : undefined,
  }));
  const statuses = ["done", "blocked", "error", "done", "done", "blocked"] as const;
  const notices = ["完了", "認証待ち", "エラー", "完了", "完了", "質問"].map((label, i) => ({
    tab: i + 1, id: i + 1, name: "WSL", label, status: statuses[i], text: "前", time: 1, unread: true, state: true,
  })).reverse();
  for (const tab of [2, 3, 4]) notices.unshift({ ...notices[0]!, tab, id: 6 + tab, status: undefined, state: false, label: "後" });
  vi.spyOn(ipc, "desktop").mockResolvedValue({
    language: ws.language, settings: ws.settings, layout, notices, update: null, retained: { tab: 0, group: 0 },
  });
  vi.spyOn(ipc, "attach").mockResolvedValue({ epoch: 7, sessions });
  vi.spyOn(ipc, "poll").mockReturnValue(new Promise(() => {}));
  ws.focused = true;
  try {
    await ws.attach();
    expect(ws.sessions.tabs.map(t => t.unread)).toEqual([false, true, true, true, false, false]);
    expect(ws.notices.unread).toBe(8);
    expect(ws.nextAttention?.id).toBe(2);
    for (const id of [2, 3, 4]) ws.sessions.get(id)!.event({ notice: { title: "追加", text: "新" } });
    await tick();
    expect(vi.mocked(ipc.notice).mock.calls).toEqual([[1, null], [4, { lines: ["WSL", "追加", "新"] }]]);
    ws.sessions.get(2)!.event({ state: "working" });
    expect(ipc.notice).toHaveBeenLastCalledWith(2, null);
    expect(ws.nextAttention?.id).toBe(3);
    ws.attention();
    expect(ws.nextAttention?.id).toBe(4);
    ws.attention();
    expect(ws.nextAttention).toBeUndefined();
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
  expect(html).toContain(">1/1 23:59<");
  expect(html).toContain("&lt;img");
  expect(html.indexOf("今日")).toBeLessThan(html.indexOf("&lt;img"));
  expect(sidebar()).toContain('aria-label="通知の一覧（未読 2 件）"');
  tab.exit(0);
  await ws.close(entry);
  expect(ws.notices.unread).toBe(0);
  expect(list()).toContain("閉じたタブ");
  expect(list()).toContain("元の名前");
  expect(list()).not.toContain("タブを開く");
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
  rename(list, "履歴");
  ws.newGroup();
  ws.editing = undefined;
  const group = ws.layout.groups[1]!;
  moveTab(ws.layout, list, group);
  ws.settings.new_tab = { shell: "wsl", directory: "/work" };
  ws.repeat(ws.layout.groups[0]);
  group.collapsed = true;
  const restored = new Workspace();
  vi.spyOn(ipc, "desktop").mockResolvedValue({
    language: ws.language, layout: JSON.parse(JSON.stringify(ws.layout)), settings: ws.settings, update: null,
    retained: { tab: 0, group: 0 },
  });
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
  expect(ws.creating?.group).toBe(group);
  ws.creating = undefined;
  ws.repeat();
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

test("successive jumps visit every result once before returning to a wait", () => {
  const ws = new Workspace();
  ws.focused = true;
  const wait = terminal(ws);
  const first = terminal(ws);
  const second = terminal(ws);
  const result = terminal(ws);
  ws.openNotices();
  wait.event({ state: "blocked", msg: "承認" });
  first.event({ state: "error", msg: "失敗" });
  second.event({ state: "error", msg: "失敗" });
  done(result, "完了");
  const jump = () => { ws.attention(); return ws.active?.id; };
  expect([jump(), jump(), jump(), jump(), jump()]).toEqual([1, 2, 3, 4, 1]);
});

test("other tabs finish quietly while focused and still notify while away", async () => {
  const ws = new Workspace();
  const tab = terminal(ws);
  ws.openNotices();
  ws.focused = true;
  done(tab, "前面");
  expect(ws.notices.unread).toBe(1);
  expect(ipc.notice).not.toHaveBeenCalled();
  ws.focused = false;
  done(tab, "背面");
  await tick();
  expect(ipc.notice).toHaveBeenCalledExactlyOnceWith(1, { lines: ["A", "完了", "背面"] });
});

test.each([true, false])("focus at either end of pairing suppresses the completion (initial=%s)", async focused => {
  vi.useFakeTimers();
  const ws = new Workspace();
  const tab = terminal(ws);
  ws.openNotices();
  ws.focused = focused;
  tab.event({ state: "done" });
  vi.advanceTimersByTime(299);
  ws.focused = !focused;
  tab.event({ notice: { text: "**結果**" } });
  ws.focused = false;
  await vi.advanceTimersByTimeAsync(300);
  expect(ws.notices.list).toMatchObject([{ label: "完了", text: "結果", unread: true }]);
  expect(ws.nextAttention?.id).toBe(tab.key.id);
  expect(ipc.notice).not.toHaveBeenCalled();
});

test.each([true, false])("focus at either end of generation keeps the summary in the app (initial=%s)", async focused => {
  const ws = new Workspace();
  const tab = terminal(ws);
  ws.openNotices();
  ws.settings.ai = ai;
  let finish!: (text: string) => void;
  const write = vi.spyOn(ipc, "writeNotice").mockReturnValue(new Promise(resolve => finish = resolve));
  ws.focused = focused;
  done(tab, "結果");
  ws.focused = !focused;
  finish("要約");
  await tick();
  ws.focused = false;
  await tick();
  expect(write).toHaveBeenCalledExactlyOnceWith("結果");
  expect(ws.notices.list).toMatchObject([{ generated: "要約", text: "結果", unread: true }]);
  expect(ipc.notice).not.toHaveBeenCalled();
});

test.each([[true, true], [true, false], [false, true], [false, false]])(
  "a watched completion stays quiet (message first=%s, blur between reports=%s)", async (first, between) => {
  vi.useFakeTimers();
  const ws = new Workspace();
  const tab = terminal(ws);
  ws.focused = true;
  const message = { notice: { text: "返答" } };
  tab.event(first ? message : { state: "done" });
  vi.advanceTimersByTime(299);
  if (between) ws.focused = false;
  tab.event(first ? { state: "done" } : message);
  ws.focused = false;
  await vi.advanceTimersByTimeAsync(300);
  expect(ws.notices.list).toMatchObject([{ text: "返答", unread: false, label: "完了" }]);
  expect(tab.unread).toBe(false);
  expect(ipc.notice).not.toHaveBeenCalled();
});

test("a watched completion alone leaves no record and cannot silence a later message", async () => {
  vi.useFakeTimers();
  const ws = new Workspace();
  const tab = terminal(ws);
  ws.focused = true;
  tab.event({ state: "done" });
  ws.focused = false;
  await vi.advanceTimersByTimeAsync(300);
  expect(ws.notices.list).toEqual([]);
  tab.event({ notice: { text: "追記" } });
  await vi.advanceTimersByTimeAsync(300);
  expect(ws.notices.list).toMatchObject([{ text: "追記", unread: true, state: false }]);
  expect(ipc.notice).toHaveBeenCalledExactlyOnceWith(1, { lines: ["A", "追記"] });
});

test.each(states)("a read message cannot replace a new %s report's own text", async (state, label) => {
  vi.useFakeTimers();
  const ws = new Workspace();
  const tab = terminal(ws);
  ws.focused = true;
  tab.event({ notice: { text: "既読" } });
  ws.focused = false;
  tab.event({ state, msg: "新しい内容" });
  await vi.advanceTimersByTimeAsync(300);
  expect(ws.notices.list).toMatchObject([{ label, text: "新しい内容", unread: true }, { text: "既読", unread: false }]);
  expect(ipc.notice).toHaveBeenCalledExactlyOnceWith(1, { lines: ["A", label, "新しい内容"] });
});

test.each(states)("an unread message cannot replace %s details or be sent for generation", async (state, label) => {
  vi.useFakeTimers();
  const ws = new Workspace();
  const tab = terminal(ws);
  ws.settings.ai = ai;
  const write = vi.spyOn(ipc, "writeNotice").mockResolvedValue(null);
  tab.event({ state: "working" });
  tab.event({ notice: { text: "別件" } });
  tab.event({ state, msg: "詳細" });
  await vi.advanceTimersByTimeAsync(300);
  expect(write).not.toHaveBeenCalled();
  expect(ws.notices.list).toMatchObject([
    { label, text: "詳細", state: true }, { text: "別件", state: false },
  ]);
});

test("a read message cannot replace a later Stop answer sent for generation", async () => {
  vi.useFakeTimers();
  const ws = new Workspace();
  const tab = terminal(ws);
  ws.settings.ai = ai;
  const write = vi.spyOn(ipc, "writeNotice").mockResolvedValue("要約");
  ws.focused = true;
  tab.event({ notice: { text: "既読" } });
  ws.focused = false;
  tab.event({ notice: { text: "返答", answer: true } });
  tab.event({ state: "done" });
  await vi.advanceTimersByTimeAsync(300);
  expect(write).toHaveBeenCalledExactlyOnceWith("返答");
  expect(ws.notices.list).toMatchObject([{ generated: "要約", unread: true }, { text: "既読", unread: false }]);
  expect(ipc.notice).toHaveBeenCalledExactlyOnceWith(1, { lines: ["A", "完了（AI）", "要約"] });
});

test("a completion suppressed at dispatch leaves the previous message until seen", async () => {
  const ws = new Workspace();
  const tab = terminal(ws);
  ws.openNotices();
  let release!: () => void;
  vi.mocked(ipc.notice).mockReturnValueOnce(new Promise(resolve => release = resolve));
  tab.event({ notice: { title: "前", text: "準備" } });
  done(tab, "結果");
  ws.focused = true;
  release();
  await tick();
  ws.focused = false;
  expect(vi.mocked(ipc.notice).mock.calls).toEqual([[1, { lines: ["A", "前", "準備"] }]]);
  expect(ws.notices.unread).toBe(2);
  ws.focused = true;
  ws.select(tab.key.id);
  expect(ipc.notice).toHaveBeenLastCalledWith(1, null);
});

test("an obsolete state banner still clears if its queued replacement is suppressed", async () => {
  const ws = new Workspace();
  const tab = terminal(ws);
  ws.openNotices();
  let release!: () => void;
  vi.mocked(ipc.notice).mockReturnValueOnce(new Promise(resolve => release = resolve));
  tab.event({ state: "error", msg: "失敗" });
  done(tab, "結果");
  ws.focused = true;
  release();
  await tick();
  expect(vi.mocked(ipc.notice).mock.calls).toEqual([[1, { lines: ["A", "エラー", "失敗"] }], [1, null]]);
});

test("a queued request which resolves before dispatch cannot replace the current tab banner", async () => {
  const ws = new Workspace();
  const tab = terminal(ws);
  let release!: () => void;
  vi.mocked(ipc.notice).mockReturnValueOnce(new Promise(resolve => release = resolve));
  done(tab, "結果");
  tab.event({ state: "blocked", msg: "質問" });
  tab.event({ state: "working" });
  release();
  await tick();
  expect(vi.mocked(ipc.notice).mock.calls).toEqual([[1, { lines: ["A", "完了", "結果"] }], [1, null]]);
  expect(ws.notices.unread).toBe(2);
});

test("seeing the source during the pairing window counts even after switching away", async () => {
  vi.useFakeTimers();
  const ws = new Workspace();
  const tab = terminal(ws);
  ws.focused = true;
  ws.openNotices();
  tab.event({ state: "error" });
  ws.select(1);
  ws.openNotices();
  await vi.advanceTimersByTimeAsync(300);
  expect(ws.notices.list).toMatchObject([{ label: "エラー", unread: false }]);
  expect(ipc.notice).not.toHaveBeenCalled();
  tab.event({ state: "blocked", msg: "承認" });
  expect(ipc.notice).toHaveBeenCalledExactlyOnceWith(1, { lines: ["A", "承認待ち", "承認"] });
});

test("visiting during an untitled message reads it but does not acknowledge a later request", async () => {
  vi.useFakeTimers();
  const ws = new Workspace();
  const tab = terminal(ws);
  ws.openNotices();
  ws.focused = true;
  const visit = (text: string) => {
    tab.event({ notice: { text } });
    ws.select(tab.key.id);
    ws.openNotices();
  };
  visit("単独");
  await vi.advanceTimersByTimeAsync(300);
  expect(ws.notices.list).toMatchObject([{ text: "単独", unread: false }]);
  expect(ipc.notice).not.toHaveBeenCalled();
  visit("確認");
  tab.event({ state: "blocked" });
  expect(ws.notices.list[0]).toMatchObject({ text: "確認", unread: true });
  expect(ipc.notice).toHaveBeenCalledExactlyOnceWith(1, { lines: ["A", "承認待ち", "確認"] });
});

test.each(["blocked", "error"] as const)("%s owns its banner until seen, even after unrelated messages", async state => {
  vi.useFakeTimers();
  const ws = new Workspace();
  const a = terminal(ws), b = terminal(ws, "B");
  ws.openNotices();
  ws.focused = true;
  a.event({ state, msg: "確認" });
  const message = { notice: { title: "報告", text: "別件" } };
  a.event(message);
  b.event(message);
  a.event({ notice: { text: "追記" } });
  await vi.advanceTimersByTimeAsync(300);
  expect(vi.mocked(ipc.notice).mock.calls).toEqual([
    [1, { lines: ["A", state === "blocked" ? "承認待ち" : "エラー", "確認"] }], [2, { lines: ["B", "報告", "別件"] }],
  ]);
  expect(ws.notices.list.map(n => n.text)).toEqual(["追記", "別件", "別件", "確認"]);
  ws.select(a.key.id);
  ws.openNotices();
  await tick();
  expect(ipc.notice).toHaveBeenLastCalledWith(1, null);
  a.event(message);
  expect(ipc.notice).toHaveBeenLastCalledWith(1, { lines: ["A", "報告", "別件"] });
  a.event({ state: "working" });
  await tick();
  expect(ipc.notice).toHaveBeenCalledTimes(4);
});

test.each(states)("%s withdraws on departure and leaves the unread record", async (state, label) => {
  const ws = new Workspace();
  const tab = terminal(ws);
  ws.openNotices();
  tab.event({ state, msg: "内容" });
  if (state === "blocked") tab.exit(0);
  else tab.event({ state: "working" });
  await tick();
  expect(vi.mocked(ipc.notice).mock.calls).toEqual([[1, { lines: ["A", label, "内容"] }], [1, null]]);
  expect(ws.notices.list).toMatchObject([{ label, unread: true }]);
  expect(ws.nextAttention).toBeUndefined();
});

test("a newer message takes the banner from a completion, even when its summary arrives later", async () => {
  const ws = new Workspace();
  const tab = terminal(ws);
  ws.settings.ai = ai;
  vi.spyOn(ipc, "writeNotice").mockResolvedValue("要約");
  done(tab, "結果");
  tab.event({ notice: { title: "報告", text: "別件" } });
  await tick();
  tab.event({ state: "working" });
  await tick();
  expect(ipc.notice).toHaveBeenCalledExactlyOnceWith(1, { lines: ["A", "報告", "別件"] });
  expect(ws.notices.list).toMatchObject([{ text: "別件", unread: true }, { text: "結果", generated: "要約", unread: true }]);
});

test("resuming work invalidates a late completion even before a new wait is paired", async () => {
  vi.useFakeTimers();
  const ws = new Workspace();
  const tab = terminal(ws);
  ws.settings.ai = ai;
  vi.spyOn(ipc, "writeNotice").mockResolvedValue("前の結果");
  done(tab, "結果");
  tab.event({ state: "working" });
  tab.event({ state: "blocked" });
  await tick();
  expect(ws.notices.list[0]?.generated).toBe("前の結果");
  expect(ipc.notice).not.toHaveBeenCalled();
  await vi.advanceTimersByTimeAsync(300);
  expect(ipc.notice).toHaveBeenCalledExactlyOnceWith(1, { lines: ["A", "承認待ち"] });
});

test("the live list follows current waits even when all history is read", () => {
  const ws = new Workspace();
  const tab = terminal(ws, "作業");
  ws.openNotices();
  tab.event({ state: "blocked", kind: "question", msg: "入力" });
  const list = () => render(Notices, { props: { ws } }).body;
  expect(list()).toContain("未読のみ");
  expect(list()).toContain("すべて既読にする");
  expect(list()).toContain("タブを開く");
  ws.readAllNotices();
  tab.event({ state: "blocked", kind: "auth" });
  expect(list()).toContain("認証待ち");
  expect(list()).toContain("質問");
  expect(ws.notices.unread).toBe(0);
  tab.event({ state: "working" });
  expect(list()).not.toContain("認証待ち");
  expect(list()).toContain("質問");
});
