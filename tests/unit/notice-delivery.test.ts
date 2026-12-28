import { afterEach, beforeEach, expect, test, vi } from "vitest";
import { ipc } from "../../src/lib/ipc";
import { initial } from "../../src/lib/model";
import { NoticeSound } from "../../src/lib/notice-sound";
import { Workspace } from "../../src/lib/workspace.svelte";
import samples from "../fixtures/async-notices.json";

let ws: Workspace;

beforeEach(() => {
  vi.useFakeTimers();
  vi.stubGlobal("document", { getElementById: () => null, querySelector: () => null });
  vi.spyOn(ipc, "letters").mockResolvedValue({ on: false, list: [] });
  vi.spyOn(ipc, "keepNotices").mockResolvedValue();
  vi.spyOn(ipc, "notice").mockResolvedValue();
  ws = new Workspace();
});

afterEach(() => {
  ws.stop();
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
  vi.useRealTimers();
});

function tab() {
  return ws.sessions.get(ws.repeat()!)!;
}

const message = { notice: { title: samples.displayed, text: samples.other } };
const standalone = { notice: { text: samples.question } };
const question = { state: "blocked", kind: "question", msg: samples.body } as const;
const settle = () => vi.advanceTimersByTimeAsync(0);
const removals = () => vi.mocked(ipc.notice).mock.calls.flatMap(([id, value, context]) =>
  value ? [] : [[id, context.group ?? "tabs"]]);

function delayWindows() {
  let release!: (route?: "foreground" | "failed") => void;
  vi.mocked(ipc.notice).mockReturnValueOnce(new Promise(resolve => release = resolve));
  return release;
}

test.each(["enabled", "muted", "reviewed", "resolved", "disabled"] as const)(
  "refocusing the selected tab with an unsent blocking question (%s)", async mode => {
    const from = tab();
    const play = vi.spyOn(NoticeSound.prototype, "play").mockImplementation(() => {});
    ws.settings.sounds.question = mode !== "muted";
    const release = delayWindows();
    from.event(message);
    from.event(question);
    expect(ipc.notice).toHaveBeenCalledTimes(1);
    if (mode === "resolved") from.event({ state: "working" });
    if (mode === "disabled") ws.settingsSaved({ ...ws.settings, enabled: false });
    ws.focused = true;
    ws.seen(mode === "reviewed");
    const show = mode === "enabled" || mode === "muted";
    expect(ws.notices.cards.map(card => card.kind)).toEqual(show ? ["question"] : []);
    expect(ws.notices.list[0]).toMatchObject({ text: samples.body, unread: mode !== "reviewed" });
    ws.focused = false;
    release("foreground");
    await settle();
    ws.focused = true;
    ws.seen();
    expect(ws.notices.cards.map(card => card.kind)).toEqual(show ? ["question"] : []);
    expect(play.mock.calls.map(([kind]) => kind)).toEqual(mode === "enabled" ? ["question"] : []);
    expect(vi.mocked(ipc.notice).mock.calls.filter(([, value]) => value)).toHaveLength(1);
  },
);

test.each(["accepted", "sending", "foreground"])("a blocking question already handed to Windows (%s)", async mode => {
  const from = tab();
  const release = delayWindows();
  from.event(question);
  if (mode === "accepted") {
    release();
    await settle();
  }
  ws.focused = true;
  ws.seen();
  expect(ws.notices.cards).toEqual([]);
  if (mode !== "accepted") release(mode === "foreground" ? "foreground" : undefined);
  await settle();
  ws.seen();
  expect(ws.notices.cards.map(card => card.kind)).toEqual(mode === "foreground" ? ["question"] : []);
  expect(ws.notices.list).toMatchObject([{ text: samples.body, unread: true }]);
});

test.each([true, false].flatMap(selected => [100, 301].flatMap(delay =>
  [true, false].map(first => ({ selected, delay, first })))))(
  "a sign-in wait becomes a question (selected $selected, $delay ms, message first $first)",
  async ({ selected, delay, first }) => {
    const from = tab();
    if (!selected) tab();
    ws.focused = true;
    ws.settings.sounds.question = true;
    const play = vi.spyOn(NoticeSound.prototype, "play").mockImplementation(() => {});
    from.event({ state: "blocked", kind: "auth" });
    await vi.advanceTimersByTimeAsync(delay);
    const report = { state: "blocked", kind: "question" } as const;
    from.event(first ? standalone : report);
    from.event(first ? report : standalone);
    from.event(report);
    await vi.advanceTimersByTimeAsync(300);
    ws.seen();
    expect(ws.notices.cards).toMatchObject([{ kind: "question", text: samples.body }]);
    expect(ws.notices.list[0]).toMatchObject({ kind: "question", text: samples.body, state: true, unread: true });
    expect(ws.notices.list).toHaveLength(!selected && delay === 301 ? 2 : 1);
    expect(play).toHaveBeenCalledOnce();
    expect(ipc.notice).not.toHaveBeenCalled();
  },
);

const overlap = (["blocked", "error"] as const).flatMap(state =>
  [true, false].map(first => ({ state, first })));
test.each(overlap)(
  "a standalone question and a $state alert reach separate slots (question first $first)",
  async ({ state, first }) => {
    const from = tab();
    const urgent = { state, msg: samples.other };
    from.event(first ? standalone : urgent);
    await vi.advanceTimersByTimeAsync(300);
    from.event(first ? urgent : standalone);
    await vi.advanceTimersByTimeAsync(300);
    from.event(message);
    await settle();
    const calls = vi.mocked(ipc.notice).mock.calls;
    expect(calls).toHaveLength(2);
    const row = ws.notices.questions[0]!;
    const wait = ws.notices.list.find(n => n.status === state)!;
    expect(calls[first ? 0 : 1]).toMatchObject([from.key.id,
      { lines: [row.name, ws.words.wait.question, samples.body] },
      { epoch: 0, owner: { entry: row.id, generation: from.key.generation } }]);
    expect(calls[first ? 1 : 0]?.[2].owner).toMatchObject({ status: state, entry: wait.id });
    from.event({ state: "working" });
    await settle();
    expect(calls.slice(2)).toMatchObject([[from.key.id, null, { group: "waits" }]]);
    expect(ws.notices.questions).toEqual([row]);
    ws.focused = true;
    ws.select(from.key.id);
    await settle();
    expect(calls.slice(3)).toEqual([[from.key.id, null, { epoch: 0 }]]);
    expect(ws.notices.list).toHaveLength(3);
    expect(ws.notices.unread).toBe(0);
  },
);

test.each(["accepted", "failed", "foreground"] as const)(
  "a resolved wait cannot suppress a later message during handoff (%s)", async route => {
    const from = tab();
    const release = delayWindows();
    from.event(question);
    from.event({ state: "working" });
    from.event(message);
    release(route === "accepted" ? undefined : route);
    await settle();
    const displays = vi.mocked(ipc.notice).mock.calls.filter(([, value]) => value);
    expect(displays.map(([, value]) => value!.lines.at(-1))).toEqual([samples.body, samples.other]);
    expect(removals()).toEqual(route === "accepted" ? [[from.key.id, "waits"]] : []);
    expect(ws.notices.cards).toEqual([]);
  },
);

test("a late foreground handoff cannot display a closed tab's question", async () => {
  const from = tab();
  const release = delayWindows();
  from.event(standalone);
  await vi.advanceTimersByTimeAsync(300);
  from.exit(0);
  await ws.close(ws.active!);
  ws.focused = true;
  release("foreground");
  await settle();
  expect(ws.notices.cards).toEqual([]);
  expect(ws.notices.questions).toMatchObject([{ tab: from.key.id, text: samples.body }]);
  expect(removals()).toEqual([[from.key.id, "tabs"]]);
});

test.each(["read", "disabled", "closed"])("both slots are withdrawn for one tab (%s)", async action => {
  const other = tab();
  const from = tab();
  other.event(message);
  from.event({ state: "error", msg: samples.other });
  from.event(standalone);
  await vi.advanceTimersByTimeAsync(300);
  if (action === "read") ws.readAllNotices();
  if (action === "disabled") ws.settingsSaved({ ...ws.settings, enabled: false });
  if (action === "closed") {
    from.exit(0);
    await ws.close(ws.active!);
  }
  await settle();
  const expected = [[from.key.id, "waits"], [from.key.id, "tabs"]];
  if (action !== "closed") expected.push([other.key.id, "tabs"]);
  expect(removals().sort()).toEqual(expected.sort());
  expect(ws.notices.list).toHaveLength(3);
  expect(ws.notices.questions).toHaveLength(action === "read" ? 0 : 1);
});

test.each(["waits", "tabs"] as const)("a failed display in %s leaves the other owner intact", async failed => {
  const from = tab();
  const native = vi.mocked(ipc.notice);
  native.mockImplementation(async (_, value, context) =>
    value && (context.group ?? "tabs") === failed ? "failed" : null);
  from.event({ state: "error", msg: samples.other });
  from.event(standalone);
  await vi.advanceTimersByTimeAsync(300);
  expect(native).toHaveBeenCalledTimes(2);
  expect(ws.messages).toEqual([ws.words.noticesFailed]);
  from.event({ state: "working" });
  await settle();
  expect(removals()).toEqual(failed === "tabs" ? [[from.key.id, "waits"]] : []);
  ws.readAllNotices();
  await settle();
  expect(removals()).toEqual([[from.key.id, failed === "tabs" ? "waits" : "tabs"]]);
  expect(ws.notices.list).toHaveLength(2);
});

test.each(["current", "stale", "read", "missing", "disabled"] as const)(
  "reconnecting restores the Windows owners independently (%s)", async mode => {
    const key = { id: 2, generation: 5 };
    const layout = initial();
    layout.active = 1;
    const wait = { ...key, entry: 10, status: "blocked" as const };
    const received = { ...key, entry: 11 };
    const common = { name: "A", tab: key.id, generation: key.generation, label: "", time: 1 };
    const notices = [
      { ...common, id: received.entry, state: false, heading: "question" as const,
        unread: mode !== "read", text: samples.body },
      { ...common, id: wait.entry, state: true, status: wait.status, unread: true, text: samples.other },
    ];
    vi.spyOn(ipc, "attach").mockResolvedValue({
      epoch: 7, sessions: [{ key, shell: "wsl", state: "blocked", modes: "", exited: false }],
      toastOwners: [{ ...wait, generation: mode === "stale" ? 4 : 5 }, received],
    });
    vi.spyOn(ipc, "desktop").mockResolvedValue({
      language: ws.language, settings: { ...ws.settings, enabled: mode !== "disabled" },
      layout, notices: mode === "missing" ? [] : notices, update: null, retained: { tab: 0, group: 0 },
    });
    vi.spyOn(ipc, "poll").mockReturnValue(new Promise(() => {}));
    await ws.attach();
    await settle();
    const expected = [];
    if (mode === "stale" || mode === "disabled") expected.push([key.id, "waits"]);
    if (mode === "read" || mode === "disabled") expected.push([key.id, "tabs"]);
    expect(removals()).toEqual(expected);
    expect(ws.notices.cards).toEqual([]);
    ws.sessions.get(key.id)!.event({ state: "working" });
    await settle();
    if (mode !== "stale" && mode !== "disabled") expected.push([key.id, "waits"]);
    expect(removals()).toEqual(expected);
    ws.readAllNotices();
    await settle();
    expect(removals().sort()).toEqual([[key.id, "tabs"], [key.id, "waits"]]);
    expect(vi.mocked(ipc.notice).mock.calls.every(([, value, context]) => !value && context.epoch === 7)).toBe(true);
  },
);
