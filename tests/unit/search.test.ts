import { afterEach, beforeEach, describe, expect, test, vi } from "vitest";
import type { Terminal } from "@xterm/xterm";
import { cells, excerpt, expression, matches, readLines, relocate, type Matches, type Options, type Place, type Request } from "../../src/lib/search";
import { Highlight } from "../../src/lib/highlight";
import { createTerminal } from "../../src/lib/terminal";
import { Workspace } from "../../src/lib/workspace.svelte";
import { messages } from "../../src/lib/language";
import { ipc } from "../../src/lib/ipc";
import fixture from "../fixtures/search.json";

vi.mock("../../src/lib/terminal", async importOriginal => {
  const { createTerminal } = await importOriginal<typeof import("../../src/lib/terminal")>();
  return { createTerminal, Display: class {
    terminal = createTerminal();
    dispose() { this.terminal.dispose(); }
  } };
});

const open: Terminal[] = [];
function terminal(cols: number, rows = 10, scrollback = 1000) {
  const term = createTerminal();
  term.options.scrollback = scrollback;
  term.resize(cols, rows);
  open.push(term);
  return term;
}
afterEach(() => { for (const term of open.splice(0)) term.dispose(); });

async function write(term: Terminal, text: string) {
  const written = new Promise<void>(resolve => term.write(text, resolve));
  if (vi.isFakeTimers()) await vi.advanceTimersByTimeAsync(1);
  await written;
}

const plain: Options = { matchCase: false, wholeWord: false, regex: false };
function find(line: string, query: string, options: Partial<Options> = {}) {
  const pattern = expression(query, { ...plain, ...options }) as RegExp;
  const { newest } = matches([line], pattern.source, pattern.flags, 10);
  return newest.flatMap(({ ranges }) => ranges.map(([start, end]) => line.slice(start, end)));
}
const under = (term: Terminal, places: Place[]) =>
  places.map(({ row, x, width }) => term.buffer.active.getLine(row)!.translateToString(false, x, x + width));
const coloured = (term: Terminal) => {
  const { decorations } = (term as unknown as { _core: { _decorationService: {
    decorations: Iterable<{ marker: { line: number }; options: { x: number; width: number } }> } } })._core._decorationService;
  return [...decorations].map(({ marker, options }) => under(term, [{ row: marker.line, x: options.x, width: options.width }])[0]);
};

const wrapped = [
  fixture.unicode.wrappedJapaneseLine,
  fixture.unicode.pathEmojiAndError + "x".repeat(37) + fixture.unicode.trailingWord,
  "", fixture.unicode.decomposedLine,
];

describe("lines", () => {
  test("a line reads the same at every width", async () => {
    for (const cols of [100, 41, 17, 10, 9, 8]) {
      const term = terminal(cols);
      await write(term, wrapped.join("\r\n"));
      const { texts, rows } = readLines(term);
      expect(texts.slice(0, wrapped.length)).toEqual(wrapped);
      expect(rows.every((row, i) => !term.buffer.active.getLine(row)!.isWrapped || !i)).toBe(true);
      term.resize(cols + 13, 10);
      expect(readLines(term).texts.slice(0, wrapped.length)).toEqual(wrapped);
    }
  });

  test("only a cell left empty by the wrapping is left out", async () => {
    const term = terminal(6);
    // A space at the margin, a wide character that fills it, and one that does not fit.
    await write(term, fixture.wrapping.wideCellRows);
    expect(readLines(term).texts.slice(0, 3)).toEqual([fixture.wrapping.firstRow, fixture.wrapping.secondRow, fixture.wrapping.thirdRow]);
  });

  test("a full history is read once, from its first row", async () => {
    const term = terminal(20, 5, 10);
    await write(term, Array.from({ length: 40 }, (_, i) => fixture.scrollback.linePrefix + i).join("\r\n"));
    const { texts, rows } = readLines(term);
    expect(texts).toEqual(Array.from({ length: 15 }, (_, i) => fixture.scrollback.linePrefix + (25 + i)));
    expect(rows).toEqual(texts.map((_, i) => i));
    expect(under(term, cells(term, 14, 0, 100))).toEqual([fixture.scrollback.lastLine.padEnd(20)]);
  });
});

describe("cells", () => {
  const texts = async (cols: number, line: string, part: string) => {
    const term = terminal(cols);
    await write(term, fixture.wrapping.firstLine + line);
    const start = line.indexOf(part);
    const places = cells(term, 1, start, start + part.length);
    return { places, texts: under(term, places) };
  };

  test("a match over two rows and one behind an empty last cell", async () => {
    expect(await texts(10, fixture.wrapping.splitFailure, fixture.wrapping.failureQuery)).toEqual({
      places: [{ row: 1, x: 8, width: 2 }, { row: 2, x: 0, width: 5 }], texts: [fixture.wrapping.failureFirstPart, fixture.wrapping.failureLastPart],
    });
    expect(await texts(10, fixture.wrapping.japaneseText, fixture.wrapping.japaneseQuery)).toEqual({
      places: [{ row: 2, x: 2, width: 4 }], texts: [fixture.wrapping.japaneseQuery],
    });
    expect((await texts(10, fixture.wrapping.japaneseText, fixture.wrapping.crossRowQuery)).texts).toEqual(["9", fixture.wrapping.japaneseMatch]);
  });

  test("wide characters take two columns", async () => {
    expect(await texts(40, fixture.matching.japaneseSentence, fixture.matching.japaneseError)).toEqual({
      places: [{ row: 1, x: 5, width: 6 }], texts: [fixture.matching.japaneseError],
    });
  });

  test("a part of a joined character gives its whole cell", async () => {
    expect(await texts(40, fixture.matching.emojiSentence, fixture.matching.emojiPart)).toEqual({ places: [{ row: 1, x: 2, width: 2 }], texts: [fixture.matching.emojiCluster] });
    expect(await texts(40, fixture.matching.decomposedSentence, fixture.matching.combiningMark)).toEqual({ places: [{ row: 1, x: 3, width: 1 }], texts: [fixture.matching.accentedCluster] });
  });
});

describe("expression", () => {
  test("plain text is no pattern, and case counts only on request", () => {
    expect(find("a.b axb A.B (x)/[y]{1}^$|\\", "a.b")).toEqual(["a.b", "A.B"]);
    expect(find("a.b axb A.B", "a.b", { matchCase: true })).toEqual(["a.b"]);
    expect(find("(x)/[y]{1}^$|\\+?*-", "(x)/[y]{1}^$|\\+?*-")).toHaveLength(1);
    expect(find(fixture.matching.fullWidth, fixture.matching.error)).toEqual([]);
    expect(find(fixture.matching.fullWidth, fixture.matching.fullWidthLowercase)).toEqual([fixture.matching.fullWidthUppercase, fixture.matching.fullWidthLowercase]);
    expect(find(fixture.matching.japaneseError, fixture.matching.japaneseError, { matchCase: true })).toEqual([fixture.matching.japaneseError]);
  });

  test("a whole word ends where letters, digits and marks of any language end", () => {
    const whole = { wholeWord: true };
    expect(find(fixture.matching.latinWordBoundaries, fixture.matching.error, whole)).toEqual([fixture.matching.error, fixture.matching.error]);
    expect(find(fixture.matching.japaneseWordBoundary, fixture.matching.japaneseError, whole)).toEqual([fixture.matching.japaneseError]);
    expect(find(fixture.matching.japaneseWithinWord, fixture.matching.japaneseError, whole)).toEqual([]);
    expect(find(fixture.matching.japanesePunctuation, fixture.matching.japaneseError, whole)).toEqual([fixture.matching.japaneseError, fixture.matching.japaneseError]);
    expect(find(fixture.matching.accentedAndPlain, fixture.matching.plainAccentQuery, whole)).toEqual([fixture.matching.plainAccentQuery]);
    // Both parts of a pattern are bound.
    expect(find(fixture.matching.alternationWords, "ab|cd", { wholeWord: true, regex: true })).toEqual(["ab", "cd"]);
  });

  test("an edge that is no word character is always a border", () => {
    expect(find("x--flag y", "--flag", { wholeWord: true })).toEqual(["--flag"]);
    expect(find("x--flags", "--flag", { wholeWord: true })).toEqual([]);
    expect(find("foo(bar", "foo(", { wholeWord: true })).toEqual(["foo("]);
  });

  test("a wrong pattern gives only the reason", () => {
    for (const wholeWord of [false, true]) {
      const reason = expression("(", { ...plain, regex: true, wholeWord });
      expect(reason).toMatch(/group/i);
      expect(reason).not.toMatch(/\\p|\?</);
      // Wrapped into a group, this one would be valid.
      expect(expression("a)(b", { ...plain, regex: true, wholeWord })).toBeTypeOf("string");
    }
    expect(expression("(", plain)).toBeInstanceOf(RegExp);
  });
});

describe("matches", () => {
  test("empty matches end and are no lines", () => {
    expect(matches(["", "abc", fixture.regexp.emojiPair, "axxb"], "x*", "gu", 10)).toEqual({ total: 1, newest: [{ index: 3, ranges: [[1, 3]] }] });
    expect(matches(["", "a"], "^$", "gu", 10)).toEqual({ total: 0, newest: [] });
  });

  test("all lines count, and the newest are returned first", () => {
    const lines = Array.from({ length: 30 }, (_, i) => i % 2 ? "x " + i : "y");
    expect(matches(lines, "x", "gu", 3)).toEqual({ total: 15, newest: [29, 27, 25].map(index => ({ index, ranges: [[0, 1]] })) });
    expect(matches(["x".repeat(200)], "x", "gu", 3).newest[0]!.ranges).toHaveLength(50);
  });
});

describe("relocate", () => {
  const build = (n: number) => [`${fixture.scrollback.buildHeading}${n}`, ...Array.from({ length: 12 }, (_, k) => `[${n}${fixture.scrollback.buildStep}${k}${fixture.scrollback.stepDescription}${"x".repeat(k * 9)}`),
    fixture.scrollback.compiling, fixture.scrollback.failed, fixture.scrollback.stopped].join("\r\n") + "\r\n";
  const owner = (lines: string[], index: number) => {
    while (index >= 0 && !lines[index]!.startsWith(fixture.scrollback.buildQuery)) index--;
    return lines[index];
  };

  test("finds the same repetition after more output at another width, and no other when it is gone", async () => {
    const term = terminal(100, 30);
    for (let n = 0; n < 30; n++) await write(term, build(n));
    const then = readLines(term).texts;
    const hits = then.flatMap((text, i) => text === fixture.scrollback.failed ? [i] : []);
    for (let n = 30; n < 60; n++) await write(term, build(n));
    term.resize(61, 30);
    const now = readLines(term).texts;
    let gone = 0;
    for (const index of hits) {
      const found = relocate(now, then, index);
      if (found === undefined) {
        gone++;
        expect(now).not.toContain(owner(then, index));
      } else if (owner(now, found)) expect(owner(now, found)).toBe(owner(then, index));
    }
    expect(gone).toBeGreaterThan(5);
    expect(gone).toBeLessThan(hits.length - 5);
  });

  test("half of the neighbours decide, then the distance", () => {
    expect(relocate(["a", fixture.matching.hit, "b"], ["a", fixture.matching.hit, "c"], 1)).toBe(1);
    expect(relocate(["x", fixture.matching.hit, "b"], ["a", fixture.matching.hit, "c"], 1)).toBeUndefined();
    expect(relocate([fixture.matching.hit], ["a", "b", fixture.matching.hit], 2)).toBe(0);
    expect(relocate(["", fixture.matching.hit, "", fixture.matching.hit, "", fixture.matching.hit, ""], ["", fixture.matching.hit, "", fixture.matching.hit, "", fixture.matching.hit, ""], 3)).toBe(3);
  });

  test("an equal line at the start of the history does not win because it has few neighbours", () => {
    const log = Array.from({ length: 40 }, (_, i) => fixture.scrollback.linePrefix + i);
    const then = [fixture.scrollback.cut, fixture.matching.error, fixture.scrollback.next, ...log,
      fixture.matching.error, fixture.scrollback.next, fixture.scrollback.end];
    const now = [fixture.matching.error, fixture.scrollback.next, ...log,
      fixture.matching.error, fixture.scrollback.changed, fixture.scrollback.end];
    expect(relocate(now, then, then.lastIndexOf(fixture.matching.error))).toBe(now.lastIndexOf(fixture.matching.error));
  });
});

test("an excerpt begins shortly before a late match and never splits a surrogate pair", () => {
  const text = (line: string, start: number, end: number) =>
    excerpt(line, [[start, end]]).map(part => part.match ? `<${part.text}>` : part.text).join("");
  expect(text(fixture.snippet.sentence, 3, 8)).toBe(fixture.snippet.highlighted);
  expect(text("x".repeat(60) + fixture.matching.error, 60, 65)).toBe(fixture.snippet.ellipsis + "x".repeat(20) + fixture.snippet.highlightedError);
  const emoji = text(fixture.snippet.emoji.repeat(40) + fixture.snippet.emojiSearchText + fixture.snippet.emoji.repeat(300), 81, 86);
  expect(emoji).toMatch(new RegExp(fixture.snippet.truncatedEmojiPattern, "u"));
  expect(text("x".repeat(1000), 0, 1000)).toBe(`<${"x".repeat(300)}${fixture.snippet.endAndEllipsis}`);
});

describe("highlight", () => {
  const colour = async () => {
    vi.useFakeTimers();
    const term = terminal(40);
    await write(term, fixture.snippet.sentence);
    const result = new Highlight(term, () => {
      const { texts, rows } = readLines(term);
      const row = texts.findIndex(text => text.includes(fixture.matching.error));
      return row < 0 ? [] : cells(term, rows[row]!, texts[row]!.indexOf(fixture.matching.error), texts[row]!.indexOf(fixture.matching.error) + 5);
    });
    expect(result.show()).toBe(true);
    expect(coloured(term)).toEqual([fixture.matching.error]);
    return { term, result };
  };
  afterEach(() => { vi.useRealTimers(); });

  test("goes when its characters change, and stays with other output", async () => {
    const { term } = await colour();
    await vi.advanceTimersByTimeAsync(1100);
    await write(term, "\r\nmore\r\n".repeat(30));
    expect(coloured(term)).toEqual([fixture.matching.error]);
    await write(term, fixture.rendering.clearAndRedraw);
    expect(coloured(term)).toEqual([]);
  });

  test("goes when its characters are overwritten in place", async () => {
    const { term } = await colour();
    await vi.advanceTimersByTimeAsync(1100);
    await write(term, fixture.rendering.overwrittenLine);
    expect(coloured(term)).toEqual([]);
  });

  test("goes when a new width moves its characters", async () => {
    const { term } = await colour();
    await vi.advanceTimersByTimeAsync(1100);
    term.resize(6, 10);
    expect(coloured(term)).toEqual([]);
  });

  test("is found again only while a program repaints after the jump", async () => {
    const { term } = await colour();
    await write(term, "\x1b[2J\x1b[H");
    expect(coloured(term)).toEqual([]);
    await write(term, fixture.rendering.scrolledError);
    expect(coloured(term)).toEqual([fixture.matching.error]);
    await vi.advanceTimersByTimeAsync(1100);
    await write(term, fixture.rendering.clearedError);
    expect(coloured(term)).toEqual([]);
  });

  test("goes with the buffer and does not come back", async () => {
    const { term } = await colour();
    await write(term, "\x1b[?1049h");
    expect(coloured(term)).toEqual([]);
    await write(term, fixture.rendering.afterAlternateScreen);
    expect(coloured(term)).toEqual([]);
  });
});

describe("search", () => {
  class FakeWorker {
    static all: FakeWorker[] = [];
    onmessage?: (event: { data: Matches[] }) => void;
    onerror?: () => void;
    ended = false;
    requests: Request[] = [];
    constructor() { FakeWorker.all.push(this); }
    postMessage(request: Request) { this.requests.push(structuredClone(request)); }
    terminate() { this.ended = true; }
    answer({ tabs, source, flags, limit } = this.requests.at(-1)!) {
      this.onmessage!({ data: tabs.map(lines => matches(lines, source, flags, limit)) });
    }
  }
  const worker = () => FakeWorker.all.at(-1)!;
  let focused = "";

  beforeEach(() => {
    vi.useFakeTimers();
    FakeWorker.all = [];
    vi.stubGlobal("Worker", FakeWorker);
    focused = "search-text";
    vi.stubGlobal("document", { getElementById: () => null, querySelector: () => null,
      get activeElement() { return { id: focused }; } });
    vi.spyOn(ipc, "validate").mockImplementation(async profile => profile.directory);
    vi.spyOn(ipc, "start").mockResolvedValue(null);
    vi.spyOn(ipc, "close").mockResolvedValue();
    vi.spyOn(ipc, "background").mockResolvedValue([]);
  });
  afterEach(() => { vi.useRealTimers(); vi.restoreAllMocks(); vi.unstubAllGlobals(); });

  async function add(ws: Workspace, text: string) {
    const tab = ws.sessions.get(ws.repeat()!)!;
    const { terminal } = tab.mount({} as HTMLElement);
    open.push(terminal);
    await write(terminal, text);
    return { tab, terminal };
  }
  async function workspace(...texts: string[]) {
    const ws = new Workspace();
    const tabs = [];
    for (const text of texts) tabs.push(await add(ws, text));
    ws.show("search");
    return { ws, search: ws.search, tabs };
  }
  const type = async (ws: Workspace, query: string) => {
    ws.search.set({ query });
    await vi.advanceTimersByTimeAsync(200);
  };
  const ids = (ws: Workspace) => ws.search.found.map(({ entry }) => entry.id);

  test("waits for the typing to pause, then gives the newest lines of each tab in the order of the sidebar", async () => {
    const { ws, search, tabs } = await workspace(fixture.results.twoLines, fixture.results.emptyQuery, fixture.matching.error);
    expect(FakeWorker.all).toEqual([]);
    search.set({ query: "e" });
    await vi.advanceTimersByTimeAsync(100);
    search.set({ query: fixture.matching.error });
    await vi.advanceTimersByTimeAsync(140);
    expect(FakeWorker.all).toEqual([]);
    expect(search.busy).toBe(true);
    await vi.advanceTimersByTimeAsync(60);
    expect(worker().requests).toHaveLength(1);
    expect(worker().requests[0]).toMatchObject({ source: fixture.matching.error, flags: "giu", limit: 666 });
    worker().answer();
    expect(search.busy).toBe(false);
    expect(ids(ws)).toEqual([tabs[0]!.tab.key.id, tabs[2]!.tab.key.id]);
    expect(search.found[0]!.results.map(({ lines, index }) => lines[index])).toEqual([fixture.results.secondLine, fixture.results.firstLine]);
    // The worker is kept for the next search.
    await type(ws, fixture.results.initialSecondText);
    expect(FakeWorker.all).toHaveLength(1);
    worker().answer();
    expect(ids(ws)).toEqual([tabs[0]!.tab.key.id]);
    search.set({ query: "" });
    expect(search).toMatchObject({ found: [], busy: false, outcome: undefined });
  });

  test("an idle worker releases the snapshots even when nothing matched", async () => {
    const { ws, search } = await workspace(fixture.results.otherText);
    await type(ws, fixture.matching.error);
    const idle = worker();
    idle.answer();
    expect(search.found).toEqual([]);
    expect(idle.onmessage).toBeNull();
    expect(idle.onerror).toBeNull();
    await type(ws, fixture.results.otherText);
    expect(worker()).toBe(idle);
    idle.answer();
    expect(search.found).toHaveLength(1);
  });

  test("changing the search clears its colour and cancels a jump still waiting for the page", async () => {
    const { ws, search, tabs: [a] } = await workspace(fixture.matching.error);
    await type(ws, fixture.matching.error);
    worker().answer();
    await search.step(1);
    expect(coloured(a!.terminal)).toEqual([fixture.matching.error]);
    search.set({ regex: true, query: fixture.matching.invalidPattern });
    await vi.advanceTimersByTimeAsync(200);
    expect(coloured(a!.terminal)).toEqual([]);
    await type(ws, fixture.matching.error);
    worker().answer();
    const jump = search.step(1);
    search.set({ query: "" });
    await jump;
    expect(coloured(a!.terminal)).toEqual([]);
  });

  test("ends a search after three seconds, and the next one gets a new worker", async () => {
    const { ws, search } = await workspace(fixture.matching.error);
    await type(ws, fixture.matching.error);
    await vi.advanceTimersByTimeAsync(2900);
    expect(search.busy).toBe(true);
    await vi.advanceTimersByTimeAsync(100);
    expect(worker().ended).toBe(true);
    expect(search).toMatchObject({ busy: false, outcome: "searchTooSlow", found: [] });
    await type(ws, "err");
    expect(FakeWorker.all).toHaveLength(2);
    worker().answer();
    await vi.advanceTimersByTimeAsync(4000);
    expect(search.outcome).toBe("found");
    expect(ids(ws)).toHaveLength(1);
  });

  test("a new search ends a running one, whose answer no longer counts", async () => {
    const { ws, search } = await workspace(fixture.results.errorAndSecondText);
    await type(ws, fixture.matching.error);
    const old = worker();
    search.set({ query: fixture.results.initialSecondText });
    expect(old.ended).toBe(true);
    old.answer();
    old.onerror!();
    expect(search).toMatchObject({ busy: true, found: [], outcome: undefined });
    await vi.advanceTimersByTimeAsync(200);
    expect(worker()).not.toBe(old);
    worker().answer();
    old.answer();
    expect(search.found[0]!.results.map(({ lines, index }) => lines[index])).toEqual([fixture.results.initialSecondText]);
  });

  test("an error of the worker and a wrong pattern give a text and no results", async () => {
    const { ws, search } = await workspace(fixture.matching.error);
    await type(ws, fixture.matching.error);
    worker().onerror!();
    expect(search).toMatchObject({ busy: false, outcome: "searchFailed", found: [] });
    expect(worker().ended).toBe(true);
    search.set({ regex: true });
    await type(ws, fixture.matching.error);
    worker().answer();
    expect(search.found).toHaveLength(1);
    await type(ws, fixture.matching.invalidPattern);
    expect(search).toMatchObject({ busy: false, outcome: { wrongPattern: fixture.matching.invalidPatternReason }, found: [] });
    expect(FakeWorker.all).toHaveLength(2);
  });

  test("the limit follows the selected tab and a deleted group falls back to all tabs", async () => {
    const { ws, search, tabs: [a, b] } = await workspace(fixture.results.firstTabError, fixture.results.secondTabError);
    ws.newGroup();
    ws.editing = undefined;
    const group = ws.layout.groups[1]!;
    group.id = 2;
    const c = ws.repeat(group)!;
    const { terminal } = ws.sessions.get(c)!.mount({} as HTMLElement);
    open.push(terminal);
    await write(terminal, fixture.results.thirdTabError);
    await type(ws, fixture.matching.error);
    worker().answer();
    expect(ids(ws)).toEqual([a!.tab.key.id, b!.tab.key.id, c]);
    search.set({ scope: "tab" });
    await vi.advanceTimersByTimeAsync(200);
    worker().answer();
    expect(ids(ws)).toEqual([c]);
    ws.select(a!.tab.key.id);
    await vi.advanceTimersByTimeAsync(200);
    worker().answer();
    expect(ids(ws)).toEqual([a!.tab.key.id]);
    search.set({ scope: `group:${group.id}` });
    await vi.advanceTimersByTimeAsync(200);
    worker().answer();
    expect(ids(ws)).toEqual([c]);
    ws.deleteGroup(group);
    ws.confirm!.accept();
    expect(search.scope).toBe("all");
    await vi.advanceTimersByTimeAsync(200);
    worker().answer();
    expect(ids(ws)).toHaveLength(3);
  });

  test("asking for the search starts with all tabs, also while it is open", async () => {
    const { ws, search } = await workspace(fixture.matching.error);
    await type(ws, fixture.matching.error);
    worker().answer();
    search.set({ scope: "tab", wholeWord: true });
    ws.show("search");
    expect(search.scope).toBe("all");
    search.set({ scope: "tab" });
    expect(worker().ended).toBe(false);
    ws.closeView();
    expect(search).toMatchObject({ found: [], busy: false });
    expect(worker().ended).toBe(true);
    // Nothing is searched while the view is closed.
    ws.select(ws.repeat()!);
    await vi.advanceTimersByTimeAsync(1000);
    expect(worker().requests).toHaveLength(1);
    ws.show("search");
    expect(search).toMatchObject({ scope: "all", query: fixture.matching.error, wholeWord: true, busy: true });
    await vi.advanceTimersByTimeAsync(200);
    expect(FakeWorker.all).toHaveLength(2);
    expect(worker().requests).toHaveLength(1);
  });

  test("Down during the debounce can focus the new list without opening a match", async () => {
    const { search } = await workspace(fixture.results.firstTabError);
    search.set({ query: fixture.matching.error });
    const ready = search.waitForResults();
    await vi.advanceTimersByTimeAsync(200);
    worker().answer();
    expect(await ready).toBe(true);
    expect(search.found).toHaveLength(1);
    expect(search.current).toBeUndefined();
  });

  test("a key that waits for its results does nothing after another change or once the focus has left the text", async () => {
    const { ws, search, tabs: [, b] } = await workspace(fixture.results.firstTabError, fixture.results.secondTabError);
    await type(ws, "err");
    const old = search.step(1);
    await type(ws, fixture.matching.error);
    worker().answer();
    await old;
    expect(search.current).toBeUndefined();
    search.again();
    const left = search.step(1);
    await vi.advanceTimersByTimeAsync(200);
    focused = "side";
    worker().answer();
    await left;
    expect(search.current).toBeUndefined();
    expect(ws.active!.id).toBe(b!.tab.key.id);
  });

  test("a tab that is closed during the search is left out", async () => {
    const { ws, tabs: [a, b, c] } = await workspace(fixture.results.firstTabError, fixture.results.secondTabError, fixture.results.thirdTabError);
    ws.search.set({ query: fixture.matching.error });
    await vi.advanceTimersByTimeAsync(150);
    void ws.sessions.close(b!.tab);
    await vi.advanceTimersByTimeAsync(50);
    expect(worker().requests[0]!.tabs).toHaveLength(2);
    void ws.sessions.close(c!.tab);
    worker().answer();
    expect(ids(ws)).toEqual([a!.tab.key.id]);
  });

  test("a jump selects the tab and colours the match, and steps go round", async () => {
    const { ws, search, tabs: [a, b] } = await workspace(fixture.results.twoLowercaseLines, fixture.results.secondTabError);
    await type(ws, fixture.matching.error);
    // The key is pressed before the results are there.
    const step = search.step(1);
    worker().answer();
    await step;
    expect(ws.active!.id).toBe(a!.tab.key.id);
    expect(coloured(a!.terminal)).toEqual([fixture.matching.error]);
    expect(search.current).toBe(search.found[0]!.results[0]);
    expect(a!.terminal.hasSelection()).toBe(false);
    await search.step(1);
    expect(search.current).toBe(search.found[0]!.results[1]);
    await search.step(1);
    expect(ws.active!.id).toBe(b!.tab.key.id);
    expect(coloured(a!.terminal)).toEqual([]);
    await search.step(1);
    expect(search.current).toBe(search.found[0]!.results[0]);
    await search.step(-1);
    expect(search.current).toBe(search.found[1]!.results[0]);
    expect(coloured(b!.terminal)).toEqual([fixture.matching.error]);
    ws.closeView();
    expect(coloured(b!.terminal)).toEqual([]);
  });

  test("the match is in the middle of the screen, or at the end if it is in the last screen", async () => {
    const { ws, search, tabs: [a] } = await workspace(Array.from({ length: 100 }, (_, i) => i === 40 || i === 95 ? fixture.results.numberedErrorPrefix + i : fixture.results.lineWithoutMatch).join("\r\n"));
    a!.terminal.resize(80, 20);
    await type(ws, fixture.matching.error);
    worker().answer();
    await search.step(1);
    expect(a!.terminal.buffer.active.viewportY).toBe(80);
    await search.step(1);
    expect(a!.terminal.buffer.active.viewportY).toBe(30);
  });

  test.each(["closed", fixture.results.restartedText])("a tab that is %s before the jump is searched for again", async how => {
    const { ws, search, tabs: [a] } = await workspace(fixture.matching.error, fixture.results.otherText);
    await type(ws, fixture.matching.error);
    worker().answer();
    const entry = ws.tabs[0]!;
    const closed = ws.sessions.close(a!.tab);
    let again: Terminal | undefined;
    if (how === fixture.results.restartedText) {
      ws.sessions.start(entry);
      const tab = ws.sessions.get(entry.id)!;
      expect(tab.key).toEqual(a!.tab.key);
      again = tab.mount({} as HTMLElement).terminal;
      open.push(again);
      await write(again, fixture.matching.error);
    }
    await closed;
    await search.step(1);
    expect(search.lineGone).toBe(true);
    expect(search.busy).toBe(true);
    if (again) expect(coloured(again)).toEqual([]);
    await vi.advanceTimersByTimeAsync(200);
    worker().answer();
    expect(search.lineGone).toBe(true);
    expect(search.found).toHaveLength(again ? 1 : 0);
    await search.step(1);
    if (again) expect(coloured(again)).toEqual([fixture.matching.error]);
    search.again();
    expect(search.lineGone).toBe(false);
  });

  test("a line that is gone colours nothing and the search runs again", async () => {
    const { ws, search, tabs: [a] } = await workspace(fixture.matching.error);
    await type(ws, fixture.matching.error);
    worker().answer();
    await write(a!.terminal, "\x1b[2J\x1b[3J\x1b[Hother");
    await search.step(1);
    expect(search).toMatchObject({ lineGone: true, busy: true });
    expect(coloured(a!.terminal)).toEqual([]);
    await vi.advanceTimersByTimeAsync(200);
    worker().answer();
    expect(search).toMatchObject({ lineGone: true, outcome: "found", found: [] });
  });

  test("a newer jump or closing the view stops one that waits for the page", async () => {
    const { ws, search, tabs: [a, b] } = await workspace(fixture.results.firstTabError, fixture.results.secondTabError);
    await type(ws, fixture.matching.error);
    worker().answer();
    const [first, second] = search.found.map(({ results }) => results[0]!);
    await Promise.all([search.jump(first!), search.jump(second!)]);
    expect(coloured(a!.terminal)).toEqual([]);
    expect(coloured(b!.terminal)).toEqual([fixture.matching.error]);
    const jump = search.jump(first!);
    ws.closeView();
    await jump;
    expect(coloured(a!.terminal)).toEqual([]);
  });

  test("a full-screen program is searched on its screen, and the note says so", async () => {
    const { ws, search } = await workspace(fixture.results.fullscreenWithHistory);
    await type(ws, fixture.matching.error);
    worker().answer();
    expect(search.fullScreen).toBe(true);
    expect(search.found[0]!.results.map(({ lines, index }) => lines[index])).toEqual([fixture.results.fullscreenText]);
  });

  test("a line of a full-screen program is not found again on the normal screen", async () => {
    const { ws, search, tabs: [a] } = await workspace(fixture.results.errorInBothScreens);
    await type(ws, fixture.matching.error);
    worker().answer();
    await write(a!.terminal, "\x1b[?1049l");
    await search.step(1);
    expect(search.lineGone).toBe(true);
    expect(coloured(a!.terminal)).toEqual([]);
  });
});

test("the numbers of the search are written as each language does", () => {
  expect(messages.ja.foundLines(12, 3)).toBe(fixture.counts.jaFoundLines);
  expect(messages.en.foundLines(1, 1)).toBe(fixture.counts.enOneLine);
  expect(messages.en.foundLines(1234, 1)).toBe(fixture.counts.enManyLines);
  expect(messages.ja.newestLines(100, 1234)).toBe(fixture.counts.jaNewestLines);
  expect(messages.en.newestLines(100, 1234)).toBe(fixture.counts.enNewestLines);
});
