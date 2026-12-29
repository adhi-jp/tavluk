import { noticeLabel } from "../../src/lib/notices.svelte";
import { afterEach, beforeEach, expect, test, vi } from "vitest";
import { render } from "svelte/server";
import { tick } from "svelte";
import Notices from "../../src/components/Notices.svelte";
import SettingsFields from "../../src/components/SettingsFields.svelte";
import TabStrip from "../../src/components/TabStrip.svelte";
import { Workspace } from "../../src/lib/workspace.svelte";
import { ipc, type ToastOwner } from "../../src/lib/ipc";
import { expose } from "../../src/lib/e2e";
import { initial, moveTab, rename } from "../../src/lib/model";
import { SettingsForm } from "../../src/lib/settings-form.svelte";
import { settingsForm } from "./settings-file";
import samples from "../fixtures/async-notices.json";
import fixture from "../fixtures/notices.json";
import operationAlerts from "../fixtures/operation-alerts.json";

beforeEach(() => {
  vi.stubGlobal("document", { getElementById: () => null, querySelector: () => null });
  vi.spyOn(ipc, "letters").mockResolvedValue({ on: false, list: [] });
  vi.spyOn(ipc, "keepNotices").mockResolvedValue();
  vi.spyOn(ipc, "notice").mockResolvedValue();
});
afterEach(() => { vi.restoreAllMocks(); vi.unstubAllGlobals(); vi.useRealTimers(); });

const toastContext = expect.objectContaining({ epoch: expect.any(Number) });
const windowsCalls = () => vi.mocked(ipc.notice).mock.calls.map(([id, value]) => [id, value]);

const ai = { url: "https://example.invalid/v1", entered: true };

test("only an entered AI key has a button and its field offers deletion only for a stored key", async () => {
  const ws = new Workspace();
  const list = () => render(Notices, { props: { ws } }).body;
  expect(list()).not.toContain(fixture.key.button);
  ws.settings.ai = { ...ai, entered: false };
  expect(list()).not.toContain(fixture.key.button);
  ws.settings.ai = ai;
  expect(list()).toMatch(new RegExp(fixture.key.buttonPattern));
  for (const [stored, fits] of [[false, false], [true, true], [true, false]] as const) {
    vi.spyOn(ipc, "settingsForm").mockResolvedValue(settingsForm({ values: { "notifications.ai.url": ai.url }, hasKey: stored, keyFits: fits }));
    const form = new SettingsForm(ws, "notifications", vi.fn());
    await form.read();
    const { body } = render(SettingsFields, { props: { ws, form } });
    expect(body).toContain(ai.url);
    const key = /<input[^>]*id="ai-key"[^>]*>/.exec(body)![0];
    expect(key).toContain('type="password"');
    expect(key).toContain('autocomplete="off"');
    expect(key).toContain(fits ? fixture.key.registered : fixture.key.empty);
    expect(body.includes(fixture.key.wrongAddressHint)).toBe(stored && !fits);
    expect(body.includes(fixture.key.delete)).toBe(stored);
  }
});

function terminal(ws: Workspace, name = "A") {
  const tab = ws.sessions.get(ws.repeat()!)!;
  ws.active!.name = name;
  return tab;
}

const states = [
  ["done", fixture.labels.done], ["blocked", fixture.labels.permission], ["error", fixture.labels.error],
] as const;

function done(tab: ReturnType<typeof terminal>, text: string) {
  tab.event({ state: "working" });
  tab.event({ notice: { text, answer: true } });
  tab.event({ state: "done" });
}

test.each([true, false].flatMap(first => [0, 299, 300, 301].map(delay => ({ first, delay }))))(
  "an asynchronous question has its own record beside completion ($first, $delay ms)", async ({ first, delay }) => {
    vi.useFakeTimers();
    const ws = new Workspace();
    ws.settings.ai = ai;
    const write = vi.spyOn(ipc, "writeNotice").mockResolvedValue(null);
    const tab = terminal(ws);
    tab.event({ state: "working" });
    const question = { notice: { text: samples.question } };
    const end = { state: "done" } as const;
    tab.event(first ? question : end);
    await vi.advanceTimersByTimeAsync(delay);
    tab.event(first ? end : question);
    await vi.advanceTimersByTimeAsync(300);
    expect(write).not.toHaveBeenCalled();
    expect(ws.notices.list).toHaveLength(2);
    expect(ws.notices.list).toEqual(expect.arrayContaining([
      expect.objectContaining({ tab: 1, heading: "question", text: samples.body, state: false }),
      expect.objectContaining({ tab: 1, status: "done", text: "", state: true }),
    ]));
    expect(vi.mocked(ipc.notice).mock.calls.filter(([, t]) => t?.lines.includes(samples.body))).toHaveLength(1);
    expect(tab.state).toBe("done");
  });

test.each(["QAD", "AQD", "ADQ", "DAQ", "DQA", "QDA"])(
  "a question cannot consume either half of the separate completion in %s", async order => {
    vi.useFakeTimers();
    const ws = new Workspace();
    ws.settings.ai = ai;
    const write = vi.spyOn(ipc, "writeNotice").mockResolvedValue(null);
    const tab = terminal(ws);
    tab.event({ state: "working" });
    for (const action of order) {
      if (action === "D") tab.event({ state: "done" });
      else tab.event({ notice: { text: action === "Q" ? samples.question : samples.completion } });
    }
    await vi.advanceTimersByTimeAsync(300);
    expect(ws.notices.list).toHaveLength(2);
    expect(ws.notices.list.find(n => n.heading === "question")).toMatchObject({ text: samples.body, state: false });
    expect(ws.notices.list.find(n => n.status === "done")).toMatchObject({ text: samples.displayed });
    expect(write).not.toHaveBeenCalled();
  });

test.each(["D", "A", "DA", "AD"])("an earlier split event %s cannot replace a newer question", async order => {
  vi.useFakeTimers();
  const ws = new Workspace();
  const tab = terminal(ws);
  tab.event({ state: "working" });
  const half = (s: string) => tab.event(s === "D" ? { state: "done" } : { notice: { text: samples.completion } });
  half(order[0]!);
  await vi.advanceTimersByTimeAsync(100);
  tab.event({ notice: { text: samples.question } });
  if (order[1]) half(order[1]);
  await vi.advanceTimersByTimeAsync(300);
  expect(ws.notices.list).toHaveLength(2);
  expect(ws.notices.list[0]).toMatchObject({ heading: "question", text: samples.body });
  expect(vi.mocked(ipc.notice).mock.calls.at(-1)?.[1]?.lines.at(-1)).toBe(samples.body);
});

test.each([true, false])("a reported question wait keeps its own text, message first %s", async first => {
  vi.useFakeTimers();
  const ws = new Workspace();
  const tab = terminal(ws);
  tab.event({ state: "working" });
  const text = { notice: { text: samples.question } };
  const wait = { state: "blocked", kind: "question" } as const;
  tab.event(first ? text : wait);
  tab.event(first ? wait : text);
  await vi.advanceTimersByTimeAsync(300);
  expect(ws.notices.list).toMatchObject([{ kind: "question", state: true, text: samples.body }]);
  expect(vi.mocked(ipc.notice).mock.calls.at(-1)?.[1]?.lines.at(-1)).toBe(samples.body);
});

test("the visit flag covers questions waiting behind another message", async () => {
  vi.useFakeTimers();
  const ws = new Workspace();
  const tab = terminal(ws);
  tab.event({ notice: { text: samples.completion } });
  tab.event({ notice: { text: samples.question } });
  ws.focused = true;
  ws.seen(true);
  ws.focused = false;
  await vi.advanceTimersByTimeAsync(300);
  expect(ws.notices.list).toHaveLength(2);
  expect(ws.notices.unread).toBe(0);
  expect(vi.mocked(ipc.notice).mock.calls.filter(([, t]) => t)).toHaveLength(0);
});

test("a queued completion suppressed on focus cannot also silence the question being saved", async () => {
  vi.useFakeTimers();
  const ws = new Workspace();
  const tab = terminal(ws);
  terminal(ws, "B");
  let release!: () => void;
  vi.mocked(ipc.keepNotices).mockReturnValueOnce(new Promise(resolve => release = resolve));
  tab.event({ state: "working" });
  tab.event({ notice: { text: samples.question } });
  await vi.advanceTimersByTimeAsync(300);
  tab.event({ state: "done", msg: samples.displayed });
  ws.focused = true;
  release();
  await vi.advanceTimersByTimeAsync(0);
  const banners = vi.mocked(ipc.notice).mock.calls.filter(([, t]) => t);
  expect(banners).toHaveLength(0);
  expect(ws.notices.cards.filter(c => c.kind === "question").map(c => c.text)).toEqual([samples.body]);
});

test.each(["done", "message"])("a question interrupting %s can still pair with its reported wait", async first => {
  vi.useFakeTimers();
  const ws = new Workspace();
  const tab = terminal(ws);
  tab.event({ state: "working" });
  if (first === "done") tab.event({ state: "done" });
  else tab.event({ notice: { text: samples.completion } });
  tab.event({ notice: { text: samples.question } });
  tab.event({ state: "blocked", kind: "question" });
  await vi.advanceTimersByTimeAsync(300);
  expect(ws.notices.list).toHaveLength(2);
  expect(ws.notices.list[0]).toMatchObject({ text: samples.body, kind: "question", state: true });
  expect(vi.mocked(ipc.notice).mock.calls.at(-1)?.[1]?.lines.at(-1)).toBe(samples.body);
});

test.each(["question", "permission"] as const)("a late %s wait can show a matching unread prompt", async kind => {
  vi.useFakeTimers();
  const ws = new Workspace();
  const tab = terminal(ws);
  const question = kind === "question";
  tab.event({ notice: { text: question ? samples.question : samples.prompts[0]! } });
  await vi.advanceTimersByTimeAsync(301);
  tab.event({ state: "blocked", kind });
  await vi.advanceTimersByTimeAsync(300);
  expect(vi.mocked(ipc.notice).mock.calls.at(-1)?.[1]?.lines.at(-1)).toBe(question ? samples.body : samples.prompts[0]);
});

test.each((["done", "error"] as const).flatMap(boundary =>
  [0, 301].flatMap(delay => ["question", "message"].map(source => ({ boundary, delay, source })))))(
  "a watched $boundary stops unread $source text from reaching a later question ($delay ms)",
  async ({ boundary, delay, source }) => {
    vi.useFakeTimers();
    const ws = new Workspace();
    const tab = terminal(ws);
    const oldText = source === "question" ? samples.body : samples.other;
    tab.event({ notice: { text: source === "question" ? samples.question : samples.other } });
    await vi.advanceTimersByTimeAsync(delay);
    ws.focused = true;
    tab.event({ state: boundary, msg: samples.displayed });
    ws.focused = false;
    await vi.advanceTimersByTimeAsync(300);
    expect(ws.notices.list.some(n => n.status === boundary)).toBe(false);

    tab.event({ state: "blocked", kind: "question" });
    await vi.advanceTimersByTimeAsync(300);
    expect(ws.notices.list).toMatchObject([
      { state: true, status: "blocked", kind: "question", text: "" },
      { state: false, text: oldText, unread: source === "question" || delay > 0 },
    ]);
    expect(ipc.notice).toHaveBeenLastCalledWith(tab.key.id, { lines: ["A", ws.notices.list[0]!.label] }, toastContext);
  },
);

test.each(["done", "error"] as const)("a delayed %s alert can use unread text from its own turn", async state => {
  vi.useFakeTimers();
  const ws = new Workspace();
  const tab = terminal(ws);
  tab.event({ state: "working" });
  tab.event({ notice: { title: fixture.message.reportTitle, text: samples.other } });
  tab.event({ state });
  await vi.advanceTimersByTimeAsync(300);
  expect(ws.notices.list[0]).toMatchObject({ status: state, text: "" });
  expect(ipc.notice).toHaveBeenLastCalledWith(tab.key.id, { lines: ["A", ws.notices.list[0]!.label, samples.other] }, toastContext);
});

test.each(["done", "error"] as const)("a question buffered before the recorded %s cannot supply a later wait", async state => {
  vi.useFakeTimers();
  const ws = new Workspace();
  const tab = terminal(ws);
  tab.event({ state: "working" });
  tab.event({ notice: { text: samples.completion } });
  tab.event({ notice: { text: samples.question } });
  tab.event({ state });
  await vi.advanceTimersByTimeAsync(300);
  tab.event({ state: "blocked", kind: "question" });
  await vi.advanceTimersByTimeAsync(300);
  expect(ipc.notice).toHaveBeenLastCalledWith(tab.key.id, { lines: ["A", ws.notices.list[0]!.label] }, toastContext);
});

test.each([true, false])("a question after Done can still supply the next wait (watched %s)", async watched => {
  vi.useFakeTimers();
  const ws = new Workspace();
  const tab = terminal(ws);
  ws.focused = watched;
  tab.event({ state: "done" });
  ws.focused = false;
  tab.event({ notice: { text: samples.question } });
  await vi.advanceTimersByTimeAsync(301);
  tab.event({ state: "blocked", kind: "question" });
  await vi.advanceTimersByTimeAsync(300);
  expect(ipc.notice).toHaveBeenLastCalledWith(tab.key.id, { lines: ["A", ws.notices.list[0]!.label, samples.body] }, toastContext);
});

test("a completion routed to a card can still show unread text from its own turn", async () => {
  vi.useFakeTimers();
  const ws = new Workspace();
  const tab = terminal(ws);
  ws.openNotices();
  tab.event({ state: "working" });
  tab.event({ notice: { title: fixture.message.reportTitle, text: samples.other } });
  await vi.advanceTimersByTimeAsync(0);
  let finish!: () => void;
  vi.mocked(ipc.notice).mockReturnValueOnce(new Promise(resolve => finish = () => resolve("foreground")));
  // Pairing a Markdown separator produces a completion with no display text.
  tab.event({ notice: { text: "---" } });
  tab.event({ notice: { text: samples.question } });
  tab.event({ state: "done" });
  ws.focused = true;
  finish();
  await vi.advanceTimersByTimeAsync(0);
  expect(ws.notices.list.find(n => n.status === "done")).toMatchObject({ text: "" });
  expect(ws.notices.cards.find(c => c.kind === "done")?.text).toBe(samples.other);
});

test("starting another command does not deliver a completion still waiting for text", async () => {
  vi.useFakeTimers();
  const ws = new Workspace();
  const tab = terminal(ws);
  terminal(ws, "B");
  ws.focused = true;
  tab.event({ state: "done" });
  tab.event({ prompt: "C" });
  tab.event({ state: "unknown" });
  await vi.advanceTimersByTimeAsync(300);
  expect(ws.notices.list).toMatchObject([{ status: "done" }]);
  expect(ws.notices.cards).toEqual([]);
});

test.each([true, false])("a new shell command cannot borrow an earlier message (pending %s)", async pending => {
  vi.useFakeTimers();
  const ws = new Workspace();
  const tab = terminal(ws);
  tab.event({ notice: { text: samples.other } });
  if (!pending) await vi.advanceTimersByTimeAsync(300);
  tab.event({ prompt: "A" });
  tab.event({ state: "shell" });
  tab.event({ prompt: "C" });
  tab.event({ state: "unknown" });
  tab.event({ state: "blocked", kind: "auth" });
  await vi.advanceTimersByTimeAsync(300);
  expect(ws.notices.list).toMatchObject([{ text: "", kind: "auth" }, { text: samples.other, unread: true }]);
  expect(windowsCalls().at(-1)).toEqual([1, { lines: ["A", fixture.labels.signIn] }]);
});

test.each(["question", "permission"] as const)("a sign-in replaces a visible %s wait without losing history", async kind => {
  const ws = new Workspace();
  const tab = terminal(ws);
  terminal(ws, "B");
  tab.event({ state: "blocked", kind, msg: samples.other });
  tab.event({ state: "blocked", kind: "auth" });
  await tick();
  expect(windowsCalls()).toEqual([[1, { lines: ["A", fixture.labels[kind], samples.other] }], [1, null]]);
  expect(ws.notices.list).toMatchObject([{ kind, unread: true }]);
  expect(ws.nextAttention?.id).toBe(1);
});

test.each(["permission", "question"] as const)("a %s wait refined before its first alert shows the current kind once", async kind => {
  vi.useFakeTimers();
  const ws = new Workspace();
  const tab = terminal(ws);
  tab.event({ state: "blocked", kind });
  await vi.advanceTimersByTimeAsync(100);
  tab.event({ state: "blocked", kind: "auth" });
  await vi.advanceTimersByTimeAsync(200);
  expect(windowsCalls()).toEqual([[1, { lines: ["A", fixture.labels.signIn] }]]);
  expect(ws.notices.list).toMatchObject([{ kind: "auth", unread: true }]);
});

test("an approval prompt joins the permission wait that replaced a pending question", async () => {
  vi.useFakeTimers();
  const ws = new Workspace();
  const tab = terminal(ws);
  tab.event({ state: "blocked", kind: "question" });
  tab.event({ state: "blocked", kind: "permission" });
  tab.event({ notice: { text: fixture.message.approval } });
  await vi.advanceTimersByTimeAsync(300);
  expect(windowsCalls()).toEqual([[1, { lines: ["A", fixture.labels.permission, fixture.message.approval] }]]);
  expect(ws.notices.list).toMatchObject([{ kind: "permission", text: fixture.message.approval }]);
});

test("a late question is separate from a sign-in that superseded its wait", async () => {
  vi.useFakeTimers();
  const ws = new Workspace();
  const tab = terminal(ws);
  tab.event({ state: "blocked", kind: "question" });
  tab.event({ state: "blocked", kind: "auth" });
  tab.event({ notice: { text: samples.question } });
  await vi.advanceTimersByTimeAsync(300);
  expect(ws.notices.list).toMatchObject([{ heading: "question", text: samples.body }, { kind: "question", text: "" }]);
  expect(windowsCalls()).toEqual([[1, { lines: ["A", fixture.labels.question, samples.body] }]]);
});

test.each(["close", "auth"])("a live question card disappears on %s while its history stays unread", async action => {
  const ws = new Workspace();
  const tab = terminal(ws);
  ws.focused = true;
  tab.event({ state: "blocked", kind: "question", msg: samples.other });
  expect(ws.notices.cards).toHaveLength(1);
  if (action === "close") {
    await ws.close(ws.active!);
    ws.confirm!.accept();
  } else tab.event({ state: "blocked", kind: "auth" });
  expect(ws.notices.cards).toEqual([]);
  expect(ws.notices.list).toMatchObject([{ kind: "question", unread: true }]);
});

const boundaryCases = (["working", "done", "error"] as const).flatMap(boundary =>
  (["blocked", "done", "error"] as const).flatMap(state => [true, false].map(foreground =>
    ({ boundary, state, foreground }))));

test.each(boundaryCases)(
  "unread text before $boundary is absent from the next $state alert (foreground $foreground)",
  async ({ boundary, state, foreground }) => {
    vi.useFakeTimers();
    const ws = new Workspace();
    const tab = terminal(ws);
    terminal(ws, "B");
    ws.focused = foreground;
    tab.event({ notice: { title: fixture.message.reportTitle, text: samples.other } });
    tab.event({ state: boundary, msg: samples.displayed });
    await vi.advanceTimersByTimeAsync(0);
    if (state === boundary) tab.event({ state: "idle" });
    tab.event({ state });
    await vi.advanceTimersByTimeAsync(300);
    const latest = ws.notices.list[0]!;
    expect(latest).toMatchObject({ state: true, status: state, text: "" });
    expect(ws.notices.list.at(-1)).toMatchObject({ text: samples.other, unread: true });
    if (foreground) {
      expect(ws.notices.cards.find(c => c.entry.id === latest.id)?.text).toBe("");
      expect(ipc.notice).not.toHaveBeenCalled();
    } else {
      expect(ipc.notice).toHaveBeenLastCalledWith(tab.key.id, { lines: ["A", latest.label] }, toastContext);
    }
  },
);

test.each(["question", "permission"] as const)(
  "a matching prompt belongs to this generation and this turn only (%s)", kind => {
    const ws = new Workspace();
    const text = kind === "question" ? samples.body : samples.prompts[0]!;
    const hint = {
      name: "A", tab: 1, generation: 4, label: "", state: false, unread: true, text,
      heading: kind === "question" ? "question" as const : undefined,
    };
    const wait = {
      name: "A", tab: 1, generation: 5, label: "", time: 0, text: "", state: true, unread: true,
      status: "blocked" as const, kind,
    };
    const previous = ws.notices.add(hint);
    expect(ws.notices.latestText({ ...wait, id: previous.id + 1 })).toBeUndefined();
    const current = ws.notices.add({ ...hint, generation: wait.generation });
    const other = ws.notices.add({ ...hint, tab: 2, generation: wait.generation, text: samples.other });
    const next = { ...wait, id: other.id + 1 };
    expect(ws.notices.latestText(next)).toBe(text);
    ws.notices.restore(8, ws.notices.list);
    expect(ws.notices.latestText(next)).toBeUndefined();
    expect(ws.notices.list).toContain(current);
    const fresh = ws.notices.add({ ...hint, generation: wait.generation });
    expect(ws.notices.latestText({ ...wait, id: fresh.id + 1 })).toBe(text);
    ws.notices.startTurn(wait.tab);
    expect(ws.notices.latestText({ ...wait, id: fresh.id + 1 })).toBeUndefined();
    expect(ws.notices.unread).toBe(4);
  },
);

test.each(["focus", "working"])("the latest question stays queued if %s cancels completion", async why => {
  vi.useFakeTimers();
  const ws = new Workspace();
  const tab = terminal(ws);
  terminal(ws, "B");
  let release!: () => void;
  vi.mocked(ipc.keepNotices).mockReturnValueOnce(new Promise(resolve => release = resolve));
  tab.event({ state: "working" });
  for (const suffix of ["1", "2"]) {
    tab.event({ notice: { text: samples.question + suffix } });
    await vi.advanceTimersByTimeAsync(300);
  }
  tab.event({ state: "done", msg: samples.displayed });
  if (why === "focus") ws.focused = true;
  else tab.event({ state: "working" });
  release();
  await vi.advanceTimersByTimeAsync(0);
  if (why === "focus") {
    expect(ws.notices.cards.filter(c => c.kind === "question").map(c => c.text)).toEqual([samples.body + "2", samples.body + "1"]);
    expect(vi.mocked(ipc.notice).mock.calls.filter(([, t]) => t)).toHaveLength(0);
  } else {
    expect(vi.mocked(ipc.notice).mock.calls.at(-1)?.[1]?.lines.at(-1)).toBe(samples.body + "2");
  }
});

test("a failed snapshot leaves the previous toast dismissible", async () => {
  vi.useFakeTimers();
  const ws = new Workspace();
  const tab = terminal(ws);
  tab.event({ state: "done", msg: samples.displayed });
  await vi.advanceTimersByTimeAsync(0);
  vi.mocked(ipc.keepNotices).mockRejectedValueOnce(new Error());
  tab.event({ notice: { text: samples.question } });
  await vi.advanceTimersByTimeAsync(300);
  ws.focused = true;
  ws.seen();
  await vi.advanceTimersByTimeAsync(0);
  expect(ipc.notice).toHaveBeenLastCalledWith(1, null, toastContext);
});

test.each(samples.prompts)("a prompt is never an answer: %s", async text => {
  vi.useFakeTimers();
  const ws = new Workspace();
  ws.settings.ai = ai;
  const write = vi.spyOn(ipc, "writeNotice").mockResolvedValue(null);
  const tab = terminal(ws);
  for (const first of [true, false]) {
    tab.event({ state: "working" });
    if (first) tab.event({ notice: { text } });
    tab.event({ state: "done" });
    if (!first) tab.event({ notice: { text } });
    await vi.advanceTimersByTimeAsync(300);
  }
  expect(write).not.toHaveBeenCalled();
  expect(ws.notices.list.filter(n => !n.state).map(n => n.text)).toEqual([text, text]);
  expect(ws.notices.list.filter(n => n.status === "done").map(n => n.text)).toEqual(["", ""]);
});

test.each([
  { state: "blocked", kind: "question" },
  { state: "error" },
  { state: "done" },
] as const)("an approval stays separate from $state $kind in either order", async status => {
  vi.useFakeTimers();
  const message = { notice: { text: samples.prompts[0]! } };
  for (const first of [true, false]) {
    const ws = new Workspace();
    const from = terminal(ws);
    from.event({ state: "working" });
    from.event(first ? message : status);
    from.event(first ? status : message);
    await vi.advanceTimersByTimeAsync(300);
    expect(ws.notices.list).toHaveLength(2);
    expect(ws.notices.list.find(n => n.state)).toMatchObject({ status: status.state, text: "" });
    expect(ws.notices.list.find(n => !n.state)).toMatchObject({ text: message.notice.text });
  }
});

test.each(["stored", "read", "retried", "failed"] as const)("Windows waits for the snapshot containing that question (%s)", async outcome => {
  vi.useFakeTimers();
  const ws = new Workspace();
  const from = terminal(ws);
  const other = terminal(ws, "B");
  from.event({ state: "working" });
  const keep = vi.mocked(ipc.keepNotices);
  let release!: () => void;
  keep.mockReturnValueOnce(new Promise(resolve => release = resolve));
  let attempts = 0;
  let snapshot: typeof ws.notices.list = [];
  keep.mockImplementation(async (_, list) => {
    attempts++;
    if (outcome === "failed" || (outcome === "retried" && attempts === 1)) throw new Error();
    snapshot = structuredClone(list);
  });
  other.event({ notice: { title: "B", text: samples.other } });
  from.event({ notice: { text: samples.question } });
  await vi.advanceTimersByTimeAsync(300);
  expect(ws.notices.list[0]).toMatchObject({ tab: from.key.id, text: samples.body });
  const banners = () => vi.mocked(ipc.notice).mock.calls.filter(([id, value]) => id === from.key.id && value);
  expect(banners()).toHaveLength(0);
  if (outcome === "read") {
    ws.focused = true;
    ws.select(from.key.id);
    ws.focused = false;
  }
  release();
  await vi.advanceTimersByTimeAsync(0);
  expect(banners()).toHaveLength(Number(outcome !== "read"));
  expect(ws.messages).toHaveLength(Number(outcome === "failed"));
  if (outcome === "failed" || outcome === "retried") expect(attempts).toBe(2);
  expect(ws.notices.list[0]?.text).toBe(samples.body);
  if (outcome === "failed") {
    return;
  }
  const reconnect = new Workspace();
  reconnect.notices.restore(2, snapshot);
  expect(reconnect.notices.list[0]).toMatchObject({ heading: "question", unread: outcome !== "read" });
  reconnect.notices.read(from.key.id);
  const html = render(Notices, { props: { ws: reconnect } }).body;
  expect(html.split(samples.body)).toHaveLength(2);
  expect(html).toContain(fixture.labels.question);
  expect(from.state).toBe("working");
});

test("only blocked reports and their messages lose approval prefixes, a lone question gets its label", () => {
  vi.useFakeTimers();
  const ws = new Workspace();
  const tab = terminal(ws);
  const command = fixture.prefixes.command;
  tab.event({ state: "blocked", msg: "approve " + command });
  tab.event({ state: "error", msg: fixture.prefixes.answerWithFormatting });
  tab.event({ state: "blocked", kind: "question", msg: fixture.prefixes.answer });
  tab.event({ state: "working" });
  tab.event({ notice: { text: fixture.prefixes.approvalWithoutBody + command } });
  tab.event({ state: "blocked" });
  tab.event({ state: "working" });
  tab.event({ state: "blocked" });
  tab.event({ notice: { text: fixture.prefixes.approval } });
  tab.event({ notice: { title: fixture.prefixes.explicitTitle, text: fixture.prefixes.question } });
  tab.event({ notice: { text: fixture.prefixes.quotedQuestion } });
  vi.advanceTimersByTime(300);
  expect(ws.notices.list.map(n => [noticeLabel(n, ws.locale), n.text]).reverse()).toEqual([
    [fixture.labels.permission, command], [fixture.labels.error, fixture.prefixes.answerWithFormatting], [fixture.labels.question, fixture.prefixes.plainBody], [fixture.labels.permission, command],
    [fixture.labels.permission, fixture.prefixes.plainBody], [fixture.prefixes.explicitTitle, fixture.prefixes.question], [fixture.labels.question, fixture.prefixes.quotedBody],
  ]);
});

test("the list shows the original at once and later the text of the toast in its place", async () => {
  const ws = new Workspace();
  const tab = terminal(ws);
  ws.settings.ai = ai;
  const write = vi.spyOn(ipc, "writeNotice").mockResolvedValue(fixture.ai.generatedMarkdown + fixture.ai.emoji.repeat(1000));
  const answer = fixture.ai.answerMarkdown + fixture.ai.wideCharacter.repeat(3000);
  done(tab, answer);
  expect(write).toHaveBeenCalledExactlyOnceWith(answer);
  expect(ipc.notice).not.toHaveBeenCalled();
  const text = fixture.ai.answerTextWithNewline + fixture.ai.wideCharacter.repeat(988) + fixture.ai.ellipsis;
  expect(ws.notices.list).toMatchObject([{ text, label: fixture.labels.done, unread: true }]);
  const body = () => render(Notices, { props: { ws } }).body;
  expect(body()).toContain(fixture.ai.answerText);
  expect(body()).not.toMatch(new RegExp(fixture.ai.hiddenSummaryPattern));
  await tick();
  expect(ipc.notice).toHaveBeenCalledExactlyOnceWith(1, { lines: ["A", fixture.labels.generated, fixture.ai.generatedTextWithNewline + fixture.ai.emoji.repeat(996) + fixture.ai.ellipsis] }, toastContext);
  expect(ws.notices.list).toMatchObject([{ text, label: fixture.labels.done, unread: true }]);
  const html = body();
  expect(html).toContain(fixture.labels.generated);
  expect(html).toMatch(new RegExp(fixture.ai.originalButtonPattern));
  expect(html).toMatch(new RegExp(fixture.ai.openTabButtonPattern));
  expect(html).toMatch(new RegExp(fixture.ai.renderedSummaryPattern));
  expect(body()).not.toContain(fixture.ai.omittedOriginal);
  expect(ipc.keepNotices).toHaveBeenLastCalledWith(0, ws.notices.list, 0);
});

test("only an explicit finished answer goes to the AI, never a timed pair in either order", async () => {
  vi.useFakeTimers();
  const ws = new Workspace();
  const tab = terminal(ws);
  const write = vi.spyOn(ipc, "writeNotice").mockResolvedValue(null);
  done(tab, fixture.ai.defaultMarkdown);
  expect(ipc.notice).toHaveBeenCalledWith(1, { lines: ["A", fixture.labels.done, fixture.ai.defaultText] }, toastContext);
  ws.settings.ai = ai;
  ws.settings.agent_text = false;
  done(tab, fixture.ai.hiddenText);
  ws.settings.agent_text = true;
  ws.settings.enabled = false;
  done(tab, fixture.ai.silentText);
  ws.settings.enabled = true;
  tab.event({ state: "blocked", msg: fixture.prefixes.inlineCommand });
  tab.event({ state: "error", msg: fixture.message.failure });
  tab.event({ notice: { text: fixture.message.standaloneMarkdown } });
  await vi.advanceTimersByTimeAsync(300);
  tab.event({ state: "done", msg: fixture.message.detailMarkdown });
  tab.event({ state: "working" });
  tab.event({ notice: { text: fixture.message.otherMarkdown } });
  tab.event({ notice: { text: fixture.message.reply, answer: true } });
  tab.event({ state: "done" });
  expect(ws.notices.list.slice(0, 4).map(n => n.text)).toEqual([fixture.message.reply, fixture.message.otherMarkdown, fixture.message.detailMarkdown, fixture.message.standaloneMarkdown]);
  await tick();
  expect(write).toHaveBeenCalledExactlyOnceWith(fixture.message.reply);
  write.mockClear();
  done(tab, "---\n***");
  expect(ws.notices.list[0]?.text).toBe("");
  await tick();
  expect(write).not.toHaveBeenCalled();
  tab.event({ state: "working" });
  tab.event({ notice: { text: fixture.message.firstMarkdown } });
  tab.event({ state: "done" });
  await tick();
  tab.event({ state: "working" });
  tab.event({ state: "done" });
  vi.advanceTimersByTime(299);
  tab.event({ notice: { text: fixture.message.lastCode } });
  await vi.advanceTimersByTimeAsync(0);
  expect(write).not.toHaveBeenCalled();
  expect(ws.notices.list.slice(0, 2).map(n => n.text)).toEqual([fixture.message.after, fixture.message.before]);
  expect(ipc.notice).toHaveBeenLastCalledWith(1, { lines: ["A", fixture.labels.done, fixture.message.after] }, toastContext);
  expect(ws.messages).toEqual([]);
});

test("one request at a time per tab lets another tab finish and shows the second original immediately", async () => {
  const ws = new Workspace();
  ws.settings.ai = ai;
  const a = terminal(ws);
  const b = terminal(ws, "B");
  const write = vi.spyOn(ipc, "writeNotice").mockResolvedValue(fixture.ai.generatedText);
  done(a, fixture.ai.firstInput);
  done(b, fixture.message.other);
  done(a, fixture.message.nextMarkdown);
  expect(write.mock.calls).toEqual([[fixture.ai.firstInput], [fixture.message.other]]);
  expect(ipc.notice).toHaveBeenCalledExactlyOnceWith(1, { lines: ["A", fixture.labels.done, fixture.message.next] }, toastContext);
  await tick();
  expect(windowsCalls()).toEqual([
    [1, { lines: ["A", fixture.labels.done, fixture.message.next] }], [2, { lines: ["B", fixture.labels.generated, fixture.ai.generatedText] }],
  ]);
});

test.each(["seen", "closed", "newer", "disabled"])("a late popup is suppressed when %s", async action => {
  const ws = new Workspace();
  ws.settings.ai = ai;
  const tab = terminal(ws);
  const write = vi.spyOn(ipc, "writeNotice").mockResolvedValue(fixture.ai.outdatedText);
  done(tab, fixture.message.reply);
  if (action === "seen") {
    ws.focused = true;
    ws.seen();
    ws.focused = false;
  } else if (action === "closed") {
    tab.exit(0);
    await ws.close(ws.active!);
  } else if (action === "newer") tab.event({ state: "error", msg: fixture.message.failure });
  else ws.settings.enabled = false;
  await tick();
  expect(write).toHaveBeenCalledExactlyOnceWith(fixture.message.reply);
  expect(windowsCalls()).toEqual(action === "newer" ? [[1, { lines: ["A", fixture.labels.error, fixture.message.failure] }]] : []);
  expect(ws.notices.list.find(n => n.text === fixture.message.reply)!.generated).toBe(fixture.ai.outdatedText);
  if (action === "closed") {
    const { body } = render(Notices, { props: { ws } });
    expect(body).toContain(fixture.labels.closedTab);
    expect(body).not.toMatch(new RegExp(fixture.ai.closedButtonPattern));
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
  form.key = fixture.key.changedKey;
  await form.save();
  expect(save).toHaveBeenCalledExactlyOnceWith({ values: {}, stamps: file.stamps, aiKey: fixture.key.changedKey });
}

test("failure falls back to the original and warns once until success, a settings change or a new key", async () => {
  const ws = await attachedWithAi();
  const write = vi.spyOn(ipc, "writeNotice").mockRejectedValue(fixture.ai.modelError);
  try {
    const tab = terminal(ws);
    const finish = async () => { done(tab, fixture.ai.resultMarkdown); await tick(); };
    await finish();
    expect(ipc.notice).toHaveBeenLastCalledWith(tab.key.id, { lines: ["A", fixture.labels.done, fixture.message.result] }, toastContext);
    expect(ws.messages).toEqual([fixture.ai.fallbackWithModelError]);
    ws.dismissAlert(ws.alerts[0]!);
    await finish();
    expect(ws.messages).toEqual([]);
    write.mockResolvedValueOnce(fixture.ai.summary).mockResolvedValueOnce("---");
    await finish();
    await finish();
    expect(ipc.notice).toHaveBeenLastCalledWith(tab.key.id, { lines: ["A", fixture.labels.done, fixture.message.result] }, toastContext);
    expect(ws.messages[0]).toContain(fixture.ai.emptyResponse);
    ws.dismissAlert(ws.alerts[0]!);
    await vi.advanceTimersByTimeAsync(1000);
    await finish();
    expect(ws.messages).toHaveLength(1);
    ws.dismissAlert(ws.alerts[0]!);
    await saveKey(ws);
    await finish();
    expect(ws.messages).toHaveLength(1);
    expect(write).toHaveBeenCalledTimes(6);
  } finally { ws.stop(); }
});

test("an empty AI reply translates both parts of the visible warning without touching history", async () => {
  const ws = await attachedWithAi();
  vi.spyOn(ipc, "setLanguage").mockImplementation(async preference => ({
    preference, locale: preference === "ja" ? "ja" : "en",
  }));
  const write = vi.spyOn(ipc, "writeNotice").mockResolvedValue("---");
  try {
    await ws.setLanguage("en");
    const tab = terminal(ws);
    done(tab, fixture.ai.resultMarkdown);
    await tick();
    const alert = ws.alerts[0]!;
    expect(alert.text).toBe(operationAlerts.en.aiEmpty);
    const history = ws.notices.list.map(notice => notice.text);

    await ws.setLanguage("ja");
    expect(ws.alerts).toEqual([{ id: alert.id, text: operationAlerts.ja.aiEmpty }]);
    expect(ws.notices.list.map(notice => notice.text)).toEqual(history);
    expect(write).toHaveBeenCalledOnce();
  } finally { ws.stop(); }
});

test.each(["settings", "key"])("an old failure after a change of %s leaves the next warning available", async change => {
  const ws = await attachedWithAi();
  let reject!: (reason: string) => void;
  const write = vi.spyOn(ipc, "writeNotice").mockRejectedValue(fixture.ai.newError)
    .mockReturnValueOnce(new Promise((_, fail) => reject = fail));
  try {
    const tab = terminal(ws);
    done(tab, fixture.message.previousMarkdown);
    expect(write).toHaveBeenCalledOnce();
    if (change === "settings") {
      vi.mocked(ipc.settings).mockResolvedValueOnce({ ...ws.settings, ai: { ...ai, url: ai.url + "/other" } });
      await vi.advanceTimersByTimeAsync(1000);
    } else {
      await saveKey(ws);
    }
    reject(fixture.ai.oldError);
    await tick();
    expect(ws.messages).toEqual([]);
    expect(ipc.notice).toHaveBeenLastCalledWith(tab.key.id, { lines: ["A", fixture.labels.done, fixture.message.previous] }, toastContext);
    done(tab, fixture.message.next);
    await tick();
    expect(ws.messages).toEqual([fixture.ai.fallbackWithNewError]);
  } finally { ws.stop(); }
});

test.each(states)("an untitled message and %s in one burst give one entry and one toast", async (state, label) => {
  vi.useFakeTimers();
  const ws = new Workspace();
  const tab = terminal(ws);
  tab.event({ notice: { text: fixture.message.body } });
  if (state === "error") tab.event({ notice: { text: fixture.message.reply, answer: true } });
  expect(ws.notices.list).toEqual([]);
  expect(ipc.notice).not.toHaveBeenCalled();
  tab.event({ state });
  expect(ws.notices.list).toMatchObject([{ tab: 1, label, text: fixture.message.body, state: true, unread: true }]);
  await vi.advanceTimersByTimeAsync(300);
  expect(ws.notices.unread).toBe(1);
  expect(ipc.notice).toHaveBeenCalledExactlyOnceWith(1, { lines: ["A", label, fixture.message.body] }, toastContext);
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
  tab.event({ notice: { text: fixture.message.body } });
  expect(ws.notices.list).toMatchObject([{ tab: 1, label, text: fixture.message.body, state: true, unread: true }]);
  expect(ipc.notice).toHaveBeenCalledExactlyOnceWith(1, { lines: ["A", label, fixture.message.body] }, toastContext);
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
  else expect(ipc.notice).toHaveBeenCalledExactlyOnceWith(1, { lines: ["A", label] }, toastContext);
});

test.each([
  ["permission", fixture.labels.signIn],
  ["question", fixture.labels.question],
] as const)("a silent state change records one pending sign-in refined to %s", async (kind, expected) => {
  vi.useFakeTimers();
  const ws = new Workspace();
  const tab = terminal(ws);
  tab.event({ state: "blocked", kind: "auth" });
  vi.advanceTimersByTime(100);
  tab.event({ state: "blocked", kind });
  expect(ws.notices.list).toEqual([]);
  tab.event({ state: "working" });
  expect(ws.notices.list).toMatchObject([{ label: expected, text: "" }]);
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
  b.event({ notice: { text: fixture.message.other } });
  await vi.advanceTimersByTimeAsync(299);
  a.event({ notice: { text: fixture.message.approval } });
  await vi.advanceTimersByTimeAsync(300);
  expect(ws.notices.list.map(n => [n.tab, n.label, n.text])).toEqual([
    [2, "", fixture.message.other], [1, fixture.labels.permission, fixture.message.approval], [1, fixture.labels.done, ""],
  ]);
  expect(windowsCalls()).toEqual([
    [1, { lines: ["A", fixture.labels.permission, fixture.message.approval] }], [2, { lines: ["B", fixture.message.other] }],
  ]);
});

test("a state with details and a titled message each release a waiting state first", async () => {
  vi.useFakeTimers();
  const ws = new Workspace();
  const tab = terminal(ws);
  tab.event({ state: "done" });
  tab.event({ state: "error", msg: fixture.message.failure });
  expect(ws.notices.list.map(n => [noticeLabel(n, ws.locale), n.text])).toEqual([[fixture.labels.error, fixture.message.failure], [fixture.labels.done, ""]]);
  await vi.advanceTimersByTimeAsync(100);
  tab.event({ state: "blocked" });
  tab.event({ notice: { title: fixture.message.result, text: fixture.message.body } });
  expect(ws.notices.list.map(n => n.label)).toEqual([fixture.message.result, fixture.labels.permission, fixture.labels.error, fixture.labels.done]);
  await vi.advanceTimersByTimeAsync(300);
  expect(windowsCalls()).toEqual([
    [1, { lines: ["A", fixture.labels.error, fixture.message.failure] }], [1, null], [1, { lines: ["A", fixture.labels.permission] }],
  ]);
});

test.each(["", fixture.message.body])("a waiting state delivered in view is read without a toast (text=%s)", async text => {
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
  expect(ws.notices.list).toMatchObject([{ label: fixture.labels.error, text, state: true, unread: false }]);
  expect(ipc.notice).not.toHaveBeenCalled();
});

test("a question received in view stays read even after leaving during pairing", async () => {
  vi.useFakeTimers();
  const ws = new Workspace();
  const a = terminal(ws);
  ws.focused = true;
  a.event({ state: "working" });
  a.event({ notice: { text: fixture.message.continueQuestion } });
  vi.advanceTimersByTime(1);
  const b = terminal(ws, "B");
  ws.focused = false;
  b.event({ state: "done" });
  vi.advanceTimersByTime(298);
  expect(ws.notices.list).toEqual([]);
  expect(ipc.notice).not.toHaveBeenCalled();
  await vi.advanceTimersByTimeAsync(1);
  expect(ws.notices.list).toMatchObject([{ tab: 1, text: fixture.message.continueQuestion, label: "", unread: false, state: false }]);
  expect(ipc.notice).not.toHaveBeenCalled();
  await vi.advanceTimersByTimeAsync(1);
  expect(ws.notices.list).toMatchObject([{ tab: 2, text: "" }, { tab: 1, text: fixture.message.continueQuestion }]);
  expect(ipc.notice).toHaveBeenCalledExactlyOnceWith(2, { lines: ["B", fixture.labels.done] }, toastContext);
  expect(a.state).toBe("working");
  expect(a.unread).toBe(false);
});

test("a watched tab leaves the waiting message alone and forgets the answer on the state change", async () => {
  vi.useFakeTimers();
  const ws = new Workspace();
  const tab = terminal(ws);
  tab.event({ notice: { text: fixture.message.body } });
  tab.event({ notice: { text: fixture.message.reply, answer: true } });
  ws.focused = true;
  tab.event({ state: "blocked", msg: fixture.message.approval });
  vi.advanceTimersByTime(299);
  expect(ws.notices.list).toEqual([]);
  await vi.advanceTimersByTimeAsync(1);
  expect(ws.notices.list).toMatchObject([{ label: "", text: fixture.message.body, unread: false }]);
  expect(ipc.notice).not.toHaveBeenCalled();
  expect(tab.unread).toBe(false);
  ws.focused = false;
  tab.event({ state: "done" });
  await vi.advanceTimersByTimeAsync(300);
  expect(ipc.notice).toHaveBeenCalledExactlyOnceWith(1, { lines: ["A", fixture.labels.done] }, toastContext);
});

test("a second message releases the first and a titled message releases both in order", async () => {
  vi.useFakeTimers();
  const ws = new Workspace();
  const tab = terminal(ws);
  tab.event({ notice: { text: fixture.history.first } });
  vi.advanceTimersByTime(200);
  tab.event({ notice: { text: fixture.history.second } });
  expect(ws.notices.list).toMatchObject([{ text: fixture.history.first }]);
  await vi.advanceTimersByTimeAsync(100);
  expect(ipc.notice).toHaveBeenCalledExactlyOnceWith(1, { lines: ["A", fixture.history.first] }, toastContext);
  tab.event({ notice: { title: fixture.message.result, text: fixture.history.third } });
  expect(ws.notices.list.map(n => n.text)).toEqual([fixture.history.third, fixture.history.second, fixture.history.first]);
  await vi.advanceTimersByTimeAsync(300);
  expect(windowsCalls()).toEqual([
    [1, { lines: ["A", fixture.history.first] }], [1, { lines: ["A", fixture.history.second] }], [1, { lines: ["A", fixture.message.result, fixture.history.third] }],
  ]);
  expect(ws.notices.unread).toBe(3);
});

test("two answers before done keep only the newest, even across a repeated state report", async () => {
  vi.useFakeTimers();
  const ws = new Workspace();
  const tab = terminal(ws);
  tab.event({ state: "working" });
  tab.event({ notice: { answer: true, text: fixture.message.draft } });
  tab.event({ notice: { answer: true, text: fixture.message.finalDraft } });
  tab.event({ state: "working", msg: fixture.message.work });
  await vi.advanceTimersByTimeAsync(1000);
  expect(tab.unread).toBe(false);
  expect(ws.notices.list).toEqual([]);
  expect(ipc.notice).not.toHaveBeenCalled();
  tab.event({ state: "done" });
  expect(ws.notices.list).toMatchObject([{ label: fixture.labels.done, text: fixture.message.finalDraft, unread: true, state: true }]);
  expect(ipc.notice).toHaveBeenCalledExactlyOnceWith(1, { lines: ["A", fixture.labels.done, fixture.message.finalDraft] }, toastContext);
});

test.each(["blocked", "working"] as const)("an answer expires on a change to %s", async state => {
  vi.useFakeTimers();
  const ws = new Workspace();
  const tab = terminal(ws);
  tab.event({ notice: { answer: true, text: fixture.ai.outdatedText } });
  tab.event({ state });
  await tick();
  tab.event({ state: "done" });
  await vi.advanceTimersByTimeAsync(300);
  const labels = state === "working" ? [fixture.labels.done] : [fixture.labels.permission, fixture.labels.done];
  expect(ipc.notice).toHaveBeenCalledExactlyOnceWith(1, { lines: ["A", fixture.labels.done] }, toastContext);
  expect(ws.notices.list.map(n => n.label).reverse()).toEqual(labels);
  expect(ws.notices.list.map(n => n.text)).toEqual(labels.map(() => ""));
});

test("state text takes precedence over answers and is never repeated as unread message text", async () => {
  vi.useFakeTimers();
  const ws = new Workspace();
  const tab = terminal(ws);
  tab.event({ state: "blocked", kind: "question", msg: fixture.message.continueQuestion });
  await tick();
  tab.event({ notice: { answer: true, text: fixture.message.alternative } });
  tab.event({ state: "done", msg: fixture.message.detail });
  await tick();
  tab.event({ state: "error" });
  await vi.advanceTimersByTimeAsync(300);
  expect(windowsCalls()).toEqual([
    [1, { lines: ["A", fixture.labels.question, fixture.message.continueQuestion] }], [1, null],
    [1, { lines: ["A", fixture.labels.done, fixture.message.detail] }], [1, null],
    [1, { lines: ["A", fixture.labels.error] }],
  ]);
  expect(vi.mocked(ipc.notice).mock.calls.filter(([, value]) => !value).map(([, , context]) => context.group ?? "tabs"))
    .toEqual(["waits", "tabs"]);
  expect(ws.notices.list.map(n => n.text)).toEqual(["", fixture.message.detail, fixture.message.continueQuestion]);
});

test.each([true, false])("agent text enabled=%s controls state details and answers but keeps messages", async enabled => {
  vi.useFakeTimers();
  const ws = new Workspace();
  ws.settings.agent_text = enabled;
  const tab = terminal(ws);
  tab.event({ notice: { answer: true, text: fixture.message.reply } });
  tab.event({ state: "done" });
  await tick();
  tab.event({ state: "blocked", msg: fixture.message.approval });
  await tick();
  tab.event({ notice: { text: fixture.message.body } });
  vi.advanceTimersByTime(299);
  tab.event({ state: "error", msg: fixture.message.failure });
  expect(ws.notices.list.map(n => n.text)).toEqual([enabled ? fixture.message.failure : "", fixture.message.body, enabled ? fixture.message.approval : "", enabled ? fixture.message.reply : ""]);
  await vi.advanceTimersByTimeAsync(0);
  expect(windowsCalls()).toEqual([
    [1, { lines: enabled ? ["A", fixture.labels.done, fixture.message.reply] : ["A", fixture.labels.done] }],
    [1, null],
    [1, { lines: enabled ? ["A", fixture.labels.permission, fixture.message.approval] : ["A", fixture.labels.permission] }],
    [1, { lines: ["A", fixture.labels.error, enabled ? fixture.message.failure : fixture.message.body] }],
  ]);
});

test.each([{ notice: { text: fixture.message.body } }, { state: "done" }] as const)("closing a tab cancels delivery of %j", async event => {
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

test("an ordinary message in view goes to read history without acknowledging the question", () => {
  const ws = new Workspace();
  ws.focused = true;
  const tab = terminal(ws);
  tab.event({ state: "blocked", kind: "question", msg: fixture.message.continueQuestion });
  const refresh = vi.spyOn(tab.git, "stateChanged");
  const request = vi.spyOn(tab.git, "request");
  tab.event({ notice: { title: fixture.message.result, text: fixture.message.output } });
  expect(tab.unread).toBe(true);
  expect(ws.notices.cards).toMatchObject([{ kind: "question", text: fixture.message.continueQuestion }]);
  expect(ipc.notice).not.toHaveBeenCalled();
  expect(ws.notices.list).toMatchObject([
    { id: 2, tab: 1, name: "A", label: fixture.message.result, text: fixture.message.output, unread: false, state: false, time: expect.any(Number) },
    { id: 1, tab: 1, state: true, kind: "question", unread: true },
  ]);
  expect([tab.state, tab.kind, tab.msg]).toEqual(["blocked", "question", fixture.message.continueQuestion]);
  expect(refresh).not.toHaveBeenCalled();
  expect(request).not.toHaveBeenCalled();
});

test("disabled notifications or a pending exit still record messages and notifying transitions, without a toast", () => {
  vi.useFakeTimers();
  const ws = new Workspace();
  const tab = terminal(ws);
  ws.settings.enabled = false;
  tab.event({ notice: { text: fixture.message.body } });
  vi.advanceTimersByTime(300);
  expect(ws.notices.has(1)).toBe(true);
  tab.event({ state: "working" });
  tab.event({ state: "blocked", kind: "auth" });
  tab.event({ state: "blocked", kind: "question" });
  tab.event({ state: "done", msg: fixture.message.detail });
  expect(tab.unread).toBe(true);
  expect(ws.notices.list.map(n => [noticeLabel(n, ws.locale), n.text])).toEqual([[fixture.labels.done, fixture.message.detail], [fixture.labels.question, ""], ["", fixture.message.body]]);
  expect(ws.notices.unread).toBe(3);
  const other = terminal(ws);
  ws.settings.enabled = true;
  ws.quitting = true;
  other.event({ notice: { text: fixture.message.closing } });
  vi.advanceTimersByTime(300);
  other.event({ state: "error" });
  vi.advanceTimersByTime(300);
  expect(ws.notices.list.slice(0, 2).map(n => [n.tab, n.label, n.text, n.unread]))
    .toEqual([[2, fixture.labels.error, "", true], [2, "", fixture.message.closing, true]]);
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
  const marks = () => render(TabStrip, { props: { ws } }).body.split(fixture.history.unreadLabel).length - 1;
  expect(marks()).toBe(0);
  a.event({ notice: { text: fixture.message.addendum } });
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
  a.event({ notice: { text: fixture.message.previous } });
  vi.advanceTimersByTime(300);
  expect(ws.notices.has(1)).toBe(true);
  expect(ws.notices.cards).toMatchObject([{ entry: { name: "A" }, text: fixture.message.previous }]);
  await tick();
  a.event({ notice: { title: fixture.message.result, text: fixture.message.latest } });
  expect(ws.notices.cards[0]).toMatchObject({ entry: { name: "A", label: fixture.message.result }, text: fixture.message.latest });
  expect(ipc.notice).not.toHaveBeenCalled();
  ws.focused = false;
  b.event({ notice: { text: fixture.message.other } });
  vi.advanceTimersByTime(300);
  a.event({ state: "blocked", msg: fixture.message.approval });
  await tick();
  expect(ipc.notice).toHaveBeenLastCalledWith(1, { lines: ["A", fixture.labels.permission, fixture.message.approval] }, toastContext);
  a.event({ state: "done" });
  await vi.advanceTimersByTimeAsync(300);
  expect(ipc.notice).toHaveBeenLastCalledWith(1, { lines: ["A", fixture.labels.done, fixture.message.latest] }, toastContext);
  ws.select(1);
  expect(ws.notices.unread).toBe(5);
  ws.focused = true;
  ws.seen();
  expect(ws.notices.list.filter(n => n.unread).map(n => n.tab)).toEqual([2]);
  await tick();
  expect(ipc.notice).toHaveBeenLastCalledWith(1, null, toastContext);
  ws.focused = false;
  a.event({ state: "error" });
  await vi.advanceTimersByTimeAsync(300);
  expect(ipc.notice).toHaveBeenLastCalledWith(1, { lines: ["A", fixture.labels.error] }, toastContext);
});

test("reading all keeps pending states, pending messages, live waits and unrelated output", async () => {
  vi.useFakeTimers();
  const ws = new Workspace();
  const wait = terminal(ws), result = terminal(ws), pending = terminal(ws), output = terminal(ws);
  wait.event({ state: "blocked", msg: fixture.message.approval });
  done(result, fixture.message.result);
  pending.event({ notice: { title: fixture.message.progress, text: fixture.message.previous } });
  pending.event({ state: "error" });
  output.outputUnread = true;
  output.event({ notice: { title: fixture.message.progress, text: fixture.message.after } });
  output.event({ notice: { text: fixture.message.unsettled } });
  ws.openNotices();
  await tick();
  expect(ws.notices.unread).toBe(4);
  ws.readAllNotices();
  expect(ws.notices.unread).toBe(0);
  expect(ws.notices.list).toHaveLength(4);
  await tick();
  expect(ipc.keepNotices).toHaveBeenLastCalledWith(0, ws.notices.list, 0);
  expect(windowsCalls().slice(-4)).toEqual([[1, null], [2, null], [3, null], [4, null]]);
  expect(ws.sessions.tabs.map(t => t.unread)).toEqual([false, false, true, true]);
  expect(ws.nextAttention?.id).toBe(wait.key.id);
  wait.event({ state: "working" });
  expect(ws.nextAttention?.id).toBe(pending.key.id);
  await vi.advanceTimersByTimeAsync(300);
  expect(ws.notices.list.filter(n => n.unread)).toMatchObject([{ text: fixture.message.unsettled }, { label: fixture.labels.error }]);
  expect(windowsCalls().slice(-2)).toEqual([[3, { lines: ["A", fixture.labels.error] }], [4, { lines: ["A", fixture.message.unsettled] }]]);
  ws.readAllNotices();
  expect(output.unread).toBe(true);
  expect(ws.nextAttention).toBeUndefined();
});

test.each([true, false])("bulk read stays available after eviction, other messages in view=%s", async focused => {
  const ws = new Workspace();
  const a = terminal(ws), b = terminal(ws);
  done(a, fixture.message.result);
  ws.focused = focused;
  for (let i = 0; i < 200; i++) b.event({ notice: { title: fixture.message.intermediate, text: String(i) } });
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
  expect(windowsCalls().filter(([, toast]) => !toast)).toEqual(focused ? [[1, null]] : [[1, null], [2, null]]);
});

test("reading all during generation retains the summary without replaying the result", async () => {
  const ws = new Workspace();
  const tab = terminal(ws);
  ws.settings.ai = ai;
  vi.spyOn(ipc, "writeNotice").mockResolvedValue(fixture.ai.summary);
  done(tab, fixture.message.result);
  ws.readAllNotices();
  await tick();
  expect(ws.notices.list).toMatchObject([{ generated: fixture.ai.summary, unread: false }]);
  expect(ipc.notice).not.toHaveBeenCalled();
});

test("only the newest 200 entries survive a burst and follow the first save even if it fails", async () => {
  vi.useFakeTimers();
  const ws = new Workspace();
  let reject!: () => void;
  const keep = vi.mocked(ipc.keepNotices);
  keep.mockReturnValueOnce(new Promise((_, fail) => reject = () => fail(fixture.history.snapshotLost)));
  const tab = terminal(ws);
  ws.settings.enabled = false;
  for (let i = 1; i <= 201; i++) tab.event({ notice: { text: String(i) } });
  vi.advanceTimersByTime(300);
  expect(keep).toHaveBeenCalledExactlyOnceWith(0, [expect.objectContaining({ text: "1", unread: true })], 0);
  expect(ws.notices.unread).toBe(200);
  expect(ws.notices.list.map(n => n.id)).toEqual(Array.from({ length: 200 }, (_, i) => 201 - i));
  ws.focused = true;
  ws.seen();
  reject();
  await tick();
  expect(keep).toHaveBeenCalledTimes(2);
  expect(keep).toHaveBeenLastCalledWith(0, ws.notices.list, 0);
  expect(ws.notices.unread).toBe(0);
  expect(ws.messages).toEqual([]);
});

test("reload restores unread tabs before seeing the active one and reserves closed ids", async () => {
  vi.useFakeTimers();
  const ws = new Workspace();
  const layout = initial();
  layout.active = 1;
  const notices = [1, 47, 2].map((tab, i) => ({
    id: 9 - i, name: "A", tab, text: fixture.message.previous, label: "", time: 1, unread: tab !== 47, state: false,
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
    expect(ipc.keepNotices).toHaveBeenCalledExactlyOnceWith(7, ws.notices.list, 0);
    expect(ws.repeat()).toBe(48);
    ws.focused = false;
    ws.sessions.get(2)!.event({ state: "done" });
    vi.advanceTimersByTime(300);
    expect(ws.notices.list[0]?.id).toBe(10);
    expect(ipc.notice).toHaveBeenLastCalledWith(2, { lines: ["WSL", fixture.labels.done] }, toastContext);
    expect(ws.notices.list.at(-1)).toMatchObject({ tab: 2, unread: true, text: fixture.message.previous });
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
  const notices = [fixture.labels.done, fixture.labels.signIn, fixture.labels.error, fixture.labels.done, fixture.labels.done, fixture.labels.question].map((label, i) => ({
    tab: i + 1, generation: 5, id: i + 1, name: "WSL", label, status: statuses[i],
    text: fixture.message.previous, time: 1, unread: true, state: true,
  })).reverse();
  for (const tab of [2, 3, 4]) notices.unshift({ ...notices[0]!, tab, id: 6 + tab, status: undefined, state: false, label: fixture.message.after });
  vi.spyOn(ipc, "desktop").mockResolvedValue({
    language: ws.language, settings: ws.settings, layout, notices, update: null, retained: { tab: 0, group: 0 },
  });
  const toastOwners = reports.slice(0, 3).map((status, i) => ({
    id: i + 1, generation: 5, status, entry: i + 1,
  }));
  vi.spyOn(ipc, "attach").mockResolvedValue({ epoch: 7, sessions, toastOwners });
  vi.spyOn(ipc, "poll").mockReturnValue(new Promise(() => {}));
  ws.focused = true;
  try {
    await ws.attach();
    expect(ws.sessions.tabs.map(t => t.unread)).toEqual([false, true, true, true, false, false]);
    expect(ws.notices.unread).toBe(8);
    expect(ws.nextAttention?.id).toBe(2);
    for (const id of [2, 3, 4]) ws.sessions.get(id)!.event({ notice: { title: fixture.history.additionTitle, text: fixture.history.additionBody } });
    await tick();
    expect(windowsCalls()).toEqual([[1, null]]);
    expect(ws.notices.cards).toMatchObject([{ entry: { tab: 4, name: "WSL", label: fixture.history.additionTitle }, text: fixture.history.additionBody }]);
    ws.sessions.get(2)!.event({ state: "working" });
    expect(ipc.notice).toHaveBeenLastCalledWith(2, null, toastContext);
    expect(ws.nextAttention?.id).toBe(3);
    ws.attention();
    expect(ws.nextAttention?.id).toBe(4);
    ws.attention();
    expect(ws.nextAttention).toBeUndefined();
  } finally { ws.stop(); }
});

test.each([
  { status: "done", foreground: "question", current: "done", withdraw: true },
  { status: "message", foreground: "done", current: "done", withdraw: false },
  { status: "done", foreground: "question", current: "working", withdraw: true },
  { status: undefined, foreground: "done", current: "done", withdraw: false },
  { status: "done", foreground: "question", current: "done", withdraw: true, read: true },
  { status: "done", foreground: "question", current: "done", withdraw: true, oldGeneration: true },
] as const)("reconnect follows the Windows owner ($status, $foreground, $current, $read, $oldGeneration)", async ({
  status, foreground, current, withdraw, read, oldGeneration,
}) => {
  vi.useFakeTimers();
  const ws = new Workspace();
  const layout = initial();
  layout.active = 1;
  const key = { id: 2, generation: 5 };
  const done = {
    id: foreground === "done" ? 2 : 1, name: "A", tab: key.id, generation: key.generation, label: "", time: 1,
    text: fixture.message.previous, unread: !read, state: true, status: "done" as const,
  };
  const message = {
    ...done, id: foreground === "done" ? 1 : 2, status: undefined, state: false,
    heading: foreground === "question" ? "question" as const : undefined,
  };
  const notices = foreground === "done" ? [done, message] : [message, done];
  const native = {
    epoch: 7,
    sessions: [{ key, shell: "wsl" as const, state: current, modes: "", exited: false }],
    toastOwners: status === undefined ? [] : [{
      id: key.id, generation: oldGeneration ? key.generation - 1 : key.generation,
      status: status === "done" ? status : undefined, entry: status === "done" ? done.id : message.id,
    }],
  };
  vi.spyOn(ipc, "attach").mockResolvedValue(native);
  vi.spyOn(ipc, "desktop").mockResolvedValue({
    language: ws.language, settings: ws.settings, layout, notices, update: null, retained: { tab: 0, group: 0 },
  });
  vi.spyOn(ipc, "poll").mockReturnValue(new Promise(() => {}));
  ws.focused = true;
  try {
    await ws.attach();
    expect(windowsCalls()).toEqual(current === "working" || read || oldGeneration ? [[key.id, null]] : []);
    expect(ws.notices.cards).toEqual([]);
    expect(ws.notices.list).toEqual(notices);
    expect(ipc.keepNotices).not.toHaveBeenCalled();
    ws.sessions.get(key.id)!.event({ state: "working" });
    await tick();
    expect(windowsCalls()).toEqual(withdraw ? [[key.id, null]] : []);
    if (status === "message") {
      ws.select(key.id);
      expect(windowsCalls()).toEqual([[key.id, null]]);
    }
  } finally { ws.stop(); }
});

test.each(["auth", "question"] as const)("reloading with a %s wait checks the kind of a Windows question", async kind => {
  vi.useFakeTimers();
  const ws = new Workspace();
  const key = { id: 2, generation: 5 };
  const row = {
    id: 1, name: "A", tab: key.id, generation: key.generation, label: "", time: 1, text: samples.other,
    unread: true, state: true, status: "blocked" as const, kind: "question" as const,
  };
  vi.spyOn(ipc, "attach").mockResolvedValue({
    epoch: 7, sessions: [{ key, shell: "wsl", state: "blocked", kind, modes: "", exited: false }],
    toastOwners: [{ ...key, entry: row.id, status: "blocked" }],
  });
  vi.spyOn(ipc, "desktop").mockResolvedValue({
    language: ws.language, settings: ws.settings, layout: null, notices: [row], update: null, retained: { tab: 0, group: 0 },
  });
  vi.spyOn(ipc, "poll").mockReturnValue(new Promise(() => {}));
  try {
    await ws.attach();
    expect(windowsCalls()).toEqual(kind === "auth" ? [[key.id, null]] : []);
    expect(ws.notices.unread).toBe(1);
  } finally { ws.stop(); }
});

test.each([false, true])("a Windows owner with missing history survives until the state changes (%s)", async evicted => {
  vi.useFakeTimers();
  const ws = new Workspace();
  const layout = initial();
  layout.active = 1;
  const key = { id: 2, generation: 5 };
  const toastOwners: ToastOwner[] = [{ ...key, status: "done", entry: evicted ? 1 : 205 }];
  const notices = Array.from({ length: evicted ? 200 : 1 }, (_, i) => ({
    id: evicted ? 201 - i : 2, name: "A", tab: key.id, label: "", time: 1,
    text: fixture.message.previous, unread: true, state: false,
  }));
  const pendingQuestions = evicted ? [] : [{
    sequence: 1, id: "1", tab: key.id + 1, generation: key.generation, name: "B", time: 2, text: samples.body,
  }];
  vi.spyOn(ipc, "desktop").mockResolvedValue({
    language: ws.language, settings: ws.settings, layout, notices, pendingQuestions,
    update: null, retained: { tab: 0, group: 0 },
  });
  vi.spyOn(ipc, "attach").mockResolvedValue({
    epoch: 7, sessions: [{ key, shell: "wsl", state: "done", modes: "", exited: false }], toastOwners,
  });
  vi.spyOn(ipc, "poll").mockReturnValue(new Promise(() => {}));
  try {
    await ws.attach();
    expect(ipc.notice).not.toHaveBeenCalled();
    expect(ipc.keepNotices).toHaveBeenCalledTimes(pendingQuestions.length);
    if (!evicted) expect(ws.notices.list[0]).toMatchObject({ id: 206, request: pendingQuestions[0]?.id });
    const restored = ws.sessions.get(key.id)!;
    expect(restored.stateNotice).toBeUndefined();
    restored.event({ state: "working" });
    expect(ipc.notice).toHaveBeenCalledExactlyOnceWith(key.id, null, { epoch: 7 });
    await tick();
    restored.event({ notice: { text: samples.question } });
    await vi.advanceTimersByTimeAsync(300);
    const lastId = evicted ? 202 : 207;
    expect(ws.notices.list[0]?.id).toBe(lastId);
    expect(ipc.keepNotices).toHaveBeenCalledTimes(pendingQuestions.length + 1);
    expect(ipc.keepNotices).toHaveBeenLastCalledWith(7, ws.notices.list, pendingQuestions.length);
    expect(ipc.notice).toHaveBeenLastCalledWith(key.id, expect.objectContaining({
      lines: expect.arrayContaining([samples.body]),
    }), { epoch: 7, owner: { generation: key.generation, entry: lastId } });
  } finally { ws.stop(); }
});

test.each([
  "read", "unread", "missing", "generation", "tab", "entry", "state", "request",
] as const)("reattachment checks the history row of a Windows message (%s)", async condition => {
  vi.useFakeTimers();
  const ws = new Workspace();
  const layout = initial();
  layout.active = 1;
  const key = { id: 2, generation: 5 };
  const accepted = { ...key, entry: 10 };
  const row = {
    id: condition === "entry" ? accepted.entry - 1 : accepted.entry,
    tab: condition === "tab" ? key.id + 1 : key.id,
    generation: condition === "generation" ? key.generation - 1 : key.generation,
    state: condition === "state", status: condition === "state" ? "done" as const : undefined,
    request: condition === "request" ? "1" : undefined,
    name: "A", label: "", time: 1, text: samples.other, unread: condition === "unread",
  };
  vi.spyOn(ipc, "attach").mockResolvedValue({
    epoch: 7, sessions: [{ key, shell: "wsl", state: "done", modes: "", exited: false }], toastOwners: [accepted],
  });
  vi.spyOn(ipc, "desktop").mockResolvedValue({
    language: ws.language, settings: ws.settings, layout, notices: condition === "missing" ? [] : [row],
    update: null, retained: { tab: 0, group: 0 },
    pendingQuestions: condition === "missing" ? [{
      sequence: 1, id: "1", tab: key.id + 1, generation: key.generation, name: "B", time: 2, text: samples.body,
    }] : [],
  });
  vi.spyOn(ipc, "poll").mockReturnValue(new Promise(() => {}));
  ws.focused = true;
  try {
    await ws.attach();
    const expected = condition === "read" ? [[key.id, null]] : [];
    expect(windowsCalls()).toEqual(expected);
    ws.sessions.get(key.id)!.event({ state: "working" });
    await tick();
    expect(windowsCalls()).toEqual(expected);
    if (condition === "missing") {
      expect(ws.notices.list[0]).toMatchObject({ id: accepted.entry + 1, request: "1" });
      expect(ipc.keepNotices).toHaveBeenCalledExactlyOnceWith(7, ws.notices.list, 1);
    }
  } finally { ws.stop(); }
});

test("the bell counts unread entries and the list shows plain text, local times and closed tabs", async () => {
  vi.useFakeTimers();
  vi.setSystemTime(new Date(2026, 0, 1, 23, 59));
  const ws = new Workspace();
  const list = () => render(Notices, { props: { ws } }).body;
  const sidebar = () => render(TabStrip, { props: { ws } }).body;
  expect(list()).toContain(fixture.history.empty);
  expect(sidebar()).toContain(fixture.history.bellLabel);
  const tab = terminal(ws, fixture.history.originalName);
  const entry = ws.active!;
  tab.event({ notice: { text: "<img>" } });
  vi.advanceTimersByTime(300);
  vi.setSystemTime(new Date(2026, 0, 2, 8, 5));
  tab.event({ notice: { title: fixture.message.reportTitle, text: fixture.history.today } });
  entry.name = fixture.history.changedName;
  ws.openNotices();
  const html = list();
  expect(html).toContain(fixture.history.changedName);
  expect(html).toContain(fixture.history.unreadLabel);
  expect(html).toContain(fixture.history.localTime);
  expect(html).toContain(fixture.history.olderTime);
  expect(html).toContain("&lt;img");
  expect(html.indexOf(fixture.history.today)).toBeLessThan(html.indexOf("&lt;img"));
  expect(sidebar()).toContain(fixture.history.bellUnreadLabel);
  tab.exit(0);
  await ws.close(entry);
  expect(ws.notices.unread).toBe(0);
  expect(list()).toContain(fixture.labels.closedTab);
  expect(list()).toContain(fixture.history.originalName);
  expect(list()).not.toContain(fixture.history.openTab);
  expect(sidebar()).not.toMatch(new RegExp(fixture.history.unavailableSidebarActions));
});

test("the exposed history follows the read state of the selected tab", () => {
  vi.useFakeTimers();
  vi.stubGlobal("window", {});
  const ws = new Workspace();
  const tab = terminal(ws);
  expose(ws);
  tab.event({ notice: { text: fixture.message.review } });
  vi.advanceTimersByTime(300);
  expect(window.__tavluk?.notices).toEqual([{ id: 1, tab: 1, label: "", text: fixture.message.review, unread: true }]);
  ws.openNotices();
  ws.focused = true;
  window.__tavluk!.select(1);
  expect(window.__tavluk?.notices[0]?.unread).toBe(false);
});

test("the bell selects the same renamed, moved list after a layout reload without starting a process", async () => {
  const ws = new Workspace();
  ws.openNotices();
  const list = ws.active!;
  expect(list).toMatchObject({ kind: "notices", name: fixture.labels.defaultTab, shell: "powershell", directory: "~" });
  rename(list, fixture.history.customTabName);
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
  wait.event({ state: "blocked", msg: fixture.message.approval });
  first.event({ state: "error", msg: fixture.message.failure });
  second.event({ state: "error", msg: fixture.message.failure });
  done(result, fixture.labels.done);
  const jump = () => { ws.attention(); return ws.active?.id; };
  expect([jump(), jump(), jump(), jump(), jump()]).toEqual([1, 2, 3, 4, 1]);
});

test("other tabs finish quietly while focused and still notify while away", async () => {
  const ws = new Workspace();
  const tab = terminal(ws);
  ws.openNotices();
  ws.focused = true;
  done(tab, fixture.message.foreground);
  expect(ws.notices.unread).toBe(1);
  expect(ipc.notice).not.toHaveBeenCalled();
  ws.focused = false;
  done(tab, fixture.message.background);
  await tick();
  expect(ipc.notice).toHaveBeenCalledExactlyOnceWith(1, { lines: ["A", fixture.labels.done, fixture.message.background] }, toastContext);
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
  tab.event({ notice: { text: fixture.ai.resultMarkdown } });
  ws.focused = false;
  await vi.advanceTimersByTimeAsync(300);
  expect(ws.notices.list).toMatchObject([{ label: fixture.labels.done, text: fixture.message.result, unread: true }]);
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
  done(tab, fixture.message.result);
  ws.focused = !focused;
  finish(fixture.ai.summary);
  await tick();
  ws.focused = false;
  await tick();
  expect(write).toHaveBeenCalledExactlyOnceWith(fixture.message.result);
  expect(ws.notices.list).toMatchObject([{ generated: fixture.ai.summary, text: fixture.message.result, unread: true }]);
  expect(ipc.notice).not.toHaveBeenCalled();
});

test.each([[true, true], [true, false], [false, true], [false, false]])(
  "a watched completion stays quiet (message first=%s, blur between reports=%s)", async (first, between) => {
  vi.useFakeTimers();
  const ws = new Workspace();
  const tab = terminal(ws);
  ws.focused = true;
  const message = { notice: { text: fixture.message.reply } };
  tab.event(first ? message : { state: "done" });
  vi.advanceTimersByTime(299);
  if (between) ws.focused = false;
  tab.event(first ? { state: "done" } : message);
  ws.focused = false;
  await vi.advanceTimersByTimeAsync(300);
  expect(ws.notices.list).toMatchObject([{ text: fixture.message.reply, unread: false, label: fixture.labels.done }]);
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
  tab.event({ notice: { text: fixture.message.addendum } });
  await vi.advanceTimersByTimeAsync(300);
  expect(ws.notices.list).toMatchObject([{ text: fixture.message.addendum, unread: true, state: false }]);
  expect(ipc.notice).toHaveBeenCalledExactlyOnceWith(1, { lines: ["A", fixture.message.addendum] }, toastContext);
});

test.each(states)("a read message cannot replace a new %s report's own text", async (state, label) => {
  vi.useFakeTimers();
  const ws = new Workspace();
  const tab = terminal(ws);
  ws.focused = true;
  tab.event({ notice: { text: fixture.history.alreadyRead } });
  ws.focused = false;
  tab.event({ state, msg: fixture.message.newContent });
  await vi.advanceTimersByTimeAsync(300);
  expect(ws.notices.list).toMatchObject([{ label, text: fixture.message.newContent, unread: true }, { text: fixture.history.alreadyRead, unread: false }]);
  expect(ipc.notice).toHaveBeenCalledExactlyOnceWith(1, { lines: ["A", label, fixture.message.newContent] }, toastContext);
});

test.each(states)("an unread message cannot replace %s details or be sent for generation", async (state, label) => {
  vi.useFakeTimers();
  const ws = new Workspace();
  const tab = terminal(ws);
  ws.settings.ai = ai;
  const write = vi.spyOn(ipc, "writeNotice").mockResolvedValue(null);
  tab.event({ state: "working" });
  tab.event({ notice: { text: fixture.message.unrelated } });
  tab.event({ state, msg: fixture.message.detail });
  await vi.advanceTimersByTimeAsync(300);
  expect(write).not.toHaveBeenCalled();
  expect(ws.notices.list).toMatchObject([
    { label, text: fixture.message.detail, state: true }, { text: fixture.message.unrelated, state: false },
  ]);
});

test("a read message cannot replace a later Stop answer sent for generation", async () => {
  vi.useFakeTimers();
  const ws = new Workspace();
  const tab = terminal(ws);
  ws.settings.ai = ai;
  const write = vi.spyOn(ipc, "writeNotice").mockResolvedValue(fixture.ai.summary);
  ws.focused = true;
  tab.event({ notice: { text: fixture.history.alreadyRead } });
  ws.focused = false;
  tab.event({ notice: { text: fixture.message.reply, answer: true } });
  tab.event({ state: "done" });
  await vi.advanceTimersByTimeAsync(300);
  expect(write).toHaveBeenCalledExactlyOnceWith(fixture.message.reply);
  expect(ws.notices.list).toMatchObject([{ generated: fixture.ai.summary, unread: true }, { text: fixture.history.alreadyRead, unread: false }]);
  expect(ipc.notice).toHaveBeenCalledExactlyOnceWith(1, { lines: ["A", fixture.labels.generated, fixture.ai.summary] }, toastContext);
});

test("a completion suppressed at dispatch leaves the previous message until seen", async () => {
  const ws = new Workspace();
  const tab = terminal(ws);
  ws.openNotices();
  let release!: () => void;
  vi.mocked(ipc.notice).mockReturnValueOnce(new Promise(resolve => release = resolve));
  tab.event({ notice: { title: fixture.message.previous, text: fixture.message.prepare } });
  done(tab, fixture.message.result);
  ws.focused = true;
  release();
  await tick();
  ws.focused = false;
  expect(windowsCalls()).toEqual([[1, { lines: ["A", fixture.message.previous, fixture.message.prepare] }]]);
  expect(ws.notices.unread).toBe(2);
  ws.focused = true;
  ws.select(tab.key.id);
  expect(ipc.notice).toHaveBeenLastCalledWith(1, null, toastContext);
});

test.each([
  { failed: false, workingBeforeResult: false },
  { failed: false, workingBeforeResult: true },
  { failed: true, workingBeforeResult: false },
])("a completion that does not reach Windows preserves an earlier message ($failed, $workingBeforeResult)",
  async ({ failed, workingBeforeResult }) => {
    vi.useFakeTimers();
    const ws = new Workspace();
    const tab = terminal(ws);
    const native = vi.mocked(ipc.notice);
    ws.openNotices();
    tab.event({ notice: { title: fixture.message.previous, text: fixture.message.prepare } });
    await vi.advanceTimersByTimeAsync(0);
    let finish!: () => void;
    native.mockReturnValueOnce(new Promise((resolve, reject) => finish = () =>
      failed ? reject(new Error(samples.other)) : resolve("foreground")));
    done(tab, fixture.message.result);
    expect(native).toHaveBeenCalledTimes(2);
    if (workingBeforeResult) tab.event({ state: "working" });
    ws.focused = !failed;
    finish();
    await vi.advanceTimersByTimeAsync(0);
    if (!workingBeforeResult) tab.event({ state: "working" });
    await vi.advanceTimersByTimeAsync(0);
    expect(native).toHaveBeenCalledTimes(2);
    expect(ws.notices.list).toContainEqual(expect.objectContaining({ text: fixture.message.prepare, unread: true }));
    ws.focused = true;
    ws.select(tab.key.id);
    expect(native).toHaveBeenCalledTimes(3);
    expect(native).toHaveBeenLastCalledWith(tab.key.id, null, toastContext);
  },
);

test.each([true, false])("withdrawing all notifications still clears a message behind a cancelled state (%s)", async read => {
  vi.useFakeTimers();
  const ws = new Workspace();
  const tab = terminal(ws);
  const native = vi.mocked(ipc.notice);
  tab.event({ notice: { title: fixture.message.previous, text: fixture.message.prepare } });
  await vi.advanceTimersByTimeAsync(0);
  let finish!: (route: "foreground") => void;
  native.mockReturnValueOnce(new Promise(resolve => finish = resolve));
  done(tab, fixture.message.result);
  tab.event({ state: "working" });
  if (read) ws.readAllNotices();
  else ws.settingsSaved({ ...ws.settings, enabled: false });
  expect(native).toHaveBeenCalledTimes(2);
  finish("foreground");
  await vi.advanceTimersByTimeAsync(0);
  expect(native).toHaveBeenCalledTimes(3);
  expect(native).toHaveBeenLastCalledWith(tab.key.id, null, toastContext);
});

test("an obsolete state banner still clears if its queued replacement is suppressed", async () => {
  const ws = new Workspace();
  const tab = terminal(ws);
  ws.openNotices();
  let release!: () => void;
  vi.mocked(ipc.notice).mockReturnValueOnce(new Promise(resolve => release = resolve));
  tab.event({ state: "error", msg: fixture.message.failure });
  done(tab, fixture.message.result);
  ws.focused = true;
  release();
  await tick();
  expect(windowsCalls()).toEqual([[1, { lines: ["A", fixture.labels.error, fixture.message.failure] }], [1, null]]);
});

test("a queued request which resolves before dispatch cannot replace the current tab banner", async () => {
  const ws = new Workspace();
  const tab = terminal(ws);
  let release!: () => void;
  vi.mocked(ipc.notice).mockReturnValueOnce(new Promise(resolve => release = resolve));
  done(tab, fixture.message.result);
  tab.event({ state: "blocked", msg: fixture.labels.question });
  tab.event({ state: "working" });
  release();
  await tick();
  expect(windowsCalls()).toEqual([[1, { lines: ["A", fixture.labels.done, fixture.message.result] }], [1, null]]);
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
  expect(ws.notices.list).toMatchObject([{ label: fixture.labels.error, unread: false }]);
  expect(ipc.notice).not.toHaveBeenCalled();
  tab.event({ state: "blocked", msg: fixture.message.approval });
  expect(ipc.notice).not.toHaveBeenCalled();
  expect(ws.notices.cards).toMatchObject([{ entry: { tab: 1, label: fixture.labels.permission }, text: fixture.message.approval }]);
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
  visit(fixture.message.standalone);
  await vi.advanceTimersByTimeAsync(300);
  expect(ws.notices.list).toMatchObject([{ text: fixture.message.standalone, unread: false }]);
  expect(ipc.notice).not.toHaveBeenCalled();
  visit(fixture.message.review);
  tab.event({ state: "blocked" });
  expect(ws.notices.list[0]).toMatchObject({ text: fixture.message.review, unread: true });
  expect(ipc.notice).not.toHaveBeenCalled();
  expect(ws.notices.cards).toMatchObject([{ entry: { tab: 1, label: fixture.labels.permission }, text: fixture.message.review }]);
});

test.each(["blocked", "error"] as const)("%s owns its banner until seen, even after unrelated messages", async state => {
  vi.useFakeTimers();
  const ws = new Workspace();
  const a = terminal(ws), b = terminal(ws, "B");
  ws.openNotices();
  ws.focused = true;
  a.event({ state, msg: fixture.message.review });
  const message = { notice: { title: fixture.message.reportTitle, text: fixture.message.unrelated } };
  a.event(message);
  b.event(message);
  a.event({ notice: { text: fixture.message.addendum } });
  await vi.advanceTimersByTimeAsync(300);
  expect(ipc.notice).not.toHaveBeenCalled();
  expect(ws.notices.cards).toMatchObject([
    { entry: { tab: 1, label: state === "blocked" ? fixture.labels.permission : fixture.labels.error }, text: fixture.message.review },
    { entry: { tab: 2, label: fixture.message.reportTitle }, text: fixture.message.unrelated },
  ]);
  expect(ws.notices.list.map(n => n.text)).toEqual([fixture.message.addendum, fixture.message.unrelated, fixture.message.unrelated, fixture.message.review]);
  ws.select(a.key.id);
  ws.openNotices();
  await tick();
  expect(ws.notices.cards.map(c => c.entry.tab)).toEqual([2]);
  a.event(message);
  expect(ws.notices.cards[0]).toMatchObject({ entry: { tab: 1, label: fixture.message.reportTitle }, text: fixture.message.unrelated });
  a.event({ state: "working" });
  await tick();
  expect(ipc.notice).not.toHaveBeenCalled();
  expect(ws.notices.cards.map(c => c.entry.tab)).toEqual([1, 2]);
});

test.each(states)("%s withdraws on departure and leaves the unread record", async (state, label) => {
  const ws = new Workspace();
  const tab = terminal(ws);
  ws.openNotices();
  tab.event({ state, msg: fixture.message.content });
  if (state === "blocked") tab.exit(0);
  else tab.event({ state: "working" });
  await tick();
  expect(windowsCalls()).toEqual([[1, { lines: ["A", label, fixture.message.content] }], [1, null]]);
  expect(ws.notices.list).toMatchObject([{ label, unread: true }]);
  expect(ws.nextAttention).toBeUndefined();
});

test("a newer message takes the banner from a completion, even when its summary arrives later", async () => {
  const ws = new Workspace();
  const tab = terminal(ws);
  ws.settings.ai = ai;
  vi.spyOn(ipc, "writeNotice").mockResolvedValue(fixture.ai.summary);
  done(tab, fixture.message.result);
  tab.event({ notice: { title: fixture.message.reportTitle, text: fixture.message.unrelated } });
  await tick();
  tab.event({ state: "working" });
  await tick();
  expect(ipc.notice).toHaveBeenCalledExactlyOnceWith(1, { lines: ["A", fixture.message.reportTitle, fixture.message.unrelated] }, toastContext);
  expect(ws.notices.list).toMatchObject([{ text: fixture.message.unrelated, unread: true }, { text: fixture.message.result, generated: fixture.ai.summary, unread: true }]);
});

test("resuming work invalidates a late completion even before a new wait is paired", async () => {
  vi.useFakeTimers();
  const ws = new Workspace();
  const tab = terminal(ws);
  ws.settings.ai = ai;
  vi.spyOn(ipc, "writeNotice").mockResolvedValue(fixture.ai.previousResult);
  done(tab, fixture.message.result);
  tab.event({ state: "working" });
  tab.event({ state: "blocked" });
  await tick();
  expect(ws.notices.list[0]?.generated).toBe(fixture.ai.previousResult);
  expect(ipc.notice).not.toHaveBeenCalled();
  await vi.advanceTimersByTimeAsync(300);
  expect(ipc.notice).toHaveBeenCalledExactlyOnceWith(1, { lines: ["A", fixture.labels.permission] }, toastContext);
});

test("the live list follows current waits even when all history is read", () => {
  const ws = new Workspace();
  const tab = terminal(ws, fixture.message.work);
  ws.openNotices();
  tab.event({ state: "blocked", kind: "question", msg: fixture.message.inputRequested });
  const list = () => render(Notices, { props: { ws } }).body;
  expect(list()).toContain(fixture.labels.unreadOnly);
  expect(list()).toContain(fixture.labels.markAllRead);
  expect(list()).toContain(fixture.history.openTab);
  ws.readAllNotices();
  tab.event({ state: "blocked", kind: "auth" });
  expect(list()).toContain(fixture.labels.signIn);
  expect(list()).toContain(fixture.labels.question);
  expect(ws.notices.unread).toBe(0);
  tab.event({ state: "working" });
  expect(list()).not.toContain(fixture.labels.signIn);
  expect(list()).toContain(fixture.labels.question);
});
