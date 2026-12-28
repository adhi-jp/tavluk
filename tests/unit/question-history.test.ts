import { afterEach, beforeEach, expect, test, vi } from "vitest";
import { render } from "svelte/server";
import Notices from "../../src/components/Notices.svelte";
import { ipc } from "../../src/lib/ipc";
import { Saver } from "../../src/lib/layout";
import { NoticeSound } from "../../src/lib/notice-sound";
import type { LiveQuestion } from "../../src/lib/question-replies.svelte";
import { Workspace } from "../../src/lib/workspace.svelte";
import { deferred } from "./deferred";
import samples from "../fixtures/async-notices.json";
import questionSamples from "../fixtures/question-replies.json";

const ask = (sequence: number, tab = 47) => ({
  sequence, tab, generation: 3, id: String(sequence), time: 100 + sequence, text: samples.body, name: "A",
});
const signal = (sequence: number, sound = false) => ({ sequence, tab: 47, sound });
const workspaces: Workspace[] = [];

function workspace() {
  const ws = new Workspace();
  workspaces.push(ws);
  return ws;
}

function startup(ws: Workspace) {
  return {
    language: ws.language, settings: ws.settings, layout: null, retained: { tab: 0, group: 0 }, update: null,
  };
}

beforeEach(() => {
  vi.useFakeTimers();
  vi.stubGlobal("document", { getElementById: () => null, querySelector: () => null });
  vi.spyOn(ipc, "attach").mockResolvedValue({ epoch: 7, sessions: [] });
  vi.spyOn(ipc, "poll").mockReturnValue(new Promise(() => {}));
  vi.spyOn(ipc, "save").mockResolvedValue();
  vi.spyOn(ipc, "letters").mockResolvedValue({ on: false, list: [] });
  vi.spyOn(ipc, "keepNotices").mockResolvedValue();
  vi.spyOn(ipc, "notice").mockResolvedValue();
  vi.spyOn(ipc, "setExitAccepted").mockResolvedValue();
  vi.spyOn(ipc, "writeNotice").mockResolvedValue(null);
});

afterEach(() => {
  for (const ws of workspaces.splice(0)) ws.stop();
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
  vi.useRealTimers();
});

test("a withdrawn question survives reload with notifications and replies off, and reserves its closed tab", async () => {
  const ws = workspace();
  ws.settings.enabled = false;
  ws.settings.sounds.question = true;
  ws.focused = true;
  const play = vi.spyOn(NoticeSound.prototype, "play");
  const data = { ...startup(ws), pendingQuestions: [ask(1)] };
  vi.spyOn(ipc, "desktop").mockResolvedValue(data);
  await ws.attach();
  expect(ws.notices.list).toEqual([{
    id: 1, name: "A", tab: 47, generation: 3, request: "1", time: 101, text: samples.body,
    label: "", heading: "question", unread: true, state: false,
  }]);
  expect(ws.notices.questions).toHaveLength(1);
  expect(ws.nextAttention).toBeUndefined();
  expect(ws.notices.cards).toEqual([]);
  expect(ws.questionReplies.pending).toEqual([]);
  expect(ipc.notice).not.toHaveBeenCalled();
  expect(ipc.writeNotice).not.toHaveBeenCalled();
  expect(play).not.toHaveBeenCalled();
  ws.notices.reviewQuestion(1);
  expect(render(Notices, { props: { ws } }).body.split(samples.body)).toHaveLength(2);
  expect(ws.repeat()).toBe(48);
});

test("an event during startup and a burst during an outstanding fetch import each ask once", async () => {
  const ws = workspace();
  const desktop = deferred<Awaited<ReturnType<typeof ipc.desktop>>>();
  vi.spyOn(ipc, "desktop").mockReturnValue(desktop.promise);
  const fetching = deferred<ReturnType<typeof ask>[]>();
  const read = vi.spyOn(ipc, "pendingQuestions").mockReturnValueOnce(fetching.promise).mockResolvedValue([ask(3), ask(4)]);
  const attach = ws.attach();
  await vi.advanceTimersByTimeAsync(0);
  ws.questionsChanged(signal(2, true));
  desktop.resolve({ ...startup(ws), pendingQuestions: [ask(1)] });
  await attach;
  ws.questionsChanged(signal(4));
  ws.questionsChanged(signal(3));
  ws.questionsChanged(null);
  expect(read).toHaveBeenCalledExactlyOnceWith(1);
  fetching.resolve([ask(2)]);
  await vi.advanceTimersByTimeAsync(0);
  expect(read).toHaveBeenLastCalledWith(2);
  expect(ws.notices.list.map(n => n.request)).toEqual(["4", "3", "2", "1"]);
  expect(ipc.keepNotices).toHaveBeenLastCalledWith(7, ws.notices.list, 4);
});

test("a retry acknowledges only the snapshot it sends, including after the question has been evicted", async () => {
  const ws = workspace();
  const save = deferred<void>();
  const keep = vi.mocked(ipc.keepNotices).mockReturnValueOnce(save.promise).mockRejectedValueOnce(new Error());
  vi.spyOn(ipc, "desktop").mockResolvedValue({ ...startup(ws), pendingQuestions: [ask(1), ask(2)] });
  await ws.attach();
  expect(keep).toHaveBeenCalledExactlyOnceWith(7, [expect.objectContaining({ request: "1" })], 1);
  for (let i = 0; i < 200; i++) ws.notices.add({
    name: "A", tab: 1, label: "", text: String(i), state: false, unread: false,
  });
  save.reject(new Error());
  await vi.advanceTimersByTimeAsync(0);
  expect(keep.mock.calls[1]).toEqual(keep.mock.calls[0]);
  expect(keep).toHaveBeenLastCalledWith(7, ws.notices.list, 2);
  expect(ws.notices.list).toHaveLength(200);
  expect(ws.notices.list.some(n => n.request)).toBe(false);
});

test("only a foreground ask can play the opt-in question sound, never a refresh or restored row", async () => {
  const ws = workspace();
  const play = vi.spyOn(NoticeSound.prototype, "play");
  ws.focused = true;
  ws.settings.sounds.question = true;
  ws.settings.sound_volume = 63;
  vi.spyOn(ipc, "desktop").mockResolvedValue({ ...startup(ws), pendingQuestions: [ask(1)] });
  vi.spyOn(ipc, "pendingQuestions").mockImplementation(async after => [ask(after + 1)]);
  await ws.attach();
  expect(play).not.toHaveBeenCalled();
  ws.questionsChanged(signal(2, true));
  ws.questionsChanged(null);
  await vi.advanceTimersByTimeAsync(0);
  ws.focused = false;
  ws.questionsChanged(signal(3));
  ws.focused = true;
  await vi.advanceTimersByTimeAsync(0);
  ws.settings.sounds.question = false;
  ws.questionsChanged(signal(4, true));
  await vi.advanceTimersByTimeAsync(0);
  ws.settings.sounds.question = true;
  ws.settings.enabled = false;
  ws.questionsChanged(signal(5, true));
  await vi.advanceTimersByTimeAsync(0);
  ws.settingsSaved({ ...ws.settings, enabled: true, sound_volume: 0 });
  ws.questionsChanged(signal(6, true));
  await vi.advanceTimersByTimeAsync(0);
  expect(play).toHaveBeenCalledExactlyOnceWith("question", 63);
  expect(ws.notices.list).toHaveLength(6);
  expect(ws.notices.cards).toEqual([]);
  expect(ipc.notice).not.toHaveBeenCalled();
});

test("a dedicated question is neither an OSC hint nor the text of a later wait", async () => {
  const ws = workspace();
  vi.spyOn(ipc, "desktop").mockResolvedValue({ ...startup(ws), pendingQuestions: [ask(1, 1)] });
  await ws.attach();
  const wait = {
    tab: 1, generation: 3, id: 2, name: "A", label: "", text: "", time: 102,
    state: true, status: "blocked", kind: "question", unread: true,
  } as const;
  expect(ws.notices.latestText(wait)).toBeUndefined();
  ws.notices.add({ tab: 1, generation: 3, name: "A", label: "", text: samples.body, state: false, heading: "question", unread: true });
  expect(ws.notices.questions).toHaveLength(2);
  expect(ws.notices.latestText({ ...wait, id: 3 })).toBe(samples.body);
});

test("a failed history read retries even if the live card has vanished and its setting has been turned off", async () => {
  const ws = workspace();
  ws.settings.codex_questions = true;
  vi.spyOn(ipc, "desktop").mockResolvedValue(startup(ws));
  vi.spyOn(ipc, "settings").mockResolvedValue(null);
  const read = vi.spyOn(ipc, "pendingQuestions").mockRejectedValueOnce(new Error()).mockResolvedValue([ask(1)]);
  await ws.attach();
  ws.questionsChanged(signal(1));
  ws.settings.codex_questions = false;
  await vi.advanceTimersByTimeAsync(1000);
  expect(read).toHaveBeenCalledTimes(2);
  expect(ws.notices.list).toMatchObject([{ request: "1", text: samples.body }]);
  expect(ipc.notice).not.toHaveBeenCalled();
});

test("a stale event after reload cannot replay a question, even if it has fallen out of the list", async () => {
  const ws = workspace();
  ws.focused = true;
  ws.settings.sounds.question = true;
  const play = vi.spyOn(NoticeSound.prototype, "play");
  vi.spyOn(ipc, "desktop").mockResolvedValue({ ...startup(ws), questionThrough: 3 });
  const read = vi.spyOn(ipc, "pendingQuestions").mockResolvedValue([ask(4)]);
  await ws.attach();
  ws.questionsChanged(signal(3, true));
  expect(play).not.toHaveBeenCalled();
  expect(read).not.toHaveBeenCalled();
  ws.questionsChanged(signal(4, true));
  await vi.advanceTimersByTimeAsync(0);
  expect(read).toHaveBeenCalledExactlyOnceWith(3);
  expect(play).toHaveBeenCalledExactlyOnceWith("question", 40);
  expect(ws.notices.list.map(n => n.request)).toEqual(["4"]);
});

test.each([true, false])("exit keeps delivering notifications until accepted with focus=%s", async focused => {
  const questions = [questionSamples.first, questionSamples.second] as LiveQuestion[];
  vi.spyOn(ipc, "liveQuestions").mockResolvedValue(questions);
  const reply = vi.spyOn(ipc, "replyQuestion");
  const ws = workspace();
  ws.ready = true;
  ws.focused = focused;
  ws.settings.agent_replies = true;
  ws.settings.sounds.question = true;
  await ws.questionReplies.configure(true);
  const play = vi.spyOn(NoticeSound.prototype, "play").mockImplementation(() => {});
  const tab = ws.sessions.get(ws.repeat()!)!;
  tab.event({ prompt: "A" });
  ws.repeat();
  const background = deferred<number[]>();
  const check = vi.spyOn(ipc, "background").mockReturnValue(background.promise);
  vi.spyOn(ipc, "pendingQuestions").mockImplementation(async after => [ask(after + 1)]);
  const finished = deferred<void>();
  const finish = vi.fn(() => finished.promise);
  const setLanguage = vi.spyOn(ipc, "setLanguage");
  const exit = ws.requestExit(finish);
  expect(ws.quitting).toBe(true);
  await ws.requestExit(finish);
  await ws.setLanguage(ws.locale === "en" ? "ja" : "en");
  expect(check).toHaveBeenCalledTimes(1);
  expect(setLanguage).not.toHaveBeenCalled();

  async function receive(sequence: number, text: string) {
    ws.questionsChanged(signal(sequence, true));
    tab.event({ notice: { title: samples.headings.en.ordinary, text } });
    await vi.advanceTimersByTimeAsync(0);
  }

  function expectDelivered(count: number) {
    if (focused) {
      expect(ws.notices.cards).toHaveLength(count);
      expect(play).toHaveBeenCalledTimes(count);
      expect(ipc.notice).not.toHaveBeenCalled();
    } else {
      expect(ws.notices.cards).toHaveLength(0);
      expect(play).not.toHaveBeenCalled();
      expect(ipc.notice).toHaveBeenCalledTimes(count);
    }
  }

  await receive(1, samples.body);
  expectDelivered(1);
  expect(ipc.setExitAccepted).not.toHaveBeenCalled();
  await ws.openQuestionFromNotification(questions[0]!.id);
  expect(ws.questionReplies.question).toEqual(questions[0]);
  background.resolve([tab.key.id]);
  await exit;
  expect(ws.confirm).toBeDefined();
  await receive(2, samples.other);
  expectDelivered(2);
  await ws.openQuestionFromNotification(questions[1]!.id, true);
  expect(ws.questionReplies.question).toEqual(questions[1]);
  ws.confirm = undefined;
  ws.focusAfterCancel();
  expectDelivered(2);
  expect(ipc.setExitAccepted).not.toHaveBeenCalled();
  expect(ws.questionReplies.question).toEqual(questions[1]);

  await ws.requestExit(finish);
  const accept = ws.confirm!.accept;
  ws.confirm = undefined;
  await accept();
  expect(ipc.setExitAccepted).toHaveBeenCalledExactlyOnceWith(ws.sessions.epoch, 1, true);
  await receive(3, samples.completion);
  await ws.openQuestionFromNotification(questions[0]!.id, true);
  expect(finish).toHaveBeenCalledOnce();
  expectDelivered(2);
  expect(ws.questionReplies.question).toEqual(questions[1]);
  expect(reply).not.toHaveBeenCalled();
  expect(ws.notices.list.map(row => row.request ?? row.text)).toEqual([
    "3", samples.completion, "2", samples.other, "1", samples.body,
  ]);
  finished.resolve();
});

test("Windows suppresses an unissued notification at exit without reporting failure or marking it delivered", async () => {
  const ws = workspace();
  const tab = ws.sessions.get(ws.repeat()!)!;
  const delivery = deferred<Awaited<ReturnType<typeof ipc.notice>>>();
  vi.mocked(ipc.notice).mockReturnValueOnce(delivery.promise);
  vi.spyOn(ipc, "background").mockResolvedValue([tab.key.id]);
  const finished = deferred<void>();
  const finish = vi.fn(() => finished.promise);

  tab.event({ notice: { title: samples.headings.en.ordinary, text: samples.body } });
  tab.event({ notice: { title: samples.headings.en.ordinary, text: samples.other } });
  expect(ipc.notice).toHaveBeenCalledTimes(1);
  await ws.requestExit(finish);
  const accept = ws.confirm!.accept;
  ws.confirm = undefined;
  await accept();
  delivery.resolve("suppressed");
  await vi.advanceTimersByTimeAsync(0);

  expect(finish).toHaveBeenCalledOnce();
  expect(ipc.notice).toHaveBeenCalledTimes(1);
  expect(ws.messages).toEqual([]);
  expect(ws.notices.list.map(row => row.text)).toEqual([samples.other, samples.body]);
  ws.readAllNotices();
  expect(ipc.notice).toHaveBeenCalledTimes(1);
  finished.resolve();
});

test.each(["foreground", "failed", "rejected"] as const)("failed exit resumes without replaying a %s notification", async outcome => {
  const ws = workspace();
  const tab = ws.sessions.get(ws.repeat()!)!;
  const delivery = deferred<Awaited<ReturnType<typeof ipc.notice>>>();
  vi.mocked(ipc.notice).mockReturnValueOnce(delivery.promise);
  vi.spyOn(ipc, "background").mockResolvedValue([]);
  const finished = deferred<void>();
  const finish = vi.fn(() => finished.promise);

  tab.event({ notice: { title: samples.headings.en.ordinary, text: samples.body } });
  tab.event({ notice: { title: samples.headings.en.ordinary, text: samples.other } });
  await ws.requestExit(finish);
  const accept = ws.confirm!.accept;
  ws.confirm = undefined;
  await accept();
  finished.reject("failed");
  await vi.advanceTimersByTimeAsync(0);
  expect(ws.acceptsNotifications).toBe(true);
  expect(vi.mocked(ipc.setExitAccepted).mock.calls).toEqual([[0, 1, true], [0, 2, false]]);

  if (outcome === "rejected") delivery.reject(new Error());
  else delivery.resolve(outcome);
  await vi.advanceTimersByTimeAsync(0);
  expect(ipc.notice).toHaveBeenCalledTimes(1);
  expect(ws.notices.cards).toEqual([]);
  expect(ws.messages).not.toContain(ws.words.noticesFailed);
  tab.event({ notice: { title: samples.headings.en.ordinary, text: samples.completion } });
  await vi.advanceTimersByTimeAsync(0);
  expect(ipc.notice).toHaveBeenCalledTimes(2);
  expect(ipc.notice).toHaveBeenLastCalledWith(tab.key.id, expect.objectContaining({
    lines: expect.arrayContaining([samples.completion]),
  }), expect.objectContaining({ exitSequence: 2 }));
  expect(ws.notices.list.map(row => row.text)).toEqual([samples.completion, samples.other, samples.body]);
});

test.each(["rejected", "unanswered"] as const)("a %s release uses the existing output poll until confirmed", async outcome => {
  const ws = workspace();
  const initialPoll = deferred<ArrayBuffer>();
  const retry = deferred<ArrayBuffer>();
  const release = deferred<void>();
  const poll = vi.mocked(ipc.poll).mockReturnValueOnce(initialPoll.promise)
    .mockRejectedValueOnce(new Error()).mockReturnValueOnce(retry.promise);
  const toggle = vi.mocked(ipc.setExitAccepted).mockResolvedValueOnce().mockReturnValueOnce(release.promise);
  vi.spyOn(ipc, "desktop").mockResolvedValue(startup(ws));
  vi.spyOn(ipc, "settings").mockResolvedValue(null);
  await ws.attach();
  await ws.requestExit(vi.fn().mockRejectedValue(new Error()));
  if (outcome === "rejected") release.reject(new Error());
  await vi.advanceTimersByTimeAsync(outcome === "unanswered" ? 1000 : 0);
  expect(ws.acceptsNotifications).toBe(true);
  expect(ws.messages).toContain(ws.words.noticesFailed);
  expect(toggle.mock.calls).toEqual([[7, 1, true], [7, 2, false]]);

  initialPoll.resolve(new Uint32Array([1]).buffer);
  await vi.advanceTimersByTimeAsync(100);
  expect(poll.mock.calls).toEqual([[7, 0, []], [7, 1, [], 2], [7, 1, [], 2]]);
  retry.resolve(new Uint32Array([2]).buffer);
  await vi.advanceTimersByTimeAsync(0);
  expect(poll).toHaveBeenLastCalledWith(7, 2, []);
  expect(toggle).toHaveBeenCalledTimes(2);
  if (outcome === "unanswered") release.resolve();
});

test("a failed save can be cancelled while retrying its release, and new exit discards it", async () => {
  const ws = workspace();
  const initial = deferred<ArrayBuffer>();
  const released = deferred<ArrayBuffer>();
  const poll = vi.mocked(ipc.poll).mockReturnValueOnce(initial.promise).mockReturnValueOnce(released.promise);
  const toggle = vi.mocked(ipc.setExitAccepted).mockResolvedValueOnce().mockRejectedValueOnce(new Error());
  vi.spyOn(ipc, "desktop").mockResolvedValue(startup(ws));
  await ws.attach();
  vi.mocked(ipc.save).mockRejectedValueOnce(new Error());
  const finish = vi.fn().mockResolvedValue(undefined);
  await ws.requestExit(finish);
  expect(ws.confirm).toBeDefined();
  ws.confirm = undefined;
  ws.focusAfterCancel();
  expect(finish).not.toHaveBeenCalled();

  initial.resolve(new Uint32Array([1]).buffer);
  await vi.advanceTimersByTimeAsync(0);
  expect(poll).toHaveBeenLastCalledWith(7, 1, [], 2);
  await ws.requestExit(finish);
  expect(finish).toHaveBeenCalledOnce();
  expect(toggle.mock.calls).toEqual([[7, 1, true], [7, 2, false], [7, 3, true]]);
  released.resolve(new Uint32Array([2]).buffer);
  await vi.advanceTimersByTimeAsync(0);
  expect(poll).toHaveBeenLastCalledWith(7, 2, []);
});

test.each([
  { kind: "question", focused: true }, { kind: "question", focused: false },
  { kind: "done", focused: true }, { kind: "done", focused: false },
] as const)("a buffered $kind received during exit stays in history after a failed save (foreground $focused)", async ({ kind, focused }) => {
  const ws = workspace();
  const from = ws.sessions.get(ws.repeat()!)!;
  ws.repeat();
  ws.focused = focused;
  ws.settings.sounds[kind] = true;
  const play = vi.spyOn(NoticeSound.prototype, "play").mockImplementation(() => {});
  ws.saver = new Saver(ws.sessions.epoch, ws.report);
  const save = deferred<void>();
  vi.mocked(ipc.save).mockReturnValueOnce(save.promise);
  vi.spyOn(ipc, "background").mockResolvedValue([from.key.id]);
  await ws.requestExit(vi.fn());
  const accept = ws.confirm!.accept;
  ws.confirm = undefined;
  const exiting = accept();
  await vi.advanceTimersByTimeAsync(0);
  expect(ws.acceptsNotifications).toBe(false);

  from.event({ state: "working" });
  from.event(kind === "question" ? { notice: { text: samples.question } } : { state: "done" });
  await vi.advanceTimersByTimeAsync(100);
  expect(ws.notices.list).toHaveLength(0);
  save.reject(new Error());
  await exiting;
  expect(ws.acceptsNotifications).toBe(true);
  expect(ws.confirm).toBeDefined();

  await vi.advanceTimersByTimeAsync(200);
  expect(ws.notices.list).toMatchObject([kind === "question" ? { heading: kind, text: samples.body } : { status: kind }]);
  expect.soft(ws.notices.cards).toHaveLength(0);
  expect.soft(play).not.toHaveBeenCalled();
  expect(ipc.notice).not.toHaveBeenCalled();
});

test.each(["content", "answer"] as const)("a fresh completion can keep earlier $s without sending it for summarization", async source => {
  const ws = workspace();
  const from = ws.sessions.get(ws.repeat()!)!;
  ws.settings.ai = { url: "https://example.invalid/v1", entered: true };
  ws.saver = new Saver(ws.sessions.epoch, ws.report);
  const save = deferred<void>();
  const resume = deferred<void>();
  vi.mocked(ipc.save).mockReturnValueOnce(save.promise);
  vi.mocked(ipc.setExitAccepted).mockResolvedValueOnce().mockReturnValueOnce(resume.promise);
  vi.spyOn(ipc, "background").mockResolvedValue([from.key.id]);
  from.event({ state: "working" });
  await ws.requestExit(vi.fn());
  const accept = ws.confirm!.accept;
  ws.confirm = undefined;
  const exiting = accept();
  await vi.advanceTimersByTimeAsync(0);
  save.reject(new Error());
  await vi.advanceTimersByTimeAsync(0);
  expect(ws.acceptsNotifications).toBe(false);
  from.event({ notice: { text: samples.completion, answer: source === "answer" } });
  resume.resolve();
  await exiting;

  from.event({ state: "done" });
  await vi.advanceTimersByTimeAsync(0);
  expect(ws.notices.list).toMatchObject([{ status: "done", text: samples.displayed }]);
  expect(ipc.writeNotice).not.toHaveBeenCalled();
  expect(ipc.notice).toHaveBeenCalledExactlyOnceWith(from.key.id,
    { lines: expect.arrayContaining([samples.displayed]) }, expect.objectContaining({ exitSequence: 2 }));
});

test("Windows publication retries an unconfirmed release before the idle poll returns", async () => {
  const ws = workspace();
  vi.spyOn(ipc, "desktop").mockResolvedValue(startup(ws));
  vi.mocked(ipc.setExitAccepted).mockResolvedValueOnce().mockRejectedValueOnce(new Error());
  await ws.attach();
  await ws.requestExit(vi.fn().mockRejectedValue(new Error()));
  await vi.advanceTimersByTimeAsync(0);
  const native = vi.mocked(ipc.notice).mockResolvedValueOnce({ route: "suppressed", resumed: false })
    .mockResolvedValueOnce({ route: null, resumed: true });
  const from = ws.sessions.get(ws.repeat()!)!;
  for (const text of [samples.body, samples.other, samples.completion]) {
    from.event({ notice: { title: samples.headings.en.ordinary, text } });
    await vi.advanceTimersByTimeAsync(0);
  }

  expect(ipc.poll).toHaveBeenCalledExactlyOnceWith(7, 0, []);
  expect(native.mock.calls.map(([, , context]) => context.resumeExitSequence)).toEqual([2, 2, undefined]);
  expect(native.mock.calls.map(([, notice]) => notice?.lines.at(-1))).toEqual([samples.body, samples.other, samples.completion]);
  expect(ws.notices.list).toHaveLength(3);
});

test("the separate question cannot replace a pending completion or be sent to its summary service", async () => {
  const ws = workspace();
  ws.settings.ai = { url: "https://example.invalid/v1", entered: true };
  const summary = deferred<string>();
  vi.mocked(ipc.writeNotice).mockReturnValueOnce(summary.promise);
  const tab = ws.sessions.get(ws.repeat()!)!;
  tab.event({ state: "working" });
  tab.event({ notice: { text: samples.completion, answer: true } });
  tab.event({ state: "done" });
  ws.notices.addQuestion(ask(1, tab.key.id), "A");
  summary.resolve(samples.other);
  await vi.advanceTimersByTimeAsync(0);
  expect(ipc.writeNotice).toHaveBeenCalledExactlyOnceWith(samples.completion);
  expect(ipc.notice).toHaveBeenCalledExactlyOnceWith(tab.key.id, { lines: expect.arrayContaining([samples.other]) }, expect.objectContaining({ epoch: expect.any(Number) }));
  expect(ws.notices.list).toMatchObject([{ request: "1" }, { status: "done" }]);
});

test("reply cards, ordinary questions and terminal waits keep their own accessible heading after reload", async () => {
  const ws = workspace();
  ws.notices.addQuestion(ask(1, 1), "A");
  const wait = ws.notices.add({
    tab: 1, name: "A", label: "", text: "", state: true, status: "blocked", kind: "question", unread: true,
  });
  ws.notices.showCard(wait);
  expect(ws.notices.cards[0]?.text).toBe("");
  ws.notices.add({ tab: 1, name: "A", label: "", text: samples.other, state: false, heading: "question", unread: true });
  expect(ws.notices.questions).toHaveLength(2);
  for (const locale of ["en", "ja"] as const) {
    ws.language = { preference: locale, locale };
    const { reply, ordinary } = samples.headings[locale];
    for (const reload of [false, true]) {
      if (reload) ws.notices.restore(2, JSON.parse(JSON.stringify(ws.notices.list)), 1);
      const html = render(Notices, { props: { ws } }).body;
      for (const [id, text] of [[1, reply], [2, ordinary], [3, ordinary]] as const) {
        const meta = html.split('id="notice-' + id + '-meta"')[1]?.split("</div>")[0];
        expect.soft(meta).toContain(text);
      }
      expect(html.split(reply)).toHaveLength(2);
    }
  }
});
