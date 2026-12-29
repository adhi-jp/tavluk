import { expect, test, vi } from "vitest";
import { decode, Stream } from "../../src/lib/stream";
import { Profiling } from "../../src/lib/profiling.svelte";
import { ipc } from "../../src/lib/ipc";
import { messages } from "../../src/lib/language";
import fixture from "../fixtures/stream.json";

function packet(batch: number, frames: [number, number[]][]) {
  const data = new ArrayBuffer(4 + frames.reduce((n, [, bytes]) => n + 13 + bytes.length, 0));
  const view = new DataView(data);
  view.setUint32(0, batch, true);
  let i = 4;
  for (const [kind, bytes] of frames) {
    view.setUint32(i, 300, true);
    view.setUint32(i + 4, 2, true);
    view.setUint8(i + 8, kind);
    view.setUint32(i + 9, bytes.length, true);
    new Uint8Array(data, i + 13, bytes.length).set(bytes);
    i += 13 + bytes.length;
  }
  return data;
}

const key = { id: 300, generation: 2 };

test("identical input gets distinct serials before Tauri can retry an invocation", async () => {
  const invoke = vi.fn().mockResolvedValue(true);
  vi.stubGlobal("window", { __TAURI_INTERNALS__: { invoke } });
  try {
    await ipc.input(5, key, "x", false);
    await ipc.input(5, key, "x", false);
    const [first, second] = invoke.mock.calls.map(([, args]) => args.options.serial);
    expect(Number.isSafeInteger(first)).toBe(true);
    expect(second).toBeGreaterThan(first);
  } finally { vi.unstubAllGlobals(); }
});

test("output keeps advancing when Tauri switches to byte arrays for subsequent polls", async () => {
  const first = packet(1, [[0, [42]]]);
  const event = [...new TextEncoder().encode(fixture.event.wireJson)];
  const replies = [
    first,
    [...new Uint8Array(packet(2, [[0, [0, 255]], [2, event]]))],
    [...new Uint8Array(packet(3, [[1, [37, 0, 0, 0]]]))],
  ];
  const invoke = vi.fn(async (command: string, args: { lastBatch: number }) => {
    if (command === "pty_poll") return replies[args.lastBatch];
  });
  vi.stubGlobal("window", { __TAURI_INTERNALS__: { invoke } });
  const write = vi.fn<(_bytes: Uint8Array, done: () => void) => void>();
  const tab = { key, write, event: vi.fn(), exit: vi.fn() };
  const stream = new Stream(5, () => tab);
  try {
    await stream.poll();
    expect(write.mock.calls[0]![0].buffer).toBe(first);
    await stream.poll();
    expect(invoke).toHaveBeenCalledTimes(2);
    for (const [, done] of write.mock.calls) done();
    await stream.poll();
    expect(write.mock.calls.map(([bytes]) => [...bytes])).toEqual([[42], [0, 255]]);
    expect(tab.event).toHaveBeenCalledExactlyOnceWith({ cwd: fixture.event.directory });
    expect(tab.exit).toHaveBeenCalledExactlyOnceWith(37);
    const totals = (bytes: number) => [{ key, bytes }];
    expect(invoke.mock.calls.map(([cmd, args]) => [cmd, args])).toEqual([
      ["pty_poll", { epoch: 5, lastBatch: 0, totals: [] }],
      ["pty_poll", { epoch: 5, lastBatch: 1, totals: [] }],
      ["pty_ack", { epoch: 5, totals: totals(1) }],
      ["pty_ack", { epoch: 5, totals: totals(3) }],
      ["pty_poll", { epoch: 5, lastBatch: 2, totals: totals(3) }],
    ]);
  } finally { vi.unstubAllGlobals(); }
});

test.each([true, false])("recording %s never changes the exact acknowledged output", async enabled => {
  vi.stubGlobal("requestAnimationFrame", vi.fn(() => 1));
  vi.stubGlobal("cancelAnimationFrame", vi.fn());
  const now = vi.spyOn(performance, "now").mockReturnValue(20);
  const prof = new Profiling();
  const seen: number[] = [];
  const deferred: (() => void)[] = [];
  const receiver = { key, write: (_data: Uint8Array, done: () => void) => deferred.push(done), event: vi.fn(), exit: vi.fn() };
  const channel = {
    ack: vi.fn(async (_epoch, [total]) => { seen.push(total.bytes); }),
    poll: vi.fn().mockResolvedValue(packet(1, [[0, [3, 4]], [0, [7]]])),
  };
  try {
    vi.spyOn(ipc, "setProfiling").mockResolvedValue(9);
    if (enabled) await prof.toggle(4);
    const stream = new Stream(4, () => receiver, channel, () => "en", prof);
    await stream.poll();
    expect(seen).toEqual([]);
    now.mockReturnValue(200);
    deferred.shift()!();
    await Promise.resolve();
    if (enabled) {
      expect(prof.timeline?.snapshot().rows).toEqual([[0, 11, 2, 0], [0, 11, 1, 0], [180, 12, 2, 180000], [180, 13, 2, 0]]);
    } else expect(prof.timeline).toBeUndefined();
    const previous = prof.timeline;
    prof.stop();
    deferred.shift()!();
    await Promise.resolve();
    expect(previous?.snapshot().rows ?? []).toEqual([]);
    expect(seen).toEqual([2, 3]);
  } finally {
    prof.stop();
    vi.restoreAllMocks();
    vi.unstubAllGlobals();
  }
});

test("raw output, UTF-8 events and final exit decode in order", () => {
  const json = [...new TextEncoder().encode(fixture.event.wireJson)];
  const data = packet(17, [[0, [255, 0]], [2, json], [1, [0, 0, 0, 0]]]);
  expect(decode(data)).toEqual({ batch: 17, frames: [
    { key, kind: "output", bytes: Uint8Array.of(255, 0) },
    { key, kind: "event", value: { cwd: fixture.event.directory } },
    { key, kind: "exit", code: 0 },
  ] });
  expect(() => decode(data.slice(0, -1))).toThrow();
  expect(() => decode(packet(1, [[7, []]]))).toThrow();
  expect(() => decode(packet(1, [[1, []]]))).toThrow();
  expect(decode(packet(18, [])).frames).toEqual([]);
});

test.each(["en", "ja"] as const)("decode still throws an Error in the requested language %s", locale => {
  const invalid = () => decode(packet(1, [[7, []]]), locale);
  expect(invalid).toThrow(Error);
  expect(invalid).toThrow(messages[locale].invalidTerminalData);
});

test("a lost response repeats the batch number and lost acknowledgements ride the next poll", async () => {
  const tasks: (() => void)[] = [];
  const tab = { key, write: vi.fn((_bytes, done) => tasks.push(done)), event: vi.fn(), exit: vi.fn() };
  const channel = {
    ack: vi.fn().mockRejectedValue(fixture.transport.lostResponse),
    poll: vi.fn().mockRejectedValueOnce(fixture.transport.lostResponse)
      .mockResolvedValueOnce(packet(1, [[0, [1, 2]], [0, [3]]]))
      .mockResolvedValueOnce(packet(2, [[1, [0, 0, 0, 0]]])),
  };
  const stream = new Stream(5, () => tab, channel);
  await expect(stream.poll()).rejects.toBe(fixture.transport.lostResponse);
  await stream.poll();
  expect(channel.ack).not.toHaveBeenCalled();
  tasks.forEach(done => done());
  await stream.poll();
  const totals = [{ key, bytes: 3 }];
  expect(channel.ack).toHaveBeenLastCalledWith(5, totals);
  expect(channel.poll.mock.calls).toEqual([[5, 0, []], [5, 0, []], [5, 1, totals]]);
  expect(tab.exit).toHaveBeenCalledOnce();
});

test("an exception from a receiver keeps its original text even if it has translations", async () => {
  vi.useFakeTimers();
  const exception = {
    en: messages.en.invalidTerminalData, ja: messages.ja.invalidTerminalData,
    toString: () => fixture.transport.lostResponse,
  };
  const receiver = { key, write: () => { throw exception; }, event: vi.fn(), exit: vi.fn() };
  const channel = { ack: vi.fn(), poll: vi.fn().mockResolvedValue(packet(1, [[0, [4]]])) };
  const stream = new Stream(3, () => receiver, channel);
  const report = vi.fn(() => stream.stop());
  try {
    const run = stream.run(report);
    await vi.advanceTimersByTimeAsync(100);
    await run;
    expect(report).toHaveBeenCalledExactlyOnceWith(fixture.transport.lostResponse);
    expect(channel.ack).not.toHaveBeenCalled();
  } finally { vi.useRealTimers(); }
});

test("a stale generation cannot write or close the replacement", async () => {
  const tab = { key: { ...key, generation: 3 }, write: vi.fn(), event: vi.fn(), exit: vi.fn() };
  const channel = { ack: vi.fn(), poll: async () => packet(1, [[0, [42]], [1, [0, 0, 0, 0]]]) };
  await new Stream(3, () => tab, channel).poll();
  expect(tab.write).not.toHaveBeenCalled();
  expect(tab.exit).not.toHaveBeenCalled();
});

test("the exit frame carries the process code", () => {
  expect(decode(packet(1, [[1, [37, 0, 0, 0]]])).frames).toEqual([{ key, kind: "exit", code: 37 }]);
});
