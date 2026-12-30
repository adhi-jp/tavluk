import { afterEach, beforeEach, expect, test, vi } from "vitest";
import { render } from "svelte/server";
import ForegroundNotices from "../../src/components/ForegroundNotices.svelte";
import Notices from "../../src/components/Notices.svelte";
import { ipc } from "../../src/lib/ipc";
import { NoticeSound } from "../../src/lib/notice-sound";
import type { Tab } from "../../src/lib/sessions.svelte";
import { soundKinds } from "../../src/lib/settings";
import { Workspace } from "../../src/lib/workspace.svelte";
import samples from "../fixtures/async-notices.json";
import { deferred } from "./deferred";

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

const events = {
  question: { notice: { text: samples.question } },
  blocked: { state: "blocked", msg: samples.other },
  done: { state: "done", msg: samples.other },
  error: { state: "error", msg: samples.other },
  message: { notice: { title: samples.displayed, text: samples.other } },
} as const satisfies Record<typeof soundKinds[number], Parameters<Tab["event"]>[0]>;

function fakeOscillator() {
  return {
    type: "",
    frequency: { setValueAtTime: vi.fn(), exponentialRampToValueAtTime: vi.fn() },
    onended: null as (() => void) | null,
    connect: vi.fn(), disconnect: vi.fn(), start: vi.fn(), stop: vi.fn(),
  };
}

function fakeAudio(initialState = "running", resume = async () => {}) {
  const contexts: TestAudioContext[] = [];
  class TestAudioContext {
    state = initialState;
    currentTime = 10;
    destination = {};
    close = vi.fn().mockResolvedValue(undefined);
    resume = vi.fn(resume);
    createOscillator = vi.fn(fakeOscillator);
    createGain = vi.fn(() => ({
      gain: { setValueAtTime: vi.fn(), exponentialRampToValueAtTime: vi.fn(), linearRampToValueAtTime: vi.fn() },
      connect: vi.fn(), disconnect: vi.fn(),
    }));

    constructor() { contexts.push(this); }
  }
  vi.stubGlobal("AudioContext", TestAudioContext);
  return contexts;
}

test.each([
  ["question", "sine", 550, 710, 0.224],
  ["blocked", "triangle", 530, 380, 0.273],
  ["done", "sine", 470, 590, 0.224],
  ["error", "triangle", 370, 200, 0.273],
  ["message", "sine", 680, 660, 0.224],
] as const)("%s keeps its sweep and holds its peak before fading over a 350 ms tone", (kind, wave, from, to, peak) => {
  const contexts = fakeAudio();
  const sound = new NoticeSound();
  sound.unlock();
  sound.play(kind, 40);

  const [context] = contexts;
  const oscillator = context!.createOscillator.mock.results[0]!.value;
  const gain = context!.createGain.mock.results[0]!.value;
  expect(oscillator.type).toBe(wave);
  expect(oscillator.frequency.setValueAtTime).toHaveBeenCalledExactlyOnceWith(from, 10);
  expect(oscillator.frequency.exponentialRampToValueAtTime).toHaveBeenCalledExactlyOnceWith(to, 10.35);
  expect(gain.gain.setValueAtTime.mock.calls).toEqual([[0, 10], [expect.closeTo(peak, 6), 10.12]]);
  expect(gain.gain.linearRampToValueAtTime.mock.calls).toEqual([[expect.closeTo(peak, 6), 10.02], [0, 10.35]]);
  expect(gain.gain.exponentialRampToValueAtTime).not.toHaveBeenCalled();
  expect(oscillator.connect).toHaveBeenCalledExactlyOnceWith(gain);
  expect(gain.connect).toHaveBeenCalledExactlyOnceWith(context!.destination);
  expect(oscillator.start).toHaveBeenCalledExactlyOnceWith(10);
  expect(oscillator.stop).toHaveBeenCalledExactlyOnceWith(10.35);
  oscillator.onended?.();
  expect(oscillator.disconnect).toHaveBeenCalledTimes(1);
  expect(gain.disconnect).toHaveBeenCalledTimes(1);
  sound.stop();
});

test.each([
  ["message", 1, 0.0056], ["message", 65, 0.364], ["message", 100, 0.56], ["blocked", 100, 0.6825],
] as const)("%s at volume %s scales to peak %s", (kind, volume, peak) => {
  const contexts = fakeAudio();
  const sound = new NoticeSound();
  sound.unlock();
  const context = contexts[0]!;
  sound.play(kind, 0);
  expect(context.createOscillator).not.toHaveBeenCalled();
  sound.play(kind, volume);
  expect(context.createGain.mock.results[0]!.value.gain.setValueAtTime)
    .toHaveBeenLastCalledWith(expect.closeTo(peak, 6), 10.12);
  sound.stop();
});

test("a saved positive volume plays after zero without another trust gesture", () => {
  const contexts = fakeAudio();
  const from = tab();
  tab();
  ws.focused = true;
  ws.settings.sounds.message = true;
  ws.settingsSaved({ ...ws.settings, sound_volume: 0 });
  ws.unlockNoticeSound({ isTrusted: true } as Event);
  from.event(events.message);
  expect(contexts[0]!.createOscillator).not.toHaveBeenCalled();
  ws.settingsSaved({ ...ws.settings, sound_volume: 80 });
  from.event(events.message);
  const gain = contexts[0]!.createGain.mock.results[0]!.value;
  expect(gain.gain.setValueAtTime).toHaveBeenLastCalledWith(expect.closeTo(0.448, 6), 10.12);
});

test("a trusted preview plays one message at the draft volume even with notifications disabled", async () => {
  const contexts = fakeAudio();
  ws.focused = true;
  ws.settingsSaved({ ...ws.settings, enabled: false, sound_volume: 0 });
  const trusted = { isTrusted: true } as Event;
  await ws.previewNoticeSound({ isTrusted: false } as Event, 60, () => true);
  await ws.previewNoticeSound(trusted, 0, () => true);
  await ws.previewNoticeSound(trusted, 60.5, () => true);
  expect(contexts).toHaveLength(0);
  await ws.previewNoticeSound(trusted, 60, () => true);
  await ws.previewNoticeSound(trusted, 90, () => true);
  const context = contexts[0]!;
  expect(context.createOscillator).toHaveBeenCalledTimes(1);
  expect(context.createOscillator.mock.results[0]!.value.frequency.setValueAtTime).toHaveBeenCalledExactlyOnceWith(680, 10);
  expect(context.createGain.mock.results[0]!.value.gain.setValueAtTime).toHaveBeenLastCalledWith(expect.closeTo(0.336, 6), 10.12);
  expect(ws.settings.sound_volume).toBe(0);
  expect(ws.settings.enabled).toBe(false);
  expect(Object.values(ws.settings.sounds)).toEqual(soundKinds.map(() => false));
});

test.each(["ready", "rejected", "slow", "changed", "blurred", "stopped"])(
  "a suspended preview plays only if its click is still current after resume (%s)", async result => {
    const resumed = deferred<void>();
    const contexts = fakeAudio("suspended", () => resumed.promise);
    const now = vi.spyOn(performance, "now").mockReturnValue(100);
    const current = vi.fn(() => true);
    ws.focused = true;
    const preview = ws.previewNoticeSound({ isTrusted: true } as Event, 40, current);
    const context = contexts[0]!;
    expect(context.resume).toHaveBeenCalledTimes(1);
    expect(context.createOscillator).not.toHaveBeenCalled();
    if (result === "rejected") resumed.reject(new Error());
    else {
      if (result === "slow") now.mockReturnValue(1100);
      if (result === "changed") current.mockReturnValue(false);
      if (result === "blurred") ws.focused = false;
      if (result === "stopped") ws.stop();
      context.state = "running";
      resumed.resolve();
    }
    await preview;
    expect(context.createOscillator).toHaveBeenCalledTimes(result === "ready" ? 1 : 0);
  },
);

test("the current tone suppresses overlapping tones without queuing them", async () => {
  const contexts = fakeAudio();
  const sound = new NoticeSound();
  sound.unlock();
  const context = contexts[0]!;
  sound.play("question", 40);
  sound.play("blocked", 40);
  context.currentTime = 10.349;
  sound.play("error", 40);
  expect(context.createOscillator).toHaveBeenCalledTimes(1);

  context.currentTime = 10.35;
  await vi.advanceTimersByTimeAsync(500);
  expect(context.createOscillator).toHaveBeenCalledTimes(1);
  sound.play("done", 40);
  expect(context.createOscillator).toHaveBeenCalledTimes(2);
  expect(context.createOscillator.mock.results[1]!.value.start).toHaveBeenCalledExactlyOnceWith(10.35);
  sound.stop();
});

test.each(["start", "stop", "stopAgain"] as const)("a failure at %s releases the graph and leaves the next tone playable", step => {
  const contexts = fakeAudio();
  const sound = new NoticeSound();
  sound.unlock();
  const context = contexts[0]!;
  const oscillator = fakeOscillator();
  const fail = () => { throw new Error(); };
  if (step === "start") oscillator.start.mockImplementationOnce(fail);
  else if (step === "stop") oscillator.stop.mockImplementationOnce(fail);
  else oscillator.stop.mockImplementation(fail);
  context.createOscillator.mockReturnValueOnce(oscillator);

  sound.play("question", 40);
  expect(oscillator.disconnect).toHaveBeenCalledTimes(1);
  expect(context.createGain.mock.results[0]!.value.disconnect).toHaveBeenCalledTimes(1);
  expect(oscillator.onended).toBeNull();
  if (step !== "start") expect(oscillator.stop.mock.calls).toEqual([[10.35], []]);
  if (step === "stopAgain") expect(context.close).toHaveBeenCalledTimes(1);
  else expect(context.close).not.toHaveBeenCalled();

  sound.unlock();
  const next = contexts.at(-1)!;
  sound.play("message", 40);
  expect(next.createOscillator.mock.results.at(-1)!.value.start).toHaveBeenCalledExactlyOnceWith(10);
  expect(next.createOscillator.mock.results.at(-1)!.value.type).toBe("sine");
  expect(next.createOscillator.mock.results.at(-1)!.value.frequency.setValueAtTime).toHaveBeenCalledExactlyOnceWith(680, 10);
  sound.stop();
});

test("stopping a playing sound permits a tone immediately after unlock", () => {
  const contexts = fakeAudio();
  const sound = new NoticeSound();
  sound.unlock();
  sound.play("question", 40);
  sound.stop();
  expect(contexts[0]!.close).toHaveBeenCalledTimes(1);
  sound.unlock();
  expect(contexts).toHaveLength(2);
  sound.play("done", 40);
  expect(contexts[1]!.createOscillator.mock.results[0]!.value.start).toHaveBeenCalledExactlyOnceWith(10);
  sound.stop();
});

test("overlapping notices keep both cards and history entries when only the first tone plays", () => {
  const contexts = fakeAudio();
  const message = tab();
  const completed = tab();
  tab();
  ws.focused = true;
  ws.settings.sounds.message = ws.settings.sounds.done = true;
  ws.unlockNoticeSound({ isTrusted: true } as Event);

  message.event(events.message);
  completed.event({ state: "working" });
  completed.event(events.done);

  const context = contexts[0]!;
  expect(context.createOscillator).toHaveBeenCalledTimes(1);
  expect(context.createOscillator.mock.results[0]!.value.frequency.setValueAtTime).toHaveBeenCalledExactlyOnceWith(680, 10);
  expect(ws.notices.cards.map(card => [card.kind, card.entry.tab])).toEqual([
    ["done", completed.key.id], ["message", message.key.id],
  ]);
  expect(ws.notices.list).toMatchObject([{ tab: completed.key.id }, { tab: message.key.id }]);
});

test.each(soundKinds)("a foreground %s uses one card and only its opt-in sound", async kind => {
  const from = tab();
  const current = tab();
  ws.focused = true;
  const play = vi.spyOn(NoticeSound.prototype, "play");
  from.event(events[kind]);
  await vi.advanceTimersByTimeAsync(300);
  expect(ws.notices.cards.map(card => card.kind)).toEqual([kind]);
  expect(play).not.toHaveBeenCalled();
  expect(ipc.notice).not.toHaveBeenCalled();
  expect(ws.active?.id).toBe(current.key.id);

  ws.settings.sounds[kind] = true;
  from.event({ state: "working" });
  from.event(events[kind]);
  await vi.advanceTimersByTimeAsync(300);
  expect(play).toHaveBeenCalledExactlyOnceWith(kind, 40);
  expect(ws.notices.list).toHaveLength(2);
  ws.focused = false;
  await vi.advanceTimersByTimeAsync(6000);
  expect(play).toHaveBeenCalledTimes(1);
  expect(ipc.notice).not.toHaveBeenCalled();
});

test.each(["inline", "separate"])("a selected tab's %s live question remains on screen through a focus change", async mode => {
  const from = tab();
  ws.focused = true;
  ws.settings.sounds.question = true;
  const play = vi.spyOn(NoticeSound.prototype, "play");
  from.event({ state: "working" });
  from.event({ state: "blocked", kind: "question", msg: mode === "inline" ? samples.body : undefined });
  if (mode === "separate") from.event(events.question);
  await vi.advanceTimersByTimeAsync(301);
  ws.focused = false;
  ws.focused = true;
  ws.seen();
  expect(ws.notices.cards).toMatchObject([{ kind: "question", text: samples.body }]);
  expect(ws.notices.questions).toHaveLength(0);
  expect(play).toHaveBeenCalledExactlyOnceWith("question", 40);
  expect(ipc.notice).not.toHaveBeenCalled();
  from.event({ state: "working" });
  expect(ws.notices.cards).toHaveLength(0);
  expect(ws.notices.list).toMatchObject([{ text: samples.body, state: true }]);
});

const upgradedWaits = ([undefined, "permission"] as const).flatMap(kind =>
  [true, false].flatMap(selected => [100, 301].flatMap(delay =>
    [true, false].map(messageFirst => ({ kind, selected, delay, messageFirst })))));

test.each(upgradedWaits)(
  "a question replaces a $kind wait (selected $selected, $delay ms, text first $messageFirst)",
  async ({ kind, selected, delay, messageFirst }) => {
    const from = tab();
    if (!selected) tab();
    ws.focused = true;
    ws.settings.sounds.blocked = ws.settings.sounds.question = true;
    const play = vi.spyOn(NoticeSound.prototype, "play");
    from.event({ state: "working" });
    from.event({ state: "blocked", kind });
    await vi.advanceTimersByTimeAsync(delay);
    const report = { state: "blocked", kind: "question" } as const;
    from.event(messageFirst ? events.question : report);
    from.event(messageFirst ? report : events.question);
    from.event(report);
    await vi.advanceTimersByTimeAsync(300);
    expect(ws.notices.cards).toMatchObject([{ kind: "question", text: samples.body }]);
    const previousAlert = !selected && delay === 301;
    expect(play.mock.calls.map(([kind]) => kind)).toEqual(previousAlert ? ["blocked", "question"] : ["question"]);
    expect(ws.notices.list[0]).toMatchObject({ state: true, kind: "question", text: samples.body });
    expect(ws.notices.list).toHaveLength(previousAlert ? 2 : 1);
    expect(ipc.notice).not.toHaveBeenCalled();
  },
);

test.each([undefined, "permission"] as const)("a selected tab alerts when a %s wait becomes a question without text", async kind => {
  const from = tab();
  ws.focused = true;
  ws.settings.sounds.question = true;
  const play = vi.spyOn(NoticeSound.prototype, "play");
  from.event({ state: "blocked", kind });
  from.event({ state: "blocked", kind: "question" });
  await vi.advanceTimersByTimeAsync(300);
  expect(ws.notices.cards).toMatchObject([{ kind: "question", text: "" }]);
  expect(play).toHaveBeenCalledExactlyOnceWith("question", 40);
  expect(ipc.notice).not.toHaveBeenCalled();
});

const focusUpgradeCases = ([undefined, "permission", "auth"] as const).flatMap(kind =>
  [true, false].map(selected => ({ kind, selected })));

test.each(focusUpgradeCases)("a foreground $kind wait keeps its route when upgraded after blur (selected $selected)", async ({ kind, selected }) => {
  const from = tab();
  if (!selected) tab();
  ws.focused = true;
  ws.settings.sounds.question = true;
  const play = vi.spyOn(NoticeSound.prototype, "play").mockImplementation(() => {});
  from.event({ state: "blocked", kind });
  await vi.advanceTimersByTimeAsync(100);
  ws.focused = false;
  from.event({ state: "blocked", kind: "question" });
  from.event(events.question);
  await vi.advanceTimersByTimeAsync(300);

  expect(ws.notices.list).toMatchObject([{ state: true, kind: "question", text: samples.body }]);
  expect(play).not.toHaveBeenCalled();
  expect(ipc.notice).not.toHaveBeenCalled();
  expect(ws.notices.cards).toMatchObject([{ kind: "question", text: samples.body }]);
});

const independentWaitCases = [100, 301].flatMap(delay => [true, false].map(selected => ({ delay, selected })));

test.each(independentWaitCases)("an independent question after $delay ms stays separate from a foreground approval wait (selected $selected)", async ({ delay, selected }) => {
  const from = tab();
  if (!selected) tab();
  ws.focused = true;
  from.event({ state: "blocked", kind: "permission" });
  await vi.advanceTimersByTimeAsync(delay);
  ws.focused = false;
  from.event(events.question);
  await vi.advanceTimersByTimeAsync(300);

  const question = { state: false, heading: "question", text: samples.body };
  expect(ws.notices.list).toMatchObject(selected ? [question] : [question, { state: true, kind: "permission", text: "" }]);
  expect(ws.notices.cards).toMatchObject(selected ? [] : [{ kind: "blocked" }]);
  expect(ipc.notice).toHaveBeenCalledExactlyOnceWith(from.key.id,
    { lines: expect.arrayContaining([samples.body]) }, expect.objectContaining({ owner: expect.any(Object) }));
});

test("a selected tab's later upgrade uses its own focus after the pairing window", async () => {
  const from = tab();
  ws.focused = true;
  from.event({ state: "blocked", kind: "permission" });
  await vi.advanceTimersByTimeAsync(301);
  ws.focused = false;
  from.event({ state: "blocked", kind: "question" });
  from.event(events.question);
  await vi.advanceTimersByTimeAsync(0);

  expect(ws.notices.cards).toHaveLength(0);
  expect(ipc.notice).toHaveBeenCalledExactlyOnceWith(from.key.id,
    { lines: expect.arrayContaining([samples.body]) }, expect.objectContaining({ group: "waits" }));
});

test("question text observed in the foreground keeps that route when the state arrives after blur", async () => {
  const from = tab();
  tab();
  from.event({ state: "blocked", kind: "permission" });
  ws.focused = true;
  from.event(events.question);
  ws.focused = false;
  from.event({ state: "blocked", kind: "question" });
  await vi.advanceTimersByTimeAsync(300);

  expect(ws.notices.cards).toMatchObject([{ kind: "question", text: samples.body }]);
  expect(ipc.notice).not.toHaveBeenCalled();
});

const completionRoutes = [true, false].flatMap(foreground => [true, false].map(pending => ({ foreground, pending })));

test.each(completionRoutes)(
  "a silent completion never shows a previous turn's message (foreground $foreground, pending $pending)",
  async ({ foreground, pending }) => {
    const from = tab();
    tab();
    ws.focused = foreground;
    from.event({ state: "working" });
    from.event(events.done);
    from.event({ notice: { text: samples.completion } });
    if (!pending) await vi.advanceTimersByTimeAsync(300);
    from.event({ state: "working" });
    from.event({ state: "done" });
    await vi.advanceTimersByTimeAsync(300);
    if (foreground) {
      expect(ws.notices.cards.find(card => card.entry.id === ws.notices.list[0]?.id)).toMatchObject({ kind: "done", text: "" });
      expect(ipc.notice).not.toHaveBeenCalled();
    } else {
      expect(ipc.notice).toHaveBeenLastCalledWith(from.key.id, { lines: [ws.notices.list[0]?.name, ws.words.state.done] }, expect.objectContaining({ epoch: expect.any(Number) }));
    }
    expect(ws.notices.list).toEqual(expect.arrayContaining([expect.objectContaining({ text: samples.completion })]));
  },
);

test("focused Codex alerts once for a question while working and stays quiet on completion", async () => {
  const from = tab();
  ws.focused = true;
  ws.settings.sounds.question = ws.settings.sounds.done = ws.settings.sounds.message = true;
  const play = vi.spyOn(NoticeSound.prototype, "play");
  from.event({ state: "working" });
  from.event(events.question);
  await vi.advanceTimersByTimeAsync(300);
  expect(from.state).toBe("working");
  expect(ws.notices.cards.map(card => card.kind)).toEqual(["question"]);

  from.event({ notice: { text: samples.completion } });
  from.event({ state: "done" });
  await vi.advanceTimersByTimeAsync(300);
  expect(ws.notices.list).toMatchObject([
    { status: "done", unread: false },
    { heading: "question", text: samples.body, unread: true },
  ]);
  expect(ws.notices.cards.map(card => card.kind)).toEqual(["question"]);
  expect(play).toHaveBeenCalledExactlyOnceWith("question", 40);
  expect(ipc.notice).not.toHaveBeenCalled();
});

test("a selected tab's question stays unread after refocus and clearable through its history row", async () => {
  const from = tab();
  ws.focused = true;
  from.event({ state: "working" });
  from.event(events.question);
  from.event(events.message);
  await vi.advanceTimersByTimeAsync(300);
  expect(ws.notices.cards.map(card => card.kind)).toEqual(["question"]);
  expect(ws.notices.list.find(n => n.label === samples.displayed)?.unread).toBe(false);
  ws.focused = false;
  ws.focused = true;
  ws.seen();
  expect(from.state).toBe("working");
  expect(ws.notices.questions).toHaveLength(1);
  const html = render(Notices, { props: { ws } }).body;
  expect(html).toContain(ws.words.unreviewedQuestions);
  expect(html).toContain(ws.words.reviewQuestion);
  expect(html.split(samples.body)).toHaveLength(2);
  const id = ws.notices.questions[0]!.id;
  ws.notices.reviewQuestion(id);
  expect(ws.notices.questions).toHaveLength(0);
  expect(ws.notices.cards).toHaveLength(0);
  expect(ws.notices.list.find(n => n.id === id)).toMatchObject({ text: samples.body, unread: false });
});

test("an explicit source visit reviews the question, including during message pairing", async () => {
  const from = tab();
  const other = tab();
  from.event(events.question);
  ws.focused = true;
  ws.select(from.key.id);
  ws.select(other.key.id);
  await vi.advanceTimersByTimeAsync(300);
  expect(ws.notices.questions).toHaveLength(0);
  expect(ws.notices.list[0]).toMatchObject({ text: samples.body, unread: false });
  expect(ws.notices.cards).toHaveLength(0);
  expect(ipc.notice).not.toHaveBeenCalled();
});

test("the question stays visible when a transient completion disappears", async () => {
  const from = tab();
  tab();
  ws.focused = true;
  from.event(events.question);
  await vi.advanceTimersByTimeAsync(300);
  from.event(events.done);
  expect(ws.notices.cards.map(card => card.kind)).toEqual(["question", "done"]);
  await vi.advanceTimersByTimeAsync(5999);
  expect(ws.notices.cards).toHaveLength(2);
  await vi.advanceTimersByTimeAsync(1);
  expect(ws.notices.cards.map(card => card.kind)).toEqual(["question"]);
  expect(ws.notices.list).toHaveLength(2);
  expect(ws.notices.questions).toHaveLength(1);
});

test.each(["done", "message"] as const)("a %s card expires after focus moves without a focusout event", async kind => {
  const from = tab();
  tab();
  ws.focused = true;
  from.event(events[kind]);
  const id = ws.notices.cards[0]!.entry.id;
  let focused = true;
  ws.notices.keepCard(id, () => focused);
  await vi.advanceTimersByTimeAsync(12000);
  expect(ws.notices.cards.map(card => card.entry.id)).toEqual([id]);

  focused = false;
  await vi.advanceTimersByTimeAsync(5999);
  expect(ws.notices.cards).toHaveLength(1);
  await vi.advanceTimersByTimeAsync(1);
  expect(ws.notices.cards).toHaveLength(0);
  expect(ws.notices.list).toMatchObject([{ id, unread: true }]);
});

test("leaving a card gives it six fresh seconds", async () => {
  const from = tab();
  tab();
  ws.focused = true;
  from.event(events.message);
  const id = ws.notices.cards[0]!.entry.id;
  let focused = true;
  ws.notices.keepCard(id, () => focused);
  await vi.advanceTimersByTimeAsync(5000);

  focused = false;
  ws.notices.releaseCard(id);
  await vi.advanceTimersByTimeAsync(5999);
  expect(ws.notices.cards).toHaveLength(1);
  await vi.advanceTimersByTimeAsync(1);
  expect(ws.notices.cards).toHaveLength(0);
});

test.each(["dismiss", "select"])("a late focusout leaves no timer after %s", async action => {
  const from = tab();
  tab();
  ws.focused = true;
  from.event(events.message);
  const id = ws.notices.cards[0]!.entry.id;
  ws.notices.keepCard(id, () => true);
  await vi.advanceTimersByTimeAsync(6000);

  if (action === "dismiss") ws.notices.dismissCard(id);
  else ws.select(from.key.id);
  const pending = vi.getTimerCount();
  ws.notices.releaseCard(id);
  expect(vi.getTimerCount()).toBe(pending);
  await vi.advanceTimersByTimeAsync(6000);
  expect(ws.notices.cards).toHaveLength(0);
});

test.each(["blocked", "error"] as const)("ordinary messages leave a foreground %s in place", async kind => {
  const from = tab();
  tab();
  ws.focused = true;
  from.event(events[kind]);
  from.event(events.message);
  from.event(events.question);
  await vi.advanceTimersByTimeAsync(300);
  expect(ws.notices.cards.map(card => card.kind)).toEqual(["question", kind]);
  expect(ws.notices.list).toHaveLength(3);
  expect(ipc.notice).not.toHaveBeenCalled();
});

test("a refused Windows delivery leaves one entry in history", async () => {
  const from = tab();
  vi.mocked(ipc.notice).mockRejectedValueOnce(new Error(samples.other));
  from.event(events.message);
  await vi.advanceTimersByTimeAsync(0);
  expect(ws.notices.list).toHaveLength(1);
  expect(ws.notices.cards).toHaveLength(0);
  expect(ws.messages).toContain(ws.words.noticesFailed);
  expect(ipc.notice).toHaveBeenCalledTimes(1);
});

test.each(["failed", "exception", "withdrawal"] as const)(
  "a replacement that returns %s only withdraws a known stale toast",
  async outcome => {
    const from = tab();
    const native = vi.mocked(ipc.notice);
    from.event(events.done);
    await vi.advanceTimersByTimeAsync(0);
    expect(native).toHaveBeenCalledTimes(1);
    if (outcome === "exception") native.mockRejectedValueOnce(new Error(samples.other));
    else native.mockResolvedValueOnce("failed");
    from.event(events.message);
    await vi.advanceTimersByTimeAsync(0);
    expect(native).toHaveBeenCalledTimes(2);
    expect(ws.messages).toContain(ws.words.noticesFailed);
    if (outcome === "withdrawal") native.mockRejectedValueOnce(new Error(samples.other));
    from.event({ state: "working" });
    await vi.advanceTimersByTimeAsync(0);
    expect(native).toHaveBeenCalledTimes(outcome === "exception" ? 2 : 3);
    if (outcome !== "exception") expect(native).toHaveBeenLastCalledWith(from.key.id, null, { epoch: 0 });
    expect(ws.notices.list).toHaveLength(2);
  },
);

test("the native focus recheck can hand an alert back without repeating delivery", async () => {
  const from = tab();
  tab();
  const native = vi.mocked(ipc.notice);
  native.mockImplementationOnce(async () => {
    ws.focused = true;
    return "foreground";
  });
  from.event(events.error);
  await vi.advanceTimersByTimeAsync(0);
  expect(ws.notices.cards.map(card => card.kind)).toEqual(["error"]);
  ws.focused = false;
  await vi.advanceTimersByTimeAsync(6000);
  expect(native).toHaveBeenCalledTimes(1);
});

test("a question whose history save is still pending takes the foreground route at delivery", async () => {
  const from = tab();
  tab();
  let save!: () => void;
  vi.mocked(ipc.keepNotices).mockReturnValueOnce(new Promise(resolve => save = resolve));
  from.event(events.question);
  await vi.advanceTimersByTimeAsync(300);
  ws.focused = true;
  save();
  await vi.advanceTimersByTimeAsync(0);
  expect(ws.notices.cards.map(card => card.kind)).toEqual(["question"]);
  expect(ipc.notice).not.toHaveBeenCalled();
});

test.each([
  { workingBeforeSave: false, nativeRefocus: false, reviewed: false },
  { workingBeforeSave: true, nativeRefocus: false, reviewed: false },
  { workingBeforeSave: false, nativeRefocus: true, reviewed: false },
  { workingBeforeSave: false, nativeRefocus: false, reviewed: true },
])(
  "a foreground question leaves the Windows completion eligible for withdrawal ($workingBeforeSave, $nativeRefocus, $reviewed)",
  async ({ workingBeforeSave, nativeRefocus, reviewed }) => {
    const from = tab();
    tab();
    const native = vi.mocked(ipc.notice);
    from.event(events.done);
    await vi.advanceTimersByTimeAsync(0);
    expect(native).toHaveBeenCalledTimes(1);

    let save!: () => void;
    vi.mocked(ipc.keepNotices).mockReturnValueOnce(new Promise(resolve => save = resolve));
    if (nativeRefocus) native.mockImplementationOnce(async () => {
      ws.focused = true;
      return "foreground";
    });
    from.event(events.question);
    await vi.advanceTimersByTimeAsync(300);
    const question = ws.notices.questions[0]!;
    if (reviewed) ws.notices.reviewQuestion(question.id);
    if (!nativeRefocus) {
      ws.focused = true;
      ws.seen();
    }
    if (workingBeforeSave) from.event({ state: "working" });
    expect(native).toHaveBeenCalledTimes(1);
    save();
    await vi.advanceTimersByTimeAsync(0);
    expect(ws.notices.cards.map(card => card.kind)).toEqual(reviewed ? [] : ["question"]);
    if (!workingBeforeSave) from.event({ state: "working" });
    await vi.advanceTimersByTimeAsync(0);
    expect(native).toHaveBeenCalledTimes(nativeRefocus ? 3 : 2);
    expect(native).toHaveBeenLastCalledWith(from.key.id, null, expect.objectContaining({ epoch: expect.any(Number) }));
  },
);

test("a question accepted by Windows replaces the completion and survives a return to work", async () => {
  const from = tab();
  tab();
  const native = vi.mocked(ipc.notice);
  from.event(events.done);
  await vi.advanceTimersByTimeAsync(0);
  from.event(events.question);
  await vi.advanceTimersByTimeAsync(300);
  expect(native.mock.calls.map(([, toast]) => toast?.lines.at(-1))).toEqual([samples.other, samples.body]);
  from.event({ state: "working" });
  await vi.advanceTimersByTimeAsync(0);
  expect(native).toHaveBeenCalledTimes(2);
  ws.focused = true;
  ws.select(from.key.id);
  expect(native).toHaveBeenLastCalledWith(from.key.id, null, expect.objectContaining({ epoch: expect.any(Number) }));
});

test("a newer foreground completion withdraws an older Windows completion after the question is saved", async () => {
  const from = tab();
  tab();
  const native = vi.mocked(ipc.notice);
  from.event(events.done);
  await vi.advanceTimersByTimeAsync(0);
  let save!: () => void;
  vi.mocked(ipc.keepNotices).mockReturnValueOnce(new Promise(resolve => save = resolve));
  from.event(events.question);
  await vi.advanceTimersByTimeAsync(300);
  from.event({ state: "working" });
  from.event(events.done);
  from.event({ state: "working" });
  from.event({ state: "done", msg: samples.completion });
  ws.focused = true;
  save();
  await vi.advanceTimersByTimeAsync(0);

  expect(native).toHaveBeenCalledTimes(2);
  expect(native).toHaveBeenLastCalledWith(from.key.id, null, expect.objectContaining({ epoch: expect.any(Number) }));
  expect(ws.notices.cards).toMatchObject([
    { kind: "question", text: samples.body }, { kind: "done", text: samples.completion },
  ]);
});

const refocusQuestionCases = [true, false].flatMap(completed => [
  { completed, sound: true, reviewed: false, explicit: false, enabled: true },
  { completed, sound: false, reviewed: false, explicit: false, enabled: true },
  { completed, sound: true, reviewed: true, explicit: false, enabled: true },
  { completed, sound: true, reviewed: false, explicit: true, enabled: true },
  { completed, sound: true, reviewed: false, explicit: false, enabled: false },
]);

test.each(refocusQuestionCases)(
  "refocusing the source preserves an eligible queued question (completed $completed, sound $sound, reviewed $reviewed, explicit $explicit, enabled $enabled)",
  async ({ completed, sound, reviewed, explicit, enabled }) => {
    const contexts = fakeAudio();
    const from = tab();
    ws.settings.sounds.question = sound;
    ws.settings.sounds.message = ws.settings.sounds.done = true;
    ws.unlockNoticeSound({ isTrusted: true } as Event);
    const native = vi.mocked(ipc.notice);
    let release!: (route: "foreground") => void;
    native.mockReturnValueOnce(new Promise(resolve => release = resolve));
    from.event(events.message);
    from.event(events.question);
    await vi.advanceTimersByTimeAsync(300);
    if (completed) from.event(events.done);
    const question = ws.notices.questions[0]!;
    expect(question.text).toBe(samples.body);
    if (reviewed) ws.notices.reviewQuestion(question.id);
    ws.settings.enabled = enabled;
    expect(native).toHaveBeenCalledTimes(1);

    const show = enabled && !reviewed && !explicit;
    const cards = show ? [{ kind: "question", entry: { id: question.id } }] : [];
    ws.focused = true;
    ws.seen(explicit);
    expect(ws.notices.cards).toHaveLength(cards.length);
    expect(ws.notices.cards).toMatchObject(cards);

    ws.focused = false;
    ws.focused = true;
    ws.seen();
    ws.focused = false;
    release("foreground");
    await vi.advanceTimersByTimeAsync(0);
    expect(ws.notices.cards).toHaveLength(cards.length);
    expect(ws.notices.cards).toMatchObject(cards);
    expect(ws.notices.list.find(notice => notice.id === question.id)?.unread).toBe(!reviewed && !explicit);
    expect(contexts[0]!.createOscillator).toHaveBeenCalledTimes(show && sound ? 1 : 0);
    expect(native).toHaveBeenCalledTimes(2);
    expect(native).toHaveBeenLastCalledWith(from.key.id, null, expect.objectContaining({ epoch: expect.any(Number) }));
  },
);

test("refocusing the source does not show a question while its Windows delivery is in flight", async () => {
  const from = tab();
  const native = vi.mocked(ipc.notice);
  let release!: (route: "foreground") => void;
  native.mockReturnValueOnce(new Promise(resolve => release = resolve));
  from.event(events.question);
  await vi.advanceTimersByTimeAsync(300);
  expect(native).toHaveBeenCalledTimes(1);
  ws.focused = true;
  ws.seen();
  expect(ws.notices.cards).toHaveLength(0);

  release("foreground");
  await vi.advanceTimersByTimeAsync(0);
  expect(ws.notices.cards).toMatchObject([{ kind: "question", text: samples.body }]);
  expect(native).toHaveBeenCalledTimes(2);
  expect(native).toHaveBeenLastCalledWith(from.key.id, null, expect.objectContaining({ epoch: expect.any(Number) }));
});

const queuedQuestionSounds = [true, false].flatMap(focusedBeforeSend => [
  { focusedBeforeSend, questionSound: true, doneSound: true, reviewed: false },
  { focusedBeforeSend, questionSound: false, doneSound: true, reviewed: false },
  { focusedBeforeSend, questionSound: true, doneSound: false, reviewed: false },
  { focusedBeforeSend, questionSound: true, doneSound: true, reviewed: true },
]);

test.each(queuedQuestionSounds)(
  "a queued question gets the first sound (focused before send $focusedBeforeSend, question $questionSound, done $doneSound, reviewed $reviewed)",
  async ({ focusedBeforeSend, questionSound, doneSound, reviewed }) => {
    const contexts = fakeAudio();
    const from = tab();
    tab();
    ws.settings.sounds.question = questionSound;
    ws.settings.sounds.done = doneSound;
    ws.unlockNoticeSound({ isTrusted: true } as Event);
    const native = vi.mocked(ipc.notice);
    let release!: () => void;
    native.mockReturnValueOnce(new Promise(resolve => release = resolve))
      .mockImplementationOnce(async () => {
        ws.focused = true;
        return "foreground";
      });

    from.event(events.message);
    from.event(events.question);
    await vi.advanceTimersByTimeAsync(300);
    from.event(events.done);
    const question = ws.notices.questions[0]!;
    expect(question.text).toBe(samples.body);
    if (reviewed) ws.notices.reviewQuestion(question.id);
    expect(native).toHaveBeenCalledTimes(1);
    if (focusedBeforeSend) ws.focused = true;
    release();
    await vi.advanceTimersByTimeAsync(0);

    const expectedSound = questionSound && !reviewed ? 550 : 470;
    const context = contexts[0]!;
    expect(context.createOscillator).toHaveBeenCalledTimes(1);
    expect(context.createOscillator.mock.results[0]!.value.frequency.setValueAtTime)
      .toHaveBeenCalledExactlyOnceWith(expectedSound, 10);
    expect(ws.notices.cards.map(card => card.kind)).toEqual(reviewed ? ["done"] : ["question", "done"]);
    expect(ws.notices.list).toHaveLength(3);
    expect(native).toHaveBeenCalledTimes(focusedBeforeSend ? 1 : 2);
  },
);

test.each(["foreground", "failed", "rejected"] as const)(
  "a queued question is delivered when Windows returns a completion as %s", async outcome => {
    const from = tab();
    tab();
    const native = vi.mocked(ipc.notice);
    let release!: () => void;
    native.mockReturnValueOnce(new Promise(resolve => release = resolve))
      .mockImplementationOnce(async () => {
        if (outcome === "rejected") throw new Error(samples.other);
        if (outcome === "failed") return "failed";
        ws.focused = true;
        return "foreground";
      });
    from.event(events.message);
    from.event(events.question);
    await vi.advanceTimersByTimeAsync(300);
    from.event(events.done);
    release();
    await vi.advanceTimersByTimeAsync(0);
    expect(ws.notices.questions.map(question => question.text)).toEqual([samples.body]);
    const questions = native.mock.calls.filter(([, value]) => value?.lines.includes(samples.body));
    if (outcome === "foreground") {
      expect(ws.notices.cards.filter(card => card.kind === "question").map(card => card.text)).toEqual([samples.body]);
      expect(questions).toHaveLength(0);
    } else {
      expect(questions).toHaveLength(1);
      expect(native).toHaveBeenCalledTimes(3);
      expect(ws.messages).toContain(ws.words.noticesFailed);
    }
  },
);

test.each(["page", "native", "foreground", "suppressed"] as const)("a queued question follows completion routing after a setting change (%s)", async where => {
  const from = tab();
  const first = deferred<void>();
  const native = vi.mocked(ipc.notice).mockReturnValueOnce(first.promise);
  if (where === "native") native.mockResolvedValueOnce("content-hidden");
  if (where === "suppressed") native.mockResolvedValueOnce("suppressed");
  if (where === "foreground") native.mockImplementationOnce(async () => {
    ws.settings.agent_text = false;
    ws.focused = true;
    return "foreground";
  });

  from.event(events.message);
  from.event(events.question);
  await vi.advanceTimersByTimeAsync(300);
  from.event(events.done);
  expect(native).toHaveBeenCalledTimes(1);
  expect(ws.notices.questions).toMatchObject([{ text: samples.body }]);
  if (where === "page") ws.settings.agent_text = false;
  first.resolve();
  await vi.advanceTimersByTimeAsync(0);

  const expected = where === "page" ? [samples.other, samples.body] : [samples.other, samples.other];
  if (where !== "page") expect(native.mock.calls[1]?.[2]).toMatchObject({ agentText: true });
  if (where === "native") expected.push(samples.body);
  expect(native.mock.calls.map(([, notice]) => notice?.lines.at(-1))).toEqual(expected);
  expect(ws.notices.cards.map(card => card.text)).toEqual(where === "foreground" ? [samples.body] : []);
  expect(ws.messages).not.toContain(ws.words.noticesFailed);
});

test.each([false, true])("a newer completion keeps its turn while a hidden body returns (reviewed %s)", async reviewed => {
  const from = tab();
  const first = deferred<void>();
  const hidden = deferred<"content-hidden">();
  const native = vi.mocked(ipc.notice).mockReturnValueOnce(first.promise)
    .mockReturnValueOnce(hidden.promise).mockResolvedValueOnce("content-hidden");

  from.event(events.message);
  from.event(events.question);
  await vi.advanceTimersByTimeAsync(300);
  from.event(events.done);
  first.resolve();
  await vi.advanceTimersByTimeAsync(0);
  expect(native).toHaveBeenCalledTimes(2);
  from.event({ state: "working" });
  from.event({ state: "done", msg: samples.completion });
  if (reviewed) ws.notices.reviewQuestion(ws.notices.questions[0]!.id);
  hidden.resolve("content-hidden");
  await vi.advanceTimersByTimeAsync(0);

  const expected = [samples.other, samples.other, samples.completion];
  if (!reviewed) expected.push(samples.body);
  expect(native.mock.calls.map(([, notice]) => notice?.lines.at(-1))).toEqual(expected);
});

test.each([true, false])("a delayed summary takes no second delivery route (foreground at report = %s)", async first => {
  const from = tab();
  tab();
  let finish!: (text: string) => void;
  vi.spyOn(ipc, "writeNotice").mockReturnValue(new Promise(resolve => finish = resolve));
  ws.settings.ai = { url: "http://localhost", entered: false };
  ws.settings.sounds.done = true;
  const play = vi.spyOn(NoticeSound.prototype, "play");
  ws.focused = first;
  from.event({ notice: { text: samples.completion, answer: true } });
  from.event({ state: "done" });
  ws.focused = !first;
  finish(samples.other);
  await vi.advanceTimersByTimeAsync(0);
  expect(ws.notices.cards.map(card => card.kind)).toEqual(["done"]);
  expect(ws.notices.cards[0]?.text).toBe(samples.displayed);
  expect(ws.notices.list[0]?.generated).toBe(samples.other);
  ws.focused = false;
  await vi.advanceTimersByTimeAsync(6000);
  expect(ipc.notice).not.toHaveBeenCalled();
  expect(play).toHaveBeenCalledExactlyOnceWith("done", 40);
});

test("muting notifications stops cards and sound while preserving question history", async () => {
  const from = tab();
  ws.focused = true;
  ws.settings.sounds.question = true;
  ws.settingsSaved({ ...ws.settings, enabled: false });
  const play = vi.spyOn(NoticeSound.prototype, "play");
  from.event(events.question);
  await vi.advanceTimersByTimeAsync(300);
  expect(ws.notices.cards).toHaveLength(0);
  expect(play).not.toHaveBeenCalled();
  expect(ipc.notice).not.toHaveBeenCalled();
  expect(ws.notices.questions).toHaveLength(1);
});

test("the card treats incoming content as text even if audio cannot start", () => {
  vi.stubGlobal("AudioContext", class { constructor() { throw Error(); } });
  ws.settings.sounds.message = true;
  ws.unlockNoticeSound({ isTrusted: true } as Event);
  const from = tab();
  tab();
  ws.focused = true;
  const text = "<button>alpha</button>";
  from.event({ notice: { title: samples.other, text } });
  const body = render(ForegroundNotices, { props: { ws } }).body;
  expect(body).toContain("&lt;button>");
  expect(body).not.toContain(text);
  expect(body).toContain(ws.words.dismissNotice);
  expect(body).toContain(ws.words.openTab);
});
