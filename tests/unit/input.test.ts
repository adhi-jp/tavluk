import { expect, test, vi } from "vitest";
import { InputQueue } from "../../src/lib/input";
import { deferred } from "./deferred";
import fixture from "../fixtures/input.json";

const key = { id: 7, generation: 2 };

test("a held queue keeps typing and replies in order and can be cancelled", async () => {
  const send = vi.fn().mockResolvedValue(true);
  const queue = new InputQueue(2, key, send, vi.fn(), false);
  queue.push("a");
  queue.push("b");
  queue.push(fixture.queue.terminalReply, true);
  expect(send).not.toHaveBeenCalled();
  queue.start();
  await vi.waitFor(() => expect(send.mock.calls).toEqual([
    [2, key, "ab", false, 0], [2, key, fixture.queue.terminalReply, true, 0],
  ]));
  const closed = new InputQueue(2, key, send, vi.fn(), false);
  closed.push("z");
  expect(closed.stop()).toBe(true);
  closed.start();
  expect(send).toHaveBeenCalledTimes(2);
});

test("merged keys keep the last Enter mark and retry as a single packet", async () => {
  vi.useFakeTimers();
  try {
    const send = vi.fn().mockResolvedValueOnce(false).mockResolvedValue(true);
    const queue = new InputQueue(2, key, send, vi.fn(), false);
    const accepted = vi.fn();
    queue.push("x");
    queue.push("y", false, false, accepted);
    queue.push("\r", false, true);
    queue.push(fixture.queue.terminalReply, true);
    queue.push("\r", false, true);
    queue.push("z");
    queue.start();
    await vi.runAllTimersAsync();
    expect(accepted).toHaveBeenCalledOnce();
    expect(send.mock.calls).toEqual([
      [2, key, "xy\r", false, 0, undefined, true],
      [2, key, "xy\r", false, 0, undefined, true],
      [2, key, fixture.queue.terminalReply, true, 0],
      [2, key, "\rz", false, 0],
    ]);
  } finally {
    vi.useRealTimers();
  }
});

test("merged keys are acknowledged through each accepted chunk, never after stop", async () => {
  const tail = deferred<boolean>();
  const send = vi.fn().mockResolvedValueOnce(true).mockReturnValueOnce(tail.promise);
  const queue = new InputQueue(2, key, send, vi.fn(), false);
  const first = vi.fn(), second = vi.fn();
  queue.push("x".repeat(65534));
  queue.push("a", false, false, first);
  queue.push("\x1b[1;2D", false, false, second);
  queue.start();
  await vi.waitFor(() => expect(send).toHaveBeenCalledTimes(2));
  expect(first).toHaveBeenCalledOnce();
  expect(second).not.toHaveBeenCalled();
  queue.stop();
  tail.resolve(true);
  await tail.promise;
  await Promise.resolve();
  expect(second).not.toHaveBeenCalled();
});

test("stopping counts typing held for the prompt but ignores terminal replies", () => {
  const queue = new InputQueue(2, key, vi.fn(), vi.fn(), false);
  queue.push(fixture.queue.terminalReply, true);
  expect(queue.stop()).toBe(false);
  const held = new InputQueue(2, key, vi.fn(), vi.fn(), false);
  held.waitForPrompt();
  held.push(fixture.queue.heldTyping);
  expect(held.stop()).toBe(true);
});

test("large pastes reserve the UTF-8 tail without splitting a surrogate pair", async () => {
  const send = vi.fn().mockResolvedValue(true);
  const queue = new InputQueue(2, key, send, vi.fn());
  const prefix = "a".repeat(65535);
  queue.push(prefix + fixture.queue.multibyteTail);
  queue.push(fixture.queue.terminalReply, true);
  await vi.waitFor(() => expect(send).toHaveBeenCalledTimes(3));
  expect(send.mock.calls).toEqual([
    [2, key, prefix, false, 7],
    [2, key, fixture.queue.multibyteTail, false, 0],
    [2, key, fixture.queue.terminalReply, true, 0],
  ]);
});

test("one framed paste keeps its flag on every chunk and retry", async () => {
  vi.useFakeTimers();
  try {
    const send = vi.fn().mockResolvedValueOnce(false).mockResolvedValue(true);
    const queue = new InputQueue(2, key, send, vi.fn());
    const first = "\x1b[200~" + "x".repeat(65528) + "\r\t";
    const last = fixture.queue.multibyteTail + "\x1b[201~";
    const remaining = new TextEncoder().encode(last).length;
    queue.paste(async () => ({ data: first + last, bracketed: true }));
    queue.push("\r");
    await vi.runAllTimersAsync();
    expect(Reflect.get(queue, "deciding")).toBeFalsy();
    expect(send.mock.calls).toEqual([
      [2, key, first, false, remaining, true],
      [2, key, first, false, remaining, true],
      [2, key, last, false, 0, true],
      [2, key, "\r", false, 0],
    ]);
  } finally {
    vi.useRealTimers();
  }
});

test("a decided framed paste stays separate while a reply is in flight", async () => {
  const send = vi.fn().mockResolvedValue(true);
  const reply = deferred<boolean>();
  const paste = deferred<{ data: string; bracketed: boolean }>();
  send.mockReturnValueOnce(reply.promise);
  const queue = new InputQueue(2, key, send, vi.fn());
  queue.paste(() => paste.promise);
  queue.push(fixture.queue.terminalReply, true);
  const framed = "\x1b[200~\r\t\x1b[201~";
  paste.resolve({ data: framed, bracketed: true });
  await paste.promise;
  queue.push("\r");
  reply.resolve(true);
  await vi.waitFor(() => expect(send.mock.calls).toEqual([
    [2, key, fixture.queue.terminalReply, true, 0],
    [2, key, framed, false, 0, true],
    [2, key, "\r", false, 0],
  ]));
});

test("a decided unframed paste cannot inherit the mark from a following Enter", async () => {
  const send = vi.fn().mockResolvedValue(true);
  const reply = deferred<boolean>();
  const paste = deferred<{ data: string }>();
  send.mockReturnValueOnce(reply.promise);
  const queue = new InputQueue(2, key, send, vi.fn());
  queue.paste(() => paste.promise);
  queue.push(fixture.queue.terminalReply, true);
  paste.resolve({ data: "\r" });
  await paste.promise;
  queue.push("\r", false, true);
  reply.resolve(true);
  await vi.waitFor(() => expect(send.mock.calls).toEqual([
    [2, key, fixture.queue.terminalReply, true, 0],
    [2, key, "\r", false, 0],
    [2, key, "\r", false, 0, undefined, true],
  ]));
});

test("no part of a split input packet carries an Enter mark", async () => {
  const send = vi.fn().mockResolvedValue(true);
  const queue = new InputQueue(2, key, send, vi.fn(), false);
  const first = "x".repeat(65536);
  queue.push(first + "y");
  queue.push("\r", false, true);
  queue.start();
  await vi.waitFor(() => expect(send.mock.calls).toEqual([
    [2, key, first, false, 2],
    [2, key, "y\r", false, 0],
  ]));
});

test("direct input and malformed or nested paste frames carry no flag", async () => {
  const send = vi.fn().mockResolvedValue(true);
  const queue = new InputQueue(2, key, send, vi.fn());
  const framed = "\x1b[200~\r\t\x1b[201~";
  const nested = "\x1b[200~" + framed + "\x1b[201~";
  const incomplete = "\x1b[200~\r\t";
  queue.push(framed);
  queue.paste(async () => ({ data: nested, bracketed: true }));
  queue.paste(async () => ({ data: incomplete, bracketed: true }));
  queue.push(framed, true);
  await vi.waitFor(() => expect(send.mock.calls).toEqual([
    [2, key, framed, false, 0],
    [2, key, framed, true, 0],
    [2, key, nested, false, 0],
    [2, key, incomplete, false, 0],
  ]));
});

test("blocked paste retries in order while another tab interrupts", async () => {
  vi.useFakeTimers();
  try {
    const send = vi.fn().mockResolvedValueOnce(false).mockResolvedValue(true);
    const a = new InputQueue(3, key, send, error => { throw error; });
    const b = new InputQueue(3, { ...key, id: 9 }, send, error => { throw error; });
    a.push(fixture.queue.blockedPaste);
    a.push("a");
    a.push("b");
    a.push("\x1b[c", true);
    b.push("\x03");
    await vi.runAllTimersAsync();
    expect(send.mock.calls).toEqual([
      [3, key, fixture.queue.blockedPaste, false, 0], [3, { ...key, id: 9 }, "\x03", false, 0],
      [3, key, fixture.queue.blockedPaste, false, 0], [3, key, "ab", false, 0], [3, key, "\x1b[c", true, 0],
    ]);
  } finally {
    vi.useRealTimers();
  }
});

test("closing cancels pending clipboard data and queued keys", async () => {
  const send = vi.fn();
  const q = new InputQueue(4, key, send, vi.fn());
  q.paste(async () => ({ data: fixture.clipboard.cancelledContents }));
  q.push("z");
  q.stop();
  await new Promise(resolve => setTimeout(resolve));
  expect(send).not.toHaveBeenCalled();
});

function sending() {
  const send = vi.fn().mockResolvedValue(true);
  return { send, sent: () => send.mock.calls.map(call => [call[2], call[3]]) };
}

test("keys wait for the answer to a paste while replies of the terminal pass", async () => {
  const { send, sent } = sending();
  const queue = new InputQueue(1, key, send, vi.fn());
  const answer = deferred<{ data: string } | undefined>();
  queue.paste(() => answer.promise);
  queue.push("\r");
  queue.push(fixture.clipboard.firstReply, true);
  await vi.waitFor(() => expect(sent()).toEqual([[fixture.clipboard.firstReply, true]]));
  queue.push(fixture.clipboard.secondReply, true);
  await vi.waitFor(() => expect(sent()).toEqual([[fixture.clipboard.firstReply, true], [fixture.clipboard.secondReply, true]]));
  answer.resolve({ data: fixture.clipboard.acceptedText });
  await vi.waitFor(() => expect(sent().slice(2)).toEqual([[fixture.clipboard.acceptedText, false], ["\r", false]]));
});

test.each(["refused", "unreadable"])("a %s paste takes the keys and pastes behind it along, but no reply", async reason => {
  const { send, sent } = sending();
  const report = vi.fn();
  const queue = new InputQueue(1, key, send, report);
  const answer = deferred<{ data: string } | undefined>();
  const second = vi.fn().mockResolvedValue({ data: fixture.clipboard.discardedText });
  queue.push(fixture.clipboard.beforePrompt);
  queue.paste(() => answer.promise);
  queue.push("\r");
  queue.paste(second);
  if (reason === "refused") answer.resolve(undefined);
  else answer.reject(fixture.clipboard.readFailure);
  await new Promise(resolve => setTimeout(resolve));
  queue.push(fixture.queue.terminalReply, true);
  queue.push(fixture.clipboard.afterPrompt);
  await vi.waitFor(() => expect(sent()).toEqual([[fixture.clipboard.beforePrompt, false], [fixture.queue.terminalReply, true], [fixture.clipboard.afterPrompt, false]]));
  expect(second).not.toHaveBeenCalled();
  expect(report.mock.calls).toEqual(reason === "refused" ? [] : [[fixture.clipboard.readFailure]]);
});

test("a paste is decided when its turn comes, not while earlier input or the first prompt is awaited", async () => {
  const { send, sent } = sending();
  const accepted = deferred<boolean>();
  send.mockReturnValueOnce(accepted.promise);
  const queue = new InputQueue(1, key, send, vi.fn());
  const paste = vi.fn().mockResolvedValue({ data: fixture.clipboard.acceptedText });
  queue.push(fixture.clipboard.earlierText);
  queue.paste(paste);
  await new Promise(resolve => setTimeout(resolve));
  expect(paste).not.toHaveBeenCalled();
  accepted.resolve(true);
  await vi.waitFor(() => expect(sent()).toEqual([[fixture.clipboard.earlierText, false], [fixture.clipboard.acceptedText, false]]));

  queue.waitForPrompt();
  queue.paste(paste);
  queue.push("x");
  await new Promise(resolve => setTimeout(resolve));
  expect(paste).toHaveBeenCalledOnce();
  queue.release("claude");
  await vi.waitFor(() => expect(sent().slice(2)).toEqual([["claude\r", false], [fixture.clipboard.acceptedText, false], ["x", false]]));
  expect(send.mock.calls[2]).toEqual([1, key, "claude\r", false, 0]);
});
