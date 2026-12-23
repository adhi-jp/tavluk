import { expect, test, vi } from "vitest";
import { InputQueue } from "../../src/lib/input";

const key = { id: 7, generation: 2 };

test("a held queue keeps typing and replies in order and can be cancelled", async () => {
  const send = vi.fn().mockResolvedValue(true);
  const queue = new InputQueue(2, key, send, vi.fn(), false);
  queue.push("a");
  queue.push("b");
  queue.push("reply", true);
  expect(send).not.toHaveBeenCalled();
  queue.start();
  await vi.waitFor(() => expect(send.mock.calls).toEqual([
    [2, key, "ab", false, 0], [2, key, "reply", true, 0],
  ]));
  const closed = new InputQueue(2, key, send, vi.fn(), false);
  closed.push("z");
  expect(closed.stop()).toBe(true);
  closed.start();
  expect(send).toHaveBeenCalledTimes(2);
});

test("stopping counts typing held for the prompt but ignores terminal replies", () => {
  const queue = new InputQueue(2, key, vi.fn(), vi.fn(), false);
  queue.push("reply", true);
  expect(queue.stop()).toBe(false);
  const held = new InputQueue(2, key, vi.fn(), vi.fn(), false);
  held.waitForPrompt();
  held.push("typed");
  expect(held.stop()).toBe(true);
});

test("large pastes reserve the UTF-8 tail without splitting a surrogate pair", async () => {
  const send = vi.fn().mockResolvedValue(true);
  const queue = new InputQueue(2, key, send, vi.fn());
  const prefix = "a".repeat(65535);
  queue.push(prefix + "🍵猫");
  queue.push("reply", true);
  await vi.waitFor(() => expect(send).toHaveBeenCalledTimes(3));
  expect(send.mock.calls).toEqual([
    [2, key, prefix, false, 7],
    [2, key, "🍵猫", false, 0],
    [2, key, "reply", true, 0],
  ]);
});

test("blocked paste retries in order while another tab interrupts", async () => {
  vi.useFakeTimers();
  try {
    const send = vi.fn().mockResolvedValueOnce(false).mockResolvedValue(true);
    const a = new InputQueue(3, key, send, error => { throw error; });
    const b = new InputQueue(3, { ...key, id: 9 }, send, error => { throw error; });
    a.push("paste");
    a.push("a");
    a.push("b");
    a.push("\x1b[c", true);
    b.push("\x03");
    await vi.runAllTimersAsync();
    expect(send.mock.calls).toEqual([
      [3, key, "paste", false, 0], [3, { ...key, id: 9 }, "\x03", false, 0],
      [3, key, "paste", false, 0], [3, key, "ab", false, 0], [3, key, "\x1b[c", true, 0],
    ]);
  } finally {
    vi.useRealTimers();
  }
});

test("closing cancels pending clipboard data and queued keys", async () => {
  const send = vi.fn();
  const q = new InputQueue(4, key, send, vi.fn());
  q.push(Promise.resolve("contents"));
  q.push("z");
  q.stop();
  await Promise.resolve();
  expect(send).not.toHaveBeenCalled();
});
