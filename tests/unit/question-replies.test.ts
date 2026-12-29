import { render } from "svelte/server";
import { expect, test, vi } from "vitest";
import QuestionRepliesCard from "../../src/components/QuestionReplies.svelte";
import { Workspace } from "../../src/lib/workspace.svelte";
import { messages } from "../../src/lib/language";
import { QuestionReplies, questionText, submitsReply, validReplyText, type Draft, type LiveQuestion,
  type QuestionAnswer, type ReplyOutcome } from "../../src/lib/question-replies.svelte";
import fixture from "../fixtures/question-replies.json";
import { deferred } from "./deferred";

const first = fixture.first as LiveQuestion;
const second = fixture.second as LiveQuestion;
const text = fixture.text as Draft;
const choice = fixture.choice as Draft;
const badChoice = fixture.badChoice as Draft;
const status = fixture.result as { accepted: "accepted"; invalid: "invalid" };

function setup(...pending: LiveQuestion[]) {
  let now = 0;
  const fetch = vi.fn<() => Promise<LiveQuestion[]>>().mockResolvedValue(pending);
  const reply = vi.fn<(id: string, answer: QuestionAnswer) => Promise<ReplyOutcome>>().mockResolvedValue(status.accepted);
  const replies = new QuestionReplies(fetch, reply, () => now);
  const advance = (elapsed: number) => { now += elapsed; replies.expire(); };
  return { replies, fetch, reply, advance };
}

test("requests wait for an explicit open and an unsent draft stays with its original question", async () => {
  const { replies, fetch, reply } = setup(first, second);
  await replies.refresh();
  expect(fetch).not.toHaveBeenCalled();

  await replies.configure(true);
  expect(replies.visible).toBe(false);
  expect(replies.pending.map(card => card.question)).toEqual([first, second]);
  replies.open();
  expect(replies.question).toEqual(first);
  expect(replies.remaining).toBe(fixture.remaining.initial);
  replies.compose(first.id, text);
  replies.close();
  expect(replies.visible).toBe(false);

  replies.open(second.id);
  expect(replies.draft).toBeUndefined();
  expect(replies.remaining).toBe(fixture.remaining.afterSwitch);
  replies.open(first.id);
  expect(replies.draft).toEqual(text);
  expect(reply).not.toHaveBeenCalled();
});

test("choice and free text replace each other, and a double click dispatches a single answer", async () => {
  const { replies, fetch, reply } = setup(first, second);
  const receipt = deferred<ReplyOutcome>();
  reply.mockReturnValueOnce(receipt.promise);
  await replies.configure(true);
  replies.open();
  replies.compose(first.id, badChoice);
  expect(replies.canSend).toBe(false);
  replies.compose(first.id, text);
  replies.compose(first.id, choice);
  expect(replies.draft).toEqual(choice);
  expect(replies.canSend).toBe(true);

  const sending = replies.send(first.id);
  expect(replies.state).toBe(fixture.result.sending);
  await replies.send(first.id);
  expect(reply).toHaveBeenCalledExactlyOnceWith(first.id, fixture.choice);

  replies.open(second.id);
  replies.compose(second.id, text);
  fetch.mockResolvedValue([second]);
  receipt.resolve(status.accepted);
  await sending;
  await replies.refresh();
  expect(replies.question).toEqual(second);
  expect(replies.draft).toEqual(text);
  await replies.send(first.id);
  expect(reply).toHaveBeenCalledOnce();
  await replies.send(second.id);
  expect(reply).toHaveBeenLastCalledWith(second.id, fixture.text);
});

test("an accepted reply stays reserved until the native channel reconciles delivery", async () => {
  const { replies, fetch, reply } = setup(first);
  await replies.configure(true);
  replies.open();
  replies.compose(first.id, choice);
  await replies.send(first.id);
  expect(replies.state).toBe(fixture.result.sending);
  expect(replies.draft).toBeUndefined();
  await replies.send(first.id);
  expect(reply).toHaveBeenCalledOnce();

  fetch.mockResolvedValue([{ ...first, state: "unknown" }]);
  await replies.refresh();
  expect(replies.state).toBe(fixture.result.unknown);
  fetch.mockResolvedValue([]);
  await replies.refresh();
  expect(replies.state).toBe(fixture.result.unknown);
});

test("a rejected unsent answer keeps its draft across refreshing, closing and reopening", async () => {
  const { replies, fetch, reply } = setup(first);
  await replies.configure(true);
  replies.open();
  replies.compose(first.id, text);
  reply.mockResolvedValueOnce(status.invalid);
  fetch.mockRejectedValueOnce(fixture.transportError);

  await replies.send(first.id);
  expect(replies.state).toBe(fixture.result.invalid);
  expect(replies.failed).toBe(true);
  await replies.send(first.id);
  expect(reply).toHaveBeenCalledOnce();

  replies.close();
  await replies.openFromNotification(first.id);
  expect(replies.draft).toEqual(text);
  expect(replies.canSend).toBe(true);
  await replies.send(first.id);
  expect(reply).toHaveBeenCalledTimes(2);
});

test("a terminal release works during a failed refresh and clears the draft", async () => {
  const { replies, fetch, reply } = setup(first);
  await replies.configure(true);
  replies.open();
  replies.compose(first.id, text);
  fetch.mockRejectedValueOnce(fixture.transportError);
  await replies.refresh();
  fetch.mockResolvedValue([]);
  await replies.send(first.id, true);

  expect(reply).toHaveBeenCalledExactlyOnceWith(first.id, fixture.terminal);
  expect(replies.state).toBe(fixture.result.terminal);
  expect(replies.draft).toBeUndefined();
  expect(replies.pending).toEqual([]);
});

test("expiry bars submission even before a poll removes the question", async () => {
  const { replies, fetch, reply, advance } = setup(first, second);
  await replies.configure(true);
  replies.open();
  replies.compose(first.id, text);
  advance(first.remaining_ms);

  expect(replies.remaining).toBe(fixture.remaining.expired);
  expect(replies.state).toBe(fixture.result.stale);
  expect(replies.draft).toBeUndefined();
  await replies.send(first.id);
  await replies.send(first.id, true);
  expect(reply).not.toHaveBeenCalled();

  fetch.mockResolvedValue([first]);
  await replies.refresh();
  expect(replies.pending).toEqual([]);
  expect(replies.state).toBe(fixture.result.stale);
});

test("native activation reloads the exact request and cannot open a resolved or missing request for sending", async () => {
  const { replies, fetch, reply } = setup(first, second);
  await replies.openFromNotification(second.id);
  await replies.configure(true);
  expect(replies.question).toEqual(second);
  replies.compose(second.id, text);

  fetch.mockResolvedValue([first]);
  await replies.openFromNotification(second.id);
  expect(replies.state).toBe(fixture.result.stale);
  expect(replies.draft).toBeUndefined();
  await replies.send(second.id);
  await replies.openFromNotification(fixture.missing);
  expect(replies.question).toBeUndefined();
  expect(replies.state).toBe(fixture.result.stale);
  await replies.send(fixture.missing);
  expect(reply).not.toHaveBeenCalled();
});

test("a changed generation or conversation cannot inherit the previous question's draft", async () => {
  const { replies, fetch, reply } = setup(first);
  await replies.configure(true);
  replies.open();
  replies.compose(first.id, text);
  fetch.mockResolvedValue([{ ...first, generation: second.generation, conversation: second.conversation }]);
  await replies.refresh();

  expect(replies.state).toBe(fixture.result.stale);
  expect(replies.draft).toBeUndefined();
  await replies.send(first.id);
  expect(reply).not.toHaveBeenCalled();
});

test("uncertain dispatch cannot be retried even if the next snapshot reports waiting", async () => {
  const { replies, fetch, reply } = setup(first);
  reply.mockRejectedValueOnce(fixture.transportError);
  await replies.configure(true);
  replies.open();
  replies.compose(first.id, text);
  await replies.send(first.id);
  await replies.refresh();
  expect(replies.state).toBe(fixture.result.unknown);
  expect(replies.draft).toBeUndefined();

  replies.close();
  await replies.openFromNotification(first.id);
  replies.compose(first.id, choice);
  await replies.send(first.id);
  expect(reply).toHaveBeenCalledOnce();

  fetch.mockResolvedValue([second]);
  await replies.refresh();
  replies.open(second.id);
  expect(replies.state).toBe(fixture.result.waiting);
});

test("a stale dispatch result cannot hide uncertainty already reported by the native channel", async () => {
  const { replies, fetch, reply } = setup(first);
  const receipt = deferred<ReplyOutcome>();
  reply.mockReturnValueOnce(receipt.promise);
  await replies.configure(true);
  replies.open();
  replies.compose(first.id, text);
  const sending = replies.send(first.id);
  fetch.mockResolvedValue([{ ...first, state: "unknown" }]);
  await replies.refresh();
  receipt.resolve(fixture.result.stale as "stale");
  await sending;
  expect(replies.state).toBe(fixture.result.unknown);
  await replies.send(first.id);
  expect(reply).toHaveBeenCalledOnce();
});

test("a native dispatch that is still sending or unknown prevents a second dispatch", async () => {
  const { replies, fetch, reply } = setup(first);
  await replies.configure(true);
  replies.open();
  replies.compose(first.id, choice);
  for (const state of ["sending", "unknown"] as const) {
    fetch.mockResolvedValue([{ ...first, state }]);
    await replies.refresh();
    expect(replies.state).toBe(fixture.result[state]);
    await replies.send(first.id);
  }
  expect(reply).not.toHaveBeenCalled();
});

test("question display preserves line breaks and exposes invisible formatting controls", () => {
  expect(questionText(fixture.display.input)).toBe(fixture.display.output);
});

test("Enter sends a reply, but not the Enter that ends an IME conversion", () => {
  const press = (key: string, isComposing = false, keyCode = 13) => submitsReply({ key, isComposing, keyCode });
  expect(press("Enter")).toBe(true);
  expect(press("Enter", true)).toBe(false);
  expect(press("Enter", false, 229)).toBe(false);
  expect(press("a", false, 65)).toBe(false);
});

test("free text accepts Unicode code points and rejects blank or multiline answers and controls", () => {
  const { invalid, unicode, validLength, invalidLength } = fixture.textCases;
  for (const text of invalid) expect(validReplyText(text)).toBe(false);
  expect(validReplyText(unicode.repeat(validLength))).toBe(true);
  expect(validReplyText(unicode.repeat(invalidLength))).toBe(false);
});

test.each(["en", "ja"] as const)("question controls use the %s catalog", locale => {
  const words = messages[locale];
  const expected = fixture.localized[locale];
  expect(words.questionPending([first, second].length)).toBe(expected.pending);
  expect(words.questionTime(fixture.remaining.initial)).toBe(expected.remaining);
  expect(words.questionListItem(words.reviewTab(first.tab), first.question)).toBe(expected.source);
  expect(words.questionStates.unknown).toBe(expected.unknown);
});

test("a queued answer without native confirmation stays unknown when the question disappears", async () => {
  const { replies, fetch, reply } = setup(first);
  await replies.configure(true);
  replies.open();
  replies.compose(first.id, choice);
  fetch.mockResolvedValue([]);
  await replies.send(first.id);
  await replies.refresh();

  expect(replies.state).toBe("unknown");
  expect(replies.selectedPendingId).toBeUndefined();
  fetch.mockResolvedValue([first]);
  await replies.refresh();
  await replies.send(first.id);
  expect(replies.state).toBe("unknown");
  expect(reply).toHaveBeenCalledOnce();
});

test.each(["expiry", "disappearance"] as const)("a reloaded sending question becomes uncertain after %s", async end => {
  const { replies, fetch, reply, advance } = setup({ ...first, state: "sending" });
  await replies.configure(true);
  replies.open();
  expect(replies.state).toBe("sending");

  if (end === "expiry") advance(first.remaining_ms);
  else {
    fetch.mockResolvedValue([]);
    await replies.refresh();
  }
  expect(replies.state).toBe("unknown");
  await replies.send(first.id);
  expect(reply).not.toHaveBeenCalled();
});

test.each([
  { agent: "claude", state: "confirmed", result: "accepted" },
  { agent: "codex", state: "returned", result: "returned" },
] as const)("$agent's $state delivery survives an ambiguous IPC result, expiry and removal", async ({ agent, state, result }) => {
  const question = { ...first, agent };
  const { replies, fetch, reply, advance } = setup(question);
  const receipt = deferred<ReplyOutcome>();
  reply.mockReturnValueOnce(receipt.promise);
  await replies.configure(true);
  replies.open();
  replies.compose(question.id, choice);
  const sending = replies.send(question.id);
  fetch.mockResolvedValue([{ ...question, state }]);
  await replies.refresh();

  expect(replies.state).toBe(result);
  expect(replies.pending).toEqual([]);
  expect(replies.selectedPendingId).toBeUndefined();
  receipt.reject(fixture.transportError);
  await sending;
  fetch.mockResolvedValue([{ ...question, state: "unknown" }]);
  await replies.refresh();
  expect(replies.state).toBe(result);
  await replies.send(question.id);
  await replies.send(question.id, true);
  expect(reply).toHaveBeenCalledOnce();

  advance(question.remaining_ms);
  fetch.mockResolvedValue([]);
  await replies.refresh();
  expect(replies.state).toBe(result);
  expect(replies.draft).toBeUndefined();
});

test("question-replies.explicit-open-preserves-drafts-and-composition", async () => {
  const { replies, reply } = setup(first, second);
  await replies.configure(true);
  replies.open(first.id);
  replies.compose(first.id, text);
  replies.composing = first.id;
  await replies.openFromNotification(second.id, true);
  expect(replies.question).toEqual(first);
  expect(replies.draft).toEqual(text);

  replies.composing = undefined;
  await replies.openFromNotification(second.id, true);
  expect(replies.question).toEqual(second);
  expect(replies.draft).toBeUndefined();
  await replies.openFromNotification(first.id, true);
  expect(replies.draft).toEqual(text);
  expect(reply).not.toHaveBeenCalled();
});

test("a Windows selection received before setup takes priority over an automatic open", async () => {
  const { replies, reply } = setup(first, second);
  const ws = new Workspace();
  ws.questionReplies = replies;
  void ws.openQuestionFromNotification(first.id, true);
  void ws.openQuestionFromNotification(second.id);
  ws.settings.agent_replies = true;
  ws.ready = true;
  await replies.configure(true);

  expect(replies.question).toEqual(first);
  expect(replies.pending.map(card => card.question)).toEqual([first, second]);
  expect(reply).not.toHaveBeenCalled();
});

test("the latest Windows selection takes priority while the question list is loading", async () => {
  const { replies, fetch, reply } = setup(first, second);
  const initial = deferred<LiveQuestion[]>();
  const current = deferred<LiveQuestion[]>();
  fetch.mockReturnValueOnce(initial.promise).mockReturnValueOnce(current.promise);
  const configured = replies.configure(true);
  void replies.openFromNotification(first.id, true);
  void replies.openFromNotification(second.id);
  initial.resolve([]);
  await Promise.resolve();
  expect(replies.state).toBe("loading");
  void replies.openFromNotification(second.id, true);
  void replies.openFromNotification(first.id);
  current.resolve([first, second]);
  await configured;

  expect(replies.question).toEqual(second);
  expect(replies.pending.map(card => card.question)).toEqual([first, second]);
  expect(reply).not.toHaveBeenCalled();
});

test("a failed question read keeps the Windows selection through an automatic open and retry", async () => {
  const { replies, fetch, reply } = setup(first, second);
  fetch.mockRejectedValueOnce(fixture.transportError);
  void replies.openFromNotification(first.id, true);
  await replies.configure(true);
  expect(replies.failed).toBe(true);
  await replies.send(first.id, true);
  await replies.openFromNotification(second.id);

  expect(replies.question).toEqual(first);
  expect(replies.pending.map(card => card.question)).toEqual([first, second]);
  expect(reply).not.toHaveBeenCalled();
});

test("a Windows selection made before setup is discarded if replies are disabled", async () => {
  const { replies, fetch, reply } = setup(first);
  void replies.openFromNotification(first.id, true);
  await replies.configure(false);
  void replies.openFromNotification(first.id, true);
  expect(fetch).not.toHaveBeenCalled();
  await replies.configure(true);

  expect(replies.visible).toBe(false);
  expect(replies.pending.map(card => card.question)).toEqual([first]);
  expect(reply).not.toHaveBeenCalled();
});

test("a missing Windows selection cannot send and releases the card for the next automatic open", async () => {
  const { replies, fetch, reply } = setup(second);
  void replies.openFromNotification(fixture.missing, true);
  await replies.configure(true);
  expect(replies.state).toBe("stale");
  await replies.send(fixture.missing);
  await replies.send(fixture.missing, true);

  fetch.mockResolvedValueOnce([{ ...first, id: fixture.missing }, second]);
  await replies.refresh();
  expect(replies.state).toBe("stale");
  await replies.send(fixture.missing, true);
  await replies.openFromNotification(second.id);

  expect(replies.question).toEqual(second);
  expect(reply).not.toHaveBeenCalled();
});

test.each(["closed", "expired", "resolved"] as const)("a %s Windows selection allows the next automatic open", async end => {
  const { replies, fetch, reply, advance } = setup(second, first);
  await replies.configure(true);
  await replies.openFromNotification(second.id, true);
  if (end === "closed") replies.close();
  else if (end === "expired") {
    replies.composing = second.id;
    advance(second.remaining_ms);
  }
  else {
    fetch.mockResolvedValue([{ ...second, state: "confirmed" }, first]);
    await replies.refresh();
  }
  await replies.openFromNotification(first.id);

  expect(replies.question).toEqual(first);
  expect(reply).not.toHaveBeenCalled();
});

test("a different notification leaves the open answer and its draft in place", async () => {
  const { replies, fetch } = setup(first);
  await replies.configure(true);
  replies.open();
  replies.compose(first.id, text);
  fetch.mockResolvedValue([first, second]);
  await replies.openFromNotification(second.id);

  expect(replies.question).toEqual(first);
  expect(replies.draft).toEqual(text);
  expect(replies.selectedPendingId).toBe(first.id);
  expect(replies.pending.map(card => card.question)).toEqual([first, second]);
});

test("a read failure preserves an unsent draft and bars sending until a successful retry", async () => {
  const { replies, fetch, reply } = setup(first);
  fetch.mockRejectedValueOnce(fixture.transportError);
  await replies.configure(true);
  expect(replies.failed).toBe(true);
  expect(replies.pending).toEqual([]);
  replies.open();
  expect(replies.state).toBeUndefined();

  await replies.refresh();
  replies.open(first.id);
  replies.compose(first.id, text);
  fetch.mockRejectedValueOnce(fixture.transportError);
  await replies.refresh();
  expect(replies.state).toBe("waiting");
  expect(replies.failed).toBe(true);
  expect(replies.draft).toEqual(text);
  await replies.send(first.id);
  expect(reply).not.toHaveBeenCalled();
  await replies.refresh();
  expect(replies.canSend).toBe(true);
});

test.each(["unknown", "invalid"] as const)("the card shows a %s reply outcome alongside a failed refresh", async outcome => {
  const { replies, fetch, reply } = setup(first);
  const ws = new Workspace();
  ws.questionReplies = replies;
  await replies.configure(true);
  replies.open();
  replies.compose(first.id, text);
  reply.mockResolvedValueOnce(outcome);
  fetch.mockRejectedValueOnce(fixture.transportError);
  await replies.send(first.id);

  const { body } = render(QuestionRepliesCard, { props: { ws } });
  expect(body).toContain(ws.words.questionStates[outcome]);
  expect(body).toContain(ws.words.questionReadFailed);
  expect(body).toContain(ws.words.reviewRetry);
});

test.each(["en", "ja"] as const)("a Codex question explains terminal dismissal in %s", async locale => {
  const question = { ...second, agent: "codex" } as const;
  const { replies, fetch, reply } = setup(question);
  const ws = new Workspace();
  ws.language = { preference: locale, locale };
  ws.questionReplies = replies;
  const entry = { id: question.tab, name: ws.words.reviewTab(question.tab), shell: "pwsh", directory: "~" } as const;
  ws.current.tabs.push(entry);
  ws.sessions.start(entry, {
    key: { id: question.tab, generation: question.generation }, shell: entry.shell, modes: "", exited: false, state: "working",
  });
  await replies.configure(true);
  replies.open();

  const waiting = render(QuestionRepliesCard, { props: { ws } }).body;
  expect(waiting).toContain(ws.words.questionCodexNote);
  expect(waiting).toContain(ws.words.questionCodexUseTerminal);
  expect(waiting).toContain(ws.words.questionReplyText);
  for (const option of question.options) {
    expect(waiting).toContain(option.label);
    expect(waiting).toContain(option.description);
  }

  fetch.mockResolvedValue([]);
  await replies.send(question.id, true);
  expect(reply).toHaveBeenCalledExactlyOnceWith(question.id, fixture.terminal);
  const closed = render(QuestionRepliesCard, { props: { ws } }).body;
  expect(closed).toContain(ws.words.questionCodexTerminal);
  expect(closed).not.toContain(ws.words.questionStates.terminal);
});

test("the card shows the Codex tool return message without claiming receipt", async () => {
  const { replies } = setup({ ...second, agent: "codex", state: "returned" });
  const ws = new Workspace();
  ws.questionReplies = replies;
  await replies.configure(true);
  replies.open(second.id);

  const { body } = render(QuestionRepliesCard, { props: { ws } });
  expect(body).toContain(ws.words.questionStates.returned);
  expect(body).not.toContain(ws.words.questionStates.accepted);
  expect(body).not.toContain(ws.words.questionSend);
});

test("the first read failure shows a refresh launcher even with no pending questions", async () => {
  const { replies, fetch } = setup();
  const ws = new Workspace();
  ws.questionReplies = replies;
  fetch.mockRejectedValueOnce(fixture.transportError);
  await replies.configure(true);

  const { body } = render(QuestionRepliesCard, { props: { ws } });
  expect(body).toContain(ws.words.questionRetry);
  expect(body).toContain('aria-expanded="false"');
});
