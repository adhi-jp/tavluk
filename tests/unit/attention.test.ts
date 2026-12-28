import { expect, test } from "vitest";
import { label, next, notifies, priority, Output } from "../../src/lib/attention";
import type { Status } from "../../src/lib/ipc";
import fixture from "../fixtures/attention.json";

test("only blocked tabs and unread errors or completions need attention", () => {
  expect(priority({ state: "blocked" })).toBe(3);
  expect(priority({ state: "blocked", stateNotice: 1, exited: true })).toBe(0);
  for (const state of ["unknown", "working", "shell", "idle"] as const) {
    expect(priority({ state, stateNotice: 1 })).toBe(0);
  }
  for (const state of ["done", "error"] as const) {
    expect(priority({ state })).toBe(0);
    expect(priority({ state, stateNotice: "pending" })).toBeGreaterThan(0);
    expect(priority({ state, stateNotice: 1, exited: true })).toBeGreaterThan(0);
  }
});

test("attention cycles through all ranks in stable sidebar order", () => {
  const signal = (state: Status, unread = true) => ({ state, stateNotice: unread ? 1 : undefined });
  const tabs = [signal("blocked", false), signal("done"), signal("error"), signal("blocked", false), signal("unknown")];
  const visited = new Set<typeof tabs[number]>();
  const go = (i: number) => {
    if (!priority(tabs[i])) visited.clear();
    else visited.add(tabs[i]!);
    return tabs.indexOf(next(tabs, tabs[i], t => t, t => visited.has(t))!);
  };
  expect([go(-1), go(0), go(3), go(2), go(1), go(4)]).toEqual([0, 3, 2, 1, 0, 0]);
  tabs[2] = signal("error", false);
  expect([go(4), go(0), go(3), go(1), go(0)]).toEqual([0, 3, 1, 0, 3]);
  expect(next([tabs[4]!], undefined, t => t, () => false)).toBeUndefined();
  expect(next([tabs[0]!], tabs[0], t => t, () => false)).toBeUndefined();
});

test("a new detail of the same state never causes another notification or mark", () => {
  for (const state of ["done", "error", "blocked"] as const) {
    expect(notifies(state, state, false)).toBe(false);
    expect(notifies("working", state, true)).toBe(false);
    expect(notifies("working", state, false)).toBe(true);
  }
  for (const state of ["unknown", "shell", "idle", "working"] as const) expect(notifies("done", state, false)).toBe(false);
  expect(label({ state: "blocked", kind: "auth" })).toBe(fixture.labels.auth);
  expect(label({ state: "blocked", kind: "question" })).toBe(fixture.labels.question);
});

test("split control strings and cursor repositioning do not count as printed text", () => {
  const output = new Output();
  const prints = (text: string) => output.printed(new TextEncoder().encode(text));
  for (const chunk of ["\x1b]7", "501;state=done", "\x1b", "\\", "\x1b[123;42H\r\n"]) expect(prints(chunk)).toBe(false);
  expect(prints(fixture.output.wideCharacter)).toBe(true);
  expect(prints("x".repeat(65530) + "\x1b]7501")).toBe(true);
  expect(prints(";state=working\x07")).toBe(false);
  expect(prints("x".repeat(100) + "\x1b[")).toBe(true);
  expect(prints("123;42H")).toBe(false);
  expect(prints(fixture.output.textAfterCursorMove)).toBe(true);
});
