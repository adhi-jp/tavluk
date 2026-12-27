import { afterEach, beforeEach, describe, expect, test, vi } from "vitest";
import type { Terminal } from "@xterm/xterm";
import { cells, excerpt, expression, matches, readLines, relocate, type Matches, type Options, type Place, type Request } from "../../src/lib/search";
import { Highlight } from "../../src/lib/highlight";
import { createTerminal } from "../../src/lib/terminal";
import { Workspace } from "../../src/lib/workspace.svelte";
import { messages } from "../../src/lib/language";
import { ipc } from "../../src/lib/ipc";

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
  "123456789日本語の行です abc",
  "at C:\\work\\日本語\\file.ts 👩‍👩‍👧 error: 値が不正です。" + "x".repeat(37) + "   end",
  "", "e\u0301a\u0301 か\u3099 end",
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
    await write(term, "12345 日\r\n1234日本\r\n12345日");
    expect(readLines(term).texts.slice(0, 3)).toEqual(["12345 日", "1234日本", "12345日"]);
  });

  test("a full history is read once, from its first row", async () => {
    const term = terminal(20, 5, 10);
    await write(term, Array.from({ length: 40 }, (_, i) => "line " + i).join("\r\n"));
    const { texts, rows } = readLines(term);
    expect(texts).toEqual(Array.from({ length: 15 }, (_, i) => "line " + (25 + i)));
    expect(rows).toEqual(texts.map((_, i) => i));
    expect(under(term, cells(term, 14, 0, 100))).toEqual(["line 39".padEnd(20)]);
  });
});

describe("cells", () => {
  const texts = async (cols: number, line: string, part: string) => {
    const term = terminal(cols);
    await write(term, "first\r\n" + line);
    const start = line.indexOf(part);
    const places = cells(term, 1, start, start + part.length);
    return { places, texts: under(term, places) };
  };

  test("a match over two rows and one behind an empty last cell", async () => {
    expect(await texts(10, "abcdefg failure x", "failure")).toEqual({
      places: [{ row: 1, x: 8, width: 2 }, { row: 2, x: 0, width: 5 }], texts: ["fa", "ilure"],
    });
    expect(await texts(10, "123456789日本語の行", "本語")).toEqual({
      places: [{ row: 2, x: 2, width: 4 }], texts: ["本語"],
    });
    expect((await texts(10, "123456789日本語の行", "9日本")).texts).toEqual(["9", "日本"]);
  });

  test("wide characters take two columns", async () => {
    expect(await texts(40, "値が エラー です", "エラー")).toEqual({
      places: [{ row: 1, x: 5, width: 6 }], texts: ["エラー"],
    });
  });

  test("a part of a joined character gives its whole cell", async () => {
    expect(await texts(40, "a 👩‍💻 b", "💻")).toEqual({ places: [{ row: 1, x: 2, width: 2 }], texts: ["👩‍💻"] });
    expect(await texts(40, "cafe\u0301 b", "\u0301")).toEqual({ places: [{ row: 1, x: 3, width: 1 }], texts: ["e\u0301"] });
  });
});

describe("expression", () => {
  test("plain text is no pattern, and case counts only on request", () => {
    expect(find("a.b axb A.B (x)/[y]{1}^$|\\", "a.b")).toEqual(["a.b", "A.B"]);
    expect(find("a.b axb A.B", "a.b", { matchCase: true })).toEqual(["a.b"]);
    expect(find("(x)/[y]{1}^$|\\+?*-", "(x)/[y]{1}^$|\\+?*-")).toHaveLength(1);
    expect(find("ＥＲＲＯＲ ｅｒｒｏｒ", "error")).toEqual([]);
    expect(find("ＥＲＲＯＲ ｅｒｒｏｒ", "ｅｒｒｏｒ")).toEqual(["ＥＲＲＯＲ", "ｅｒｒｏｒ"]);
    expect(find("エラー", "エラー", { matchCase: true })).toEqual(["エラー"]);
  });

  test("a whole word ends where letters, digits and marks of any language end", () => {
    const whole = { wholeWord: true };
    expect(find("error errors _error error2 (error)", "error", whole)).toEqual(["error", "error"]);
    expect(find("エラー 終わり", "エラー", whole)).toEqual(["エラー"]);
    expect(find("ここにエラーがあります", "エラー", whole)).toEqual([]);
    expect(find("「エラー」、エラー。", "エラー", whole)).toEqual(["エラー", "エラー"]);
    expect(find("cafe\u0301 cafe", "cafe", whole)).toEqual(["cafe"]);
    // Both parts of a pattern are bound.
    expect(find("ab abc cd bcd", "ab|cd", { wholeWord: true, regex: true })).toEqual(["ab", "cd"]);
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
    expect(matches(["", "abc", "😀😀", "axxb"], "x*", "gu", 10)).toEqual({ total: 1, newest: [{ index: 3, ranges: [[1, 3]] }] });
    expect(matches(["", "a"], "^$", "gu", 10)).toEqual({ total: 0, newest: [] });
  });

  test("all lines count, and the newest are returned first", () => {
    const lines = Array.from({ length: 30 }, (_, i) => i % 2 ? "x " + i : "y");
    expect(matches(lines, "x", "gu", 3)).toEqual({ total: 15, newest: [29, 27, 25].map(index => ({ index, ranges: [[0, 1]] })) });
    expect(matches(["x".repeat(200)], "x", "gu", 3).newest[0]!.ranges).toHaveLength(50);
  });
});

describe("relocate", () => {
  const build = (n: number) => [`build ${n}`, ...Array.from({ length: 12 }, (_, k) => `[${n}] step ${k} 日本語 ${"x".repeat(k * 9)}`),
    "compiling", "error: failed", "stopped"].join("\r\n") + "\r\n";
  const owner = (lines: string[], index: number) => {
    while (index >= 0 && !lines[index]!.startsWith("build ")) index--;
    return lines[index];
  };

  test("finds the same repetition after more output at another width, and no other when it is gone", async () => {
    const term = terminal(100, 30);
    for (let n = 0; n < 30; n++) await write(term, build(n));
    const then = readLines(term).texts;
    const hits = then.flatMap((text, i) => text === "error: failed" ? [i] : []);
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
    expect(relocate(["a", "hit", "b"], ["a", "hit", "c"], 1)).toBe(1);
    expect(relocate(["x", "hit", "b"], ["a", "hit", "c"], 1)).toBeUndefined();
    expect(relocate(["hit"], ["a", "b", "hit"], 2)).toBe(0);
    expect(relocate(["", "hit", "", "hit", "", "hit", ""], ["", "hit", "", "hit", "", "hit", ""], 3)).toBe(3);
  });

  test("an equal line at the start of the history does not win because it has few neighbours", () => {
    const log = Array.from({ length: 40 }, (_, i) => "line " + i);
    const then = ["cut", "error", "next", ...log, "error", "next", "end"];
    const now = ["error", "next", ...log, "error", "changed", "end"];
    expect(relocate(now, then, then.lastIndexOf("error"))).toBe(now.lastIndexOf("error"));
  });
});

test("an excerpt begins shortly before a late match and never splits a surrogate pair", () => {
  const text = (line: string, start: number, end: number) =>
    excerpt(line, [[start, end]]).map(part => part.match ? `<${part.text}>` : part.text).join("");
  expect(text("an error here", 3, 8)).toBe("an <error> here");
  expect(text("x".repeat(60) + "error", 60, 65)).toBe("…" + "x".repeat(20) + "<error>");
  const emoji = text("😀".repeat(40) + "xerror" + "😀".repeat(300), 81, 86);
  expect(emoji).toMatch(/^…😀+x<error>😀+…$/u);
  expect(text("x".repeat(1000), 0, 1000)).toBe(`<${"x".repeat(300)}>…`);
});

describe("highlight", () => {
  const colour = async () => {
    vi.useFakeTimers();
    const term = terminal(40);
    await write(term, "an error here");
    const result = new Highlight(term, () => {
      const { texts, rows } = readLines(term);
      const row = texts.findIndex(text => text.includes("error"));
      return row < 0 ? [] : cells(term, rows[row]!, texts[row]!.indexOf("error"), texts[row]!.indexOf("error") + 5);
    });
    expect(result.show()).toBe(true);
    expect(coloured(term)).toEqual(["error"]);
    return { term, result };
  };
  afterEach(() => { vi.useRealTimers(); });

  test("goes when its characters change, and stays with other output", async () => {
    const { term } = await colour();
    await vi.advanceTimersByTimeAsync(1100);
    await write(term, "\r\nmore\r\n".repeat(30));
    expect(coloured(term)).toEqual(["error"]);
    await write(term, "\x1b[2J\x1b[3J\x1b[Han other line\r\nan error here");
    expect(coloured(term)).toEqual([]);
  });

  test("goes when its characters are overwritten in place", async () => {
    const { term } = await colour();
    await vi.advanceTimersByTimeAsync(1100);
    await write(term, "\rAN ERROR");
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
    await write(term, "\r\n\r\nan error here");
    expect(coloured(term)).toEqual(["error"]);
    await vi.advanceTimersByTimeAsync(1100);
    await write(term, "\x1b[2J\x1b[Han error here");
    expect(coloured(term)).toEqual([]);
  });

  test("goes with the buffer and does not come back", async () => {
    const { term } = await colour();
    await write(term, "\x1b[?1049h");
    expect(coloured(term)).toEqual([]);
    await write(term, "\x1b[?1049lerror");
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
    vi.spyOn(ipc, "start").mockResolvedValue();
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
    const { ws, search, tabs } = await workspace("an error\r\nsecond Error", "nothing", "error");
    expect(FakeWorker.all).toEqual([]);
    search.set({ query: "e" });
    await vi.advanceTimersByTimeAsync(100);
    search.set({ query: "error" });
    await vi.advanceTimersByTimeAsync(140);
    expect(FakeWorker.all).toEqual([]);
    expect(search.busy).toBe(true);
    await vi.advanceTimersByTimeAsync(60);
    expect(worker().requests).toHaveLength(1);
    expect(worker().requests[0]).toMatchObject({ source: "error", flags: "giu", limit: 666 });
    worker().answer();
    expect(search.busy).toBe(false);
    expect(ids(ws)).toEqual([tabs[0]!.tab.key.id, tabs[2]!.tab.key.id]);
    expect(search.found[0]!.results.map(({ lines, index }) => lines[index])).toEqual(["second Error", "an error"]);
    // The worker is kept for the next search.
    await type(ws, "second");
    expect(FakeWorker.all).toHaveLength(1);
    worker().answer();
    expect(ids(ws)).toEqual([tabs[0]!.tab.key.id]);
    search.set({ query: "" });
    expect(search).toMatchObject({ found: [], busy: false, outcome: undefined });
  });

  test("ends a search after three seconds, and the next one gets a new worker", async () => {
    const { ws, search } = await workspace("error");
    await type(ws, "error");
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
    const { ws, search } = await workspace("error\r\nsecond");
    await type(ws, "error");
    const old = worker();
    search.set({ query: "second" });
    expect(old.ended).toBe(true);
    old.answer();
    old.onerror!();
    expect(search).toMatchObject({ busy: true, found: [], outcome: undefined });
    await vi.advanceTimersByTimeAsync(200);
    expect(worker()).not.toBe(old);
    worker().answer();
    old.answer();
    expect(search.found[0]!.results.map(({ lines, index }) => lines[index])).toEqual(["second"]);
  });

  test("an error of the worker and a wrong pattern give a text and no results", async () => {
    const { ws, search } = await workspace("error");
    await type(ws, "error");
    worker().onerror!();
    expect(search).toMatchObject({ busy: false, outcome: "searchFailed", found: [] });
    expect(worker().ended).toBe(true);
    search.set({ regex: true });
    await type(ws, "error");
    worker().answer();
    expect(search.found).toHaveLength(1);
    await type(ws, "(");
    expect(search).toMatchObject({ busy: false, outcome: { wrongPattern: expect.any(String) }, found: [] });
    expect(FakeWorker.all).toHaveLength(2);
  });

  test("the limit follows the selected tab and a deleted group falls back to all tabs", async () => {
    const { ws, search, tabs: [a, b] } = await workspace("error a", "error b");
    ws.newGroup();
    ws.editing = undefined;
    const group = ws.layout.groups[1]!;
    group.id = 2;
    const c = ws.repeat(group)!;
    const { terminal } = ws.sessions.get(c)!.mount({} as HTMLElement);
    open.push(terminal);
    await write(terminal, "error c");
    await type(ws, "error");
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
    const { ws, search } = await workspace("error");
    await type(ws, "error");
    worker().answer();
    search.set({ scope: "tab", wholeWord: true });
    ws.show("search");
    expect(search.scope).toBe("all");
    search.set({ scope: "tab" });
    expect(worker().ended).toBe(false);
    ws.closeView();
    expect(search).toMatchObject({ found: [], busy: false });
    // The worker would keep the lines of every tab.
    expect(worker().ended).toBe(true);
    // Nothing is searched while the view is closed.
    ws.select(ws.repeat()!);
    await vi.advanceTimersByTimeAsync(1000);
    expect(worker().requests).toHaveLength(1);
    ws.show("search");
    expect(search).toMatchObject({ scope: "all", query: "error", wholeWord: true, busy: true });
    await vi.advanceTimersByTimeAsync(200);
    expect(FakeWorker.all).toHaveLength(2);
    expect(worker().requests).toHaveLength(1);
  });

  test("a key that waits for its results does nothing after another change or once the focus has left the text", async () => {
    const { ws, search, tabs: [, b] } = await workspace("error a", "error b");
    await type(ws, "err");
    const old = search.step(1);
    await type(ws, "error");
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
    const { ws, tabs: [a, b, c] } = await workspace("error a", "error b", "error c");
    ws.search.set({ query: "error" });
    await vi.advanceTimersByTimeAsync(150);
    void ws.sessions.close(b!.tab);
    await vi.advanceTimersByTimeAsync(50);
    expect(worker().requests[0]!.tabs).toHaveLength(2);
    void ws.sessions.close(c!.tab);
    worker().answer();
    expect(ids(ws)).toEqual([a!.tab.key.id]);
  });

  test("a jump selects the tab and colours the match, and steps go round", async () => {
    const { ws, search, tabs: [a, b] } = await workspace("an error\r\nsecond error", "error b");
    await type(ws, "error");
    // The key is pressed before the results are there.
    const step = search.step(1);
    worker().answer();
    await step;
    expect(ws.active!.id).toBe(a!.tab.key.id);
    expect(coloured(a!.terminal)).toEqual(["error"]);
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
    expect(coloured(b!.terminal)).toEqual(["error"]);
    ws.closeView();
    expect(coloured(b!.terminal)).toEqual([]);
  });

  test("the match is in the middle of the screen, or at the end if it is in the last screen", async () => {
    const { ws, search, tabs: [a] } = await workspace(Array.from({ length: 100 }, (_, i) => i === 40 || i === 95 ? "error " + i : "line").join("\r\n"));
    a!.terminal.resize(80, 20);
    await type(ws, "error");
    worker().answer();
    await search.step(1);
    expect(a!.terminal.buffer.active.viewportY).toBe(80);
    await search.step(1);
    expect(a!.terminal.buffer.active.viewportY).toBe(30);
  });

  test.each(["closed", "started again"])("a tab that is %s before the jump is searched for again", async how => {
    const { ws, search, tabs: [a] } = await workspace("error", "other");
    await type(ws, "error");
    worker().answer();
    const entry = ws.tabs[0]!;
    const closed = ws.sessions.close(a!.tab);
    let again: Terminal | undefined;
    if (how === "started again") {
      ws.sessions.start(entry);
      const tab = ws.sessions.get(entry.id)!;
      expect(tab.key).toEqual(a!.tab.key);
      again = tab.mount({} as HTMLElement).terminal;
      open.push(again);
      await write(again, "error");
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
    if (again) expect(coloured(again)).toEqual(["error"]);
    search.again();
    expect(search.lineGone).toBe(false);
  });

  test("a line that is gone colours nothing and the search runs again", async () => {
    const { ws, search, tabs: [a] } = await workspace("error");
    await type(ws, "error");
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
    const { ws, search, tabs: [a, b] } = await workspace("error a", "error b");
    await type(ws, "error");
    worker().answer();
    const [first, second] = search.found.map(({ results }) => results[0]!);
    await Promise.all([search.jump(first!), search.jump(second!)]);
    expect(coloured(a!.terminal)).toEqual([]);
    expect(coloured(b!.terminal)).toEqual(["error"]);
    const jump = search.jump(first!);
    ws.closeView();
    await jump;
    expect(coloured(a!.terminal)).toEqual([]);
  });

  test("a full-screen program is searched on its screen, and the note says so", async () => {
    const { ws, search } = await workspace("error before\r\n\x1b[?1049h\x1b[Hfull screen error");
    await type(ws, "error");
    worker().answer();
    expect(search.fullScreen).toBe(true);
    expect(search.found[0]!.results.map(({ lines, index }) => lines[index])).toEqual(["full screen error"]);
  });

  test("a line of a full-screen program is not found again on the normal screen", async () => {
    const { ws, search, tabs: [a] } = await workspace("error\r\n\x1b[?1049h\x1b[Herror");
    await type(ws, "error");
    worker().answer();
    await write(a!.terminal, "\x1b[?1049l");
    await search.step(1);
    expect(search.lineGone).toBe(true);
    expect(coloured(a!.terminal)).toEqual([]);
  });
});

test("the numbers of the search are written as each language does", () => {
  expect(messages.ja.foundLines(12, 3)).toBe("12 行（3 タブ）");
  expect(messages.en.foundLines(1, 1)).toBe("1 line in 1 tab");
  expect(messages.en.foundLines(1234, 1)).toBe("1,234 lines in 1 tab");
  expect(messages.ja.newestLines(100, 1234)).toBe("新しい 100 行を表示（全 1,234 行）");
  expect(messages.en.newestLines(100, 1234)).toBe("Newest 100 of 1,234 lines");
});
