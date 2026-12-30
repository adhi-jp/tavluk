import { expect, test, vi } from "vitest";
import type { IBufferRange, ILink } from "@xterm/xterm";
import { bindLinks, cellLinks, classifyTarget, findLinks, linkProvider } from "../../src/lib/links";
import { createTerminal } from "../../src/lib/terminal";
import { ipc } from "../../src/lib/ipc";
import { createKeymap } from "../../src/lib/keys";
import fixture from "../fixtures/links.json";

const hints = {
  link: "copyLinkHint",
  selection: "copySelectionHint",
  copied: "copiedLink",
};

function mouse(type: string, ctrlKey = true, button = 0, clientX = 15) {
  const options = { bubbles: true, cancelable: true, ctrlKey, button, clientX, clientY: 5 };
  // Node provides EventTarget and Event but no DOM mouse constructor.
  return typeof MouseEvent === "undefined"
    ? Object.assign(new Event(type, options), { ctrlKey, button, clientX, clientY: 5 }) as MouseEvent
    : new MouseEvent(type, options);
}

function key(options: { key?: string; shiftKey?: boolean; repeat?: boolean; isComposing?: boolean }) {
  return Object.assign(new Event("keydown", { bubbles: true, cancelable: true }), {
    key: options.shiftKey === false ? "c" : "C", ctrlKey: true, shiftKey: true,
    altKey: false, metaKey: false, isComposing: false, keyCode: 67, repeat: false,
  }, options);
}

function bound(written: Record<string, string[]> = {}) {
  let keymap = createKeymap(written);
  const terminal = createTerminal();
  const element = globalThis.document?.createElement("div") ?? new EventTarget();
  let render!: () => void;
  let selectionChanged = () => {};
  let selection: IBufferRange | undefined;
  Object.defineProperties(terminal, {
    element: { value: element },
    onRender: { value: (listener: () => void) => { render = listener; return { dispose() {} }; } },
    onSelectionChange: { value: (listener: () => void) => {
      selectionChanged = listener;
      return { dispose() { selectionChanged = () => {}; } };
    } },
  });
  vi.spyOn(terminal, "hasSelection").mockImplementation(() => !!selection);
  vi.spyOn(terminal, "getSelectionPosition").mockImplementation(() => selection);
  const copy = vi.spyOn(ipc, "copy").mockReset().mockResolvedValue(undefined);
  const focus = vi.spyOn(terminal, "focus").mockImplementation(() => {});
  const register = vi.spyOn(terminal, "registerLinkProvider");
  const show = vi.fn(), open = vi.fn(), report = vi.fn();
  const available = vi.fn(() => false), choose = vi.fn(), at = vi.fn(() => false);
  const rect = { left: 0, top: 0, width: terminal.cols * 10, height: terminal.rows * 20 };
  Object.defineProperty(element, "querySelector", { value: () => ({ getBoundingClientRect: () => rect }) });
  const dispose = bindLinks(terminal, show, open, report, () => keymap, { available, choose, at });
  const handler = terminal.options.linkHandler!;
  const provider = register.mock.calls[0]![0];
  const send = (type: string, ctrl = true, button = 0, x?: number) => element.dispatchEvent(mouse(type, ctrl, button, x));
  const range = { start: { x: 4, y: 5 }, end: { x: 10, y: 5 } };
  const hover = (uri: string, y = 5) => handler.hover!(mouse("mousemove"), uri, { ...range, start: { x: 4, y } });
  // Buffer cells as xterm reports a selection: from 0, with an exclusive end.
  const select = (start?: [number, number], end?: [number, number]) => {
    selection = start && { start: { x: start[0], y: start[1] }, end: { x: end![0], y: end![1] } };
    selectionChanged();
  };
  // False means that the key was consumed before xterm could see it.
  const press = (options: Parameters<typeof key>[0] = {}) => element.dispatchEvent(key(options));
  return { terminal, focus, show, open, report, copy, handler, provider, send, select, press, hover, range, render, available, choose, at,
    keys(next: Record<string, string[]>) { keymap = createKeymap(next); },
    dispose, close() { dispose(); terminal.dispose(); } };
}

test("only a graphic, never a styled label, opens the full-screen image picker", async () => {
  const { available, choose, at, terminal, send, open, close, select, hover } = bound();
  const write = (text: string) => new Promise<void>(done => terminal.write(text, done));
  const label = fixture.candidates.multilingualPath.slice(0, 2);
  try {
    available.mockReturnValue(true);
    await write("\x1b[?1003h" + label);
    expect(send("mousedown")).toBe(true);
    await write("\x1b[?1003l\x1b[?1049h\x1b[H" + label);
    expect(send("mousedown")).toBe(true);
    await write("\x1b[?1003h");
    available.mockReturnValue(false);
    expect(send("mousedown")).toBe(true);
    available.mockReturnValue(true);
    expect(send("mousedown", false)).toBe(true);
    expect(send("mousedown", true, 0, 55)).toBe(true);
    at.mockReturnValue(true);
    expect(send("mousedown", true, 0, 55)).toBe(false);
    send("mouseup", true, 0, 55);
    expect(at).toHaveBeenLastCalledWith(5, 0);
    expect(choose).toHaveBeenCalledOnce();
    choose.mockClear();
    select([0, 0], [2, 0]);
    expect(send("mousedown")).toBe(true);
    select();
    expect(send("mousedown")).toBe(false);
    send("mouseup", true, 0, 25);
    expect(send("mousedown")).toBe(false);
    send("mouseup", false);
    expect(send("mousedown")).toBe(false);
    at.mockReturnValue(false);
    send("mouseup");
    await write("\r\x1b[1;4m" + label);
    // Even the second cell of a wide underlined character is just text.
    expect(send("mousedown")).toBe(true);
    expect(send("mouseup")).toBe(true);
    expect(choose).not.toHaveBeenCalled();
    expect(open).not.toHaveBeenCalled();
    const uri = fixture.osc.wslUriWithJapaneseName;
    hover(uri);
    expect(send("mousedown")).toBe(false);
    send("mouseup");
    expect(open).toHaveBeenCalledExactlyOnceWith([uri], 5, true);
    expect(choose).not.toHaveBeenCalled();
  } finally { close(); }
});

test("only captured Ctrl+left clicks focus and open an OSC 8 destination once", () => {
  const { handler, show, open, focus, hover, range, send, close } = bound();
  try {
    expect(handler.allowNonHttpProtocols).toBe(true);
    const uri = fixture.osc.wslUriWithJapaneseName;
    hover(uri);
    expect(show).toHaveBeenCalledWith(uri, hints.link);
    expect(send("mousedown", false)).toBe(true);
    send("mouseup", false);
    send("mousedown", true, 2);
    send("mouseup", true, 2);
    expect(focus).not.toHaveBeenCalled();
    expect(open).not.toHaveBeenCalled();
    expect(send("mousedown")).toBe(false);
    expect(focus).toHaveBeenCalledOnce();
    send("mouseup");
    handler.activate(mouse("click"), uri, range);
    expect(open).toHaveBeenCalledExactlyOnceWith([uri], 5, true);
    handler.leave!(mouse("mouseleave"), uri, range);
    expect(show).toHaveBeenLastCalledWith("");
  } finally { close(); }
});

test("Ctrl+Shift+C copies the unchanged link target when nothing is selected", async () => {
  const { show, copy, press, hover, close } = bound();
  try {
    const uri = fixture.osc.bidiUri;
    hover(uri);
    expect(show).toHaveBeenLastCalledWith(uri, hints.link);
    expect(press()).toBe(false);
    expect(copy).toHaveBeenCalledExactlyOnceWith(uri);
    await vi.waitFor(() => expect(show).toHaveBeenLastCalledWith(uri, hints.copied));
  } finally { close(); }
});

test("a selection inside an OSC 8 link copies the target and stays", () => {
  const { terminal, show, copy, select, press, hover, close } = bound();
  const clear = vi.spyOn(terminal, "clearSelection");
  try {
    hover("a.png");
    for (const [start, end] of [[3, 10], [5, 8], [3, 4], [9, 10]] as const) {
      select([start, 4], [end, 4]);
      expect(show).toHaveBeenLastCalledWith("a.png", hints.link);
      expect(press()).toBe(false);
      expect(copy).toHaveBeenLastCalledWith("a.png");
    }
    expect(copy).toHaveBeenCalledTimes(4);
    expect(clear).not.toHaveBeenCalled();
  } finally { close(); }
});

test("a selection reaching outside an OSC 8 link leaves Ctrl+Shift+C alone", () => {
  const { show, copy, select, press, hover, close } = bound();
  try {
    hover("a.png");
    for (const [start, end] of [
      [[2, 4], [10, 4]], [[3, 4], [11, 4]], [[5, 3], [8, 4]], [[5, 4], [8, 5]],
    ] as [number, number][][]) {
      select(start, end);
      expect(show).toHaveBeenLastCalledWith("a.png", hints.selection);
      expect(press()).toBe(true);
      expect(press({ repeat: true })).toBe(true);
    }
    expect(copy).not.toHaveBeenCalled();
  } finally { close(); }
});

test("a selection is compared with a link over two rows cell by cell", () => {
  const { show, copy, select, press, handler, close } = bound();
  try {
    handler.hover!(mouse("mousemove"), "a.png", { start: { x: 79, y: 5 }, end: { x: 3, y: 6 } });
    for (const [start, end, hint] of [
      [[78, 4], [3, 5], hints.link], [[0, 5], [2, 5], hints.link], [[79, 4], [80, 4], hints.link],
      [[77, 4], [3, 5], hints.selection], [[78, 4], [4, 5], hints.selection],
    ] as [[number, number], [number, number], string][]) {
      select(start, end);
      expect(show).toHaveBeenLastCalledWith("a.png", hint);
      expect(press()).toBe(hint === hints.selection);
    }
    expect(copy).toHaveBeenCalledTimes(3);
  } finally { close(); }
});

test("a link found in the text is copied only without a selection", async () => {
  const { terminal, provider, show, copy, select, press, close } = bound();
  try {
    await new Promise<void>(done => terminal.write(fixture.copy.savedFileLine, done));
    const link = (await new Promise<ILink[] | undefined>(done => provider.provideLinks(1, done)))![0]!;
    link.hover!(mouse("mousemove"), link.text);
    select([6, 0], [11, 0]);
    expect(show).toHaveBeenLastCalledWith(fixture.copy.savedFileLine, hints.selection);
    expect(press()).toBe(true);
    expect(copy).not.toHaveBeenCalled();
    select();
    expect(show).toHaveBeenLastCalledWith(fixture.copy.savedFileLine, hints.link);
    expect(press()).toBe(false);
    expect(copy).toHaveBeenCalledExactlyOnceWith(fixture.copy.savedFileLine);
  } finally { close(); }
});

test("Ctrl+Shift+C passes without a link under the pointer and while composing", () => {
  const { show, copy, select, press, hover, handler, range, close } = bound();
  try {
    expect(press()).toBe(true);
    select([0, 0], [2, 0]);
    select();
    expect(show).not.toHaveBeenCalled();
    hover("a.png");
    expect(press({ isComposing: true })).toBe(true);
    handler.leave!(mouse("mouseleave"), "a.png", range);
    expect(press()).toBe(true);
    expect(press({ repeat: true })).toBe(true);
    expect(copy).not.toHaveBeenCalled();
  } finally { close(); }
});

test("a repeated Ctrl+Shift+C is consumed without copying the target", () => {
  const { show, copy, select, press, hover, close } = bound();
  try {
    hover("a.png");
    expect(press({ repeat: true })).toBe(false);
    select([4, 4], [6, 4]);
    expect(press({ repeat: true })).toBe(false);
    expect(copy).not.toHaveBeenCalled();
    expect(show).toHaveBeenLastCalledWith("a.png", hints.link);
  } finally { close(); }
});

test("Ctrl+C over a link never copies the target", () => {
  const { copy, select, press, hover, close } = bound();
  try {
    hover("a.png");
    expect(press({ shiftKey: false })).toBe(true);
    select([4, 4], [6, 4]);
    expect(press({ shiftKey: false })).toBe(true);
    expect(copy).not.toHaveBeenCalled();
  } finally { close(); }
});

test("a link target is copied with the present key of the settings, never with Ctrl+C", () => {
  const { copy, press, hover, keys, close } = bound({ copy: ["Ctrl+Shift+Y"] });
  try {
    hover("a.png");
    expect(press()).toBe(true);
    expect(press({ shiftKey: false })).toBe(true);
    expect(copy).not.toHaveBeenCalled();
    expect(press({ key: "Y" })).toBe(false);
    expect(copy).toHaveBeenCalledExactlyOnceWith("a.png");
    keys({ copy: [] });
    for (const options of [{}, { key: "Y" }, { shiftKey: false }]) expect(press(options)).toBe(true);
    keys({});
    expect(press()).toBe(false);
    expect(copy).toHaveBeenCalledTimes(2);
  } finally { close(); }
});

test("the copy notice lasts until the selection changes or the pointer leaves", async () => {
  const { show, select, press, hover, handler, range, close } = bound();
  try {
    hover("a.png");
    for (const [start, end, hint] of [[4, 6, hints.link], [0, 6, hints.selection]] as const) {
      press();
      await vi.waitFor(() => expect(show).toHaveBeenLastCalledWith("a.png", hints.copied));
      select([start, 4], [end, 4]);
      expect(show).toHaveBeenLastCalledWith("a.png", hint);
      select();
    }
    press();
    await vi.waitFor(() => expect(show).toHaveBeenLastCalledWith("a.png", hints.copied));
    handler.leave!(mouse("mouseleave"), "a.png", range);
    expect(show).toHaveBeenLastCalledWith("");
    hover("a.png");
    expect(show).toHaveBeenLastCalledWith("a.png", hints.link);
  } finally { close(); }
});

test("a copy that finishes after the pointer or the selection moved on shows nothing", async () => {
  const { show, copy, select, press, hover, handler, range, close } = bound();
  try {
    for (const next of [
      () => select([0, 4], [6, 4]),
      () => handler.leave!(mouse("mouseleave"), "a.png", range),
      () => { handler.leave!(mouse("mouseleave"), "a.png", range); hover("b.png"); },
    ]) {
      let finish!: () => void;
      copy.mockReturnValueOnce(new Promise<void>(done => { finish = done; }));
      hover("a.png");
      press();
      next();
      const calls = show.mock.calls.length;
      finish();
      await new Promise(done => setTimeout(done));
      expect(show).toHaveBeenCalledTimes(calls);
      select();
    }
  } finally { close(); }
});

test("copying a repository path confirms the relative path", async () => {
  const { terminal, provider, copy, show, press, close } = bound();
  const path = "docs/plans/xxx.md";
  try {
    await new Promise<void>(done => terminal.write(path, done));
    provider.provideLinks(1, links => links?.[0]?.hover?.(mouse("mousemove"), path));
    expect(press()).toBe(false);
    expect(copy).toHaveBeenCalledExactlyOnceWith(path);
    await vi.waitFor(() => expect(show).toHaveBeenLastCalledWith(path, "copiedPath"));
  } finally { close(); }
});

test("copying a detected commit confirms the displayed ID", async () => {
  const { terminal, provider, copy, show, press, close } = bound();
  const id = "a1b2c3d";
  try {
    await new Promise<void>(done => terminal.write(id, done));
    provider.provideLinks(1, links => links?.[0]?.hover?.(mouse("mousemove"), id));
    expect(press()).toBe(false);
    expect(copy).toHaveBeenCalledExactlyOnceWith(id);
    // Repaint before the clipboard promise resolves.
    provider.provideLinks(1, links => links?.[0]?.hover?.(mouse("mousemove"), id));
    await vi.waitFor(() => expect(show).toHaveBeenLastCalledWith(id, "copiedCommit"));
    let finish!: () => void;
    copy.mockReturnValueOnce(new Promise<void>(done => { finish = done; }));
    expect(press()).toBe(false);
    const other = "abcdef0";
    await new Promise<void>(done => terminal.write("\r" + other, done));
    provider.provideLinks(1, links => links?.[0]?.hover?.(mouse("mousemove"), other));
    finish();
    await Promise.resolve();
    expect(show).toHaveBeenLastCalledWith(other, "commitLinkHint");
  } finally { close(); }
});

test("a failed copy of a link target is reported", async () => {
  const { show, copy, report, press, hover, close } = bound();
  try {
    const failure = new Error(fixture.copy.clipboardBusy);
    copy.mockRejectedValueOnce(failure);
    hover("a.png");
    press();
    await vi.waitFor(() => expect(report).toHaveBeenCalledExactlyOnceWith(failure));
    expect(show).toHaveBeenLastCalledWith("a.png", hints.link);
  } finally { close(); }
});

test("unbinding stops following the keys and the selection", () => {
  const { terminal, show, copy, select, press, hover, dispose } = bound();
  hover("a.png");
  dispose();
  select([0, 0], [2, 0]);
  expect(press()).toBe(true);
  expect(copy).not.toHaveBeenCalled();
  expect(show).toHaveBeenCalledOnce();
  terminal.dispose();
});

test("a redraw can replace a text link between press and release", async () => {
  const { terminal, provider, hover, send, open, close } = bound();
  try {
    await new Promise<void>(done => terminal.write(fixture.copy.twoLineSelection, done));
    const link = async (row = 1) =>
      (await new Promise<ILink[] | undefined>(done => provider.provideLinks(row, done)))![0]!;
    const first = await link();
    first.hover!(mouse("mousemove"), first.text);
    send("mousedown");
    first.leave!(mouse("mouseleave"), first.text);
    const next = await link();
    next.hover!(mouse("mousemove"), next.text);
    send("mouseup");
    next.activate(mouse("click"), next.text);
    expect(open).toHaveBeenCalledExactlyOnceWith([fixture.copy.savedFileLine, "a.png"], 1, false);
    const plain = await link(2);
    plain.hover!(mouse("mousemove"), plain.text);
    send("mousedown");
    hover("a.png", 2);
    send("mouseup");
    for (const [uri, y] of [["a.png", 2], ["b.png", 1]] as const) {
      hover("a.png", 1);
      send("mousedown");
      hover(uri, y);
      send("mouseup");
    }
    expect(open).toHaveBeenCalledOnce();
  } finally { close(); }
});

test("a render clears a scrolled target unless xterm already hovered again", async () => {
  const { terminal, hover, render, show, send, open, close } = bound();
  try {
    terminal.resize(30, 2);
    hover("old.png");
    await new Promise<void>(done => terminal.write("\r\n\r\n", done));
    render();
    expect(show).toHaveBeenLastCalledWith("");
    send("mousedown");
    send("mouseup");
    expect(open).not.toHaveBeenCalled();
    await new Promise<void>(done => terminal.write("\r\n", done));
    hover("new.png");
    render();
    expect(show).toHaveBeenLastCalledWith("new.png", hints.link);
  } finally { close(); }
});

test("web links refuse user names and passwords, including long disguised hosts", () => {
  for (const url of ["http://name@example.invalid", "https://:pass@example.invalid",
    "https://github.com" + "a".repeat(5000) + "@evil.example/x"]) {
    expect(classifyTarget(url)).toBe("refused");
    expect(findLinks(url)).toEqual([]);
  }
  expect(classifyTarget("https://example.invalid/@name")).toBe("web");
  expect(findLinks("(https://name)@example.invalid/")).toEqual([]);
  expect(findLinks("[A](https://name@example.invalid)[B](https://example.org)").map(l => l.text))
    .toEqual(["https://example.org"]);
});

test("OSC 8 destinations preserve raw and escaped local spelling", () => {
  for (const path of [fixture.candidates.multilingualPath, fixture.candidates.encodedSpaces, "../a.txt", "file.png:12:3"]) {
    expect(classifyTarget(path)).toBe("relative");
  }
  for (const path of ["file:///C:/x", fixture.targets.wslUri, "/tmp/a.png", "C:\\tmp\\a.png", "~/a"]) {
    expect(classifyTarget(path)).toBe("file");
  }
  expect(classifyTarget(fixture.targets.internationalDomain)).toBe("web");
  for (const url of ["javascript:123", "javascript:alert(1)", "data:text/html,x", "ssh://host", "http://", "//server/share", "\n", ""]) {
    expect(classifyTarget(url)).toBe("refused");
  }
});

test("longest paths first with spaces and delimiters", () => {
  expect(findLinks(fixture.candidates.outputWithJapaneseTerminator)[0]?.candidates).toEqual([
    fixture.candidates.longestCandidate, fixture.candidates.multilingualPath, fixture.candidates.lastFolderAndFile, fixture.candidates.fileFromRoot, "1.png",
  ]);
  for (const line of [
    fixture.candidates.quotedOutput, fixture.candidates.bracketedOutput,
    fixture.candidates.parenthesizedOutput, fixture.candidates.cornerQuotes,
    fixture.candidates.markdownLink, fixture.candidates.singleQuotes,
  ]) {
    expect(findLinks(line)[0]?.candidates).toEqual([fixture.candidates.multilingualPath, fixture.candidates.lastFolderAndFile, fixture.candidates.fileFromRoot, "1.png"]);
  }
  expect(findLinks("x.png, y.gif; z.webp").map(l => l.text)).toEqual(["x.png", "y.gif", "z.webp"]);
  expect(findLinks(fixture.candidates.nestedParentheses)[0]?.text).toBe(fixture.candidates.nestedFileName);
});

test("commands and bracketed prose keep later path starts in order", () => {
  for (const [line, first, wanted] of [
    [fixture.candidates.bashOutput, fixture.candidates.bashCommand, "out.png"],
    [fixture.candidates.parenthesizedReference, fixture.candidates.referenceWithPrefix, "docs/img/a.png"],
    ["cp /tmp/src.txt /home/u/out.png", "/tmp/src.txt /home/u/out.png", "/home/u/out.png"],
    [fixture.candidates.quotedSpacedFilename, fixture.candidates.spacedFilename, fixture.candidates.shortSpacedFilename],
    ["path:~/abc.png", "~/abc.png", "~/abc.png"],
    ["cmd(./out.gif)", "./out.gif", "./out.gif"],
    ["cmd:../out.webp", "../out.webp", "../out.webp"],
  ] as const) {
    const link = findLinks(line)[0]!;
    expect(link.text).toBe(first);
    expect(link.candidates).toContain(wanted);
    expect(line.slice(link.start, link.end)).toBe(first);
  }
});

test("labels and digits cannot supply the letter of a drive", () => {
  expect(findLinks(fixture.conventions.savedAbsoluteFile)[0]?.candidates).toEqual(["/tmp/a.png"]);
  expect(findLinks(fixture.conventions.wroteAbsoluteFile)[0]?.candidates).toEqual(["/home/u/out.png"]);
  expect(findLinks("1C:/tmp/a.png")[0]?.candidates).not.toContain("C:/tmp/a.png");
  expect(findLinks(fixture.conventions.savedWindowsFile)[0]?.text).toBe("C:\\tmp\\a.png");
});

test("ASCII path components do not introduce new absolute or relative paths", () => {
  for (const path of ["./a.png", "../a.png", "public/tmp/shot.png", "public./a.png", "public../a.png", "public~/a.png", "public\\\\wsl$\\D\\a.png"]) {
    expect(findLinks(path)[0]?.candidates).toEqual([path]);
  }
  expect(findLinks("public|/a.png")[0]?.text).toBe("/a.png");
  for (const delimiter of [" ", ":", "=", "(", "[", "{", ",", ";", '"', "'", ">", "<", "|", "*", "@"]) {
    for (const path of ["/tmp/a.png", "./a.png", "../a.png", "~/a.png", "\\\\wsl$\\D\\a.png"]) {
      expect(findLinks(fixture.conventions.label + delimiter + path)[0]?.candidates).toContain(path);
    }
  }
  expect(findLinks(fixture.conventions.japaneseFolder)[0]?.candidates).toEqual([fixture.conventions.japaneseFolder, "/a.png"]);
  expect(findLinks(fixture.conventions.japaneseAbsoluteFile)[0]?.candidates).toContain("/tmp/a.png");
});

test("redirection, pipes and emphasis leave image paths clickable", () => {
  for (const line of ["python plot.py >/tmp/out.png", "|/tmp/out.png|", "**/tmp/out.png**"]) {
    const link = findLinks(line)[0]!;
    expect(line.slice(link.start, link.end)).toBe("/tmp/out.png");
  }
});

test("file URLs keep Japanese punctuation inside names and end before prose", () => {
  for (const [line, url] of [
    [fixture.fileUris.japaneseParentheses, fixture.fileUris.japaneseParentheses],
    [fixture.fileUris.followedByOpen, "file:///tmp/a.png"],
    [fixture.fileUris.quotedWithLineAndColumn, fixture.fileUris.withLineAndColumn],
    [fixture.fileUris.followedByReference, "file:///tmp/a.png"],
    [fixture.fileUris.followedByShow, "file:///tmp/b.gif:4"],
    ["file:///tmp/a.png/b.jpg", "file:///tmp/a.png/b.jpg"],
  ] as const) {
    expect(findLinks(line).map(link => link.text)).toEqual([url]);
  }
  expect(findLinks(fixture.fileUris.commaSeparated).map(link => link.text))
    .toEqual(["file:///tmp/a.png", "file:///tmp/b.png"]);
});

test("compact labels offer the relative path after the whole name", () => {
  for (const [name, path] of [
    [fixture.conventions.savedFile, "out.png"], [fixture.conventions.outputFile, "plots/a.png"],
    ["name:file.jpg", "file.jpg"], [fixture.conventions.savedWithLineAndColumn, "plots/a.png:12:3"],
  ] as const) {
    expect(classifyTarget(name)).toBe("relative");
    expect(findLinks(name)[0]?.candidates).toEqual([name, path]);
  }
});

test("bare timestamped images are relative while drives and URL schemes stay reserved", () => {
  for (const name of ["shot-10:30:00.png", "shot-10:30:00.png:12:3"]) {
    expect(classifyTarget(name)).toBe("relative");
    expect(findLinks(name)[0]?.candidates).toEqual([name]);
  }
  for (const name of ["C:shot.png", "data:shot.png", "javascript:shot.png", "blob:shot.png", "about:shot.png", "ssh://host/a.png"]) {
    expect(classifyTarget(name)).toBe("refused");
    expect(findLinks(name)).toEqual([]);
  }
  expect(findLinks(fixture.conventions.loggingOutput)[0]?.candidates).toEqual(["out.png"]);
});

test("Japanese prose leaves local paths and URL endpoints usable", () => {
  for (const [line, path] of [
    [fixture.japaneseAdjacency.saved, "out.png"], [fixture.conventions.japaneseAbsoluteFile, "/tmp/a.png"],
    [fixture.japaneseAdjacency.absolute, "/tmp/a.png"], [fixture.japaneseAdjacency.windows, fixture.japaneseAdjacency.windowsPath],
    [fixture.japaneseAdjacency.home, "~/a.png"], [fixture.japaneseAdjacency.relative, "out.png"],
    [fixture.japaneseAdjacency.encodedSpace, "%20out.png"], [fixture.japaneseAdjacency.leadingHyphen, "-plot.png"],
  ] as const) expect(findLinks(line)[0]?.candidates).toContain(path);
  expect(findLinks(fixture.conventions.japaneseFolder)[0]?.text).toBe(fixture.conventions.japaneseFolder);
  for (const [line, url] of [
    [fixture.web.japaneseParentheses, "https://example.com/a"],
    [fixture.web.localhostFollowedByOpen, "http://localhost:5173"],
    [fixture.web.followedByReference, "https://example.com"],
    [fixture.web.quotedInternationalDomain, fixture.web.internationalUrl],
  ] as const) expect(findLinks(line).map(l => l.text)).toEqual([url]);
});

test("brackets separate adjacent links while keeping pairs inside each URL", () => {
  const first = "https://example.org/a(b(c))";
  const second = "http://[::1]/?next=https://example.com";
  expect(findLinks(fixture.web.markdownInSentence).map(l => l.text)).toEqual([first]);
  const line = `[A](${first})[B](${second})`;
  const links = findLinks(line);
  expect(links.map(l => l.text)).toEqual([first, second]);
  expect(links.map(l => line.slice(l.start, l.end))).toEqual([first, second]);
  expect(findLinks("[" + second + fixture.web.openAfterBracket).map(l => l.text)).toEqual([second]);
  expect(findLinks("https://example.org/a)b").map(l => l.text)).toEqual(["https://example.org/a)b"]);
});

test("web hostnames keep Japanese letters mixed with ASCII", () => {
  for (const [line, url] of [
    [fixture.web.internationalSubdomainWithPath, fixture.web.internationalSubdomainWithPath],
    [fixture.web.internationalDomainWithNumbers, fixture.web.internationalDomainWithNumbers],
    [fixture.web.internationalBareDomain, fixture.web.internationalBareDomain],
    [fixture.web.internationalFollowedByReference, fixture.web.internationalBareDomain],
  ] as const) expect(findLinks(line).map(link => link.text)).toEqual([url]);
});

test("Japanese prose after a web host can contain another dotted name", () => {
  const links = findLinks(fixture.web.localhostAndRelativeFile);
  expect(links.map(link => link.kind)).toEqual(["web", "relative"]);
  expect(links[0]?.text).toBe("http://localhost:5173");
  expect(links[1]?.candidates).toContain("out.png");
  expect(findLinks(fixture.web.destinationWithJapaneseConnector).map(link => link.text))
    .toEqual(["https://example.com"]);
  expect(findLinks(fixture.web.userInfoWithJapaneseConnector)).toEqual([]);
  expect(findLinks(fixture.web.twoUrlsWithConnector).map(link => link.text))
    .toEqual(["https://example.com", "https://example.org"]);
  expect(findLinks("https://example.com/?next=https://example.org").map(link => link.text))
    .toEqual(["https://example.com/?next=https://example.org"]);
  expect(findLinks(fixture.web.mirror).map(link => link.text))
    .toEqual(["https://example.com", "https://example.org"]);
  for (const url of ["http://localhost:5173", "https://example.com", "http://[::1]"]) {
    expect(findLinks("[" + url + fixture.web.openAfterBracket).map(link => link.text)).toEqual([url]);
  }
  for (const path of ["/tmp/out.png", "C:/shots/a.png", "C:\\shots\\a.png"]) {
    const links = findLinks(fixture.web.downloadPrefix + path + fixture.web.downloadSuffix);
    expect(links.map(link => link.kind)).toEqual(["web", "file"]);
    expect(links[0]?.text).toBe("https://example.com");
    expect(links[1]?.candidates).toContain(path);
  }
});

test("absolute image paths keep punctuation inside the filename", () => {
  for (const [line, path] of [
    [fixture.windows.japaneseSlashPath, fixture.windows.japaneseSlashPath],
    [fixture.windows.japaneseSavedOutput, fixture.windows.japanesePath],
    [fixture.windows.savedApostrophePath, fixture.windows.apostrophePath],
  ] as const) expect(findLinks(line)[0]?.candidates[0]).toBe(path);
  for (const path of [fixture.windows.nonlocalJapaneseShare, fixture.windows.nonlocalApostropheShare]) {
    expect(findLinks(path)).toEqual([]);
  }
  const local = fixture.windows.localTwoFiles;
  expect(findLinks(local)[0]?.candidates).toEqual([local, fixture.windows.lastFile]);
  const wsl = fixture.windows.wslTwoFiles;
  expect(findLinks(wsl)[0]?.candidates).toEqual([wsl]);
  for (const path of ["out.png", "/tmp/out.png"]) {
    expect(findLinks(fixture.windows.comparisonPrefix + path)[0]?.candidates).toContain(path);
  }
});

test("keeps short candidates under the cap and filters each spelling", () => {
  const line = fixture.matching.logPrefix.repeat(100) + "out.png";
  const link = findLinks(line)[0]!;
  expect(link.candidates).toHaveLength(64);
  expect(link.text).toBe(line);
  expect(link.candidates[1]).toBe(fixture.matching.logPrefix.repeat(62) + "out.png");
  expect(link.candidates.at(-1)).toBe("out.png");
  for (const input of [fixture.conventions.loggingOutput, "**out.png**", "|out.png|", fixture.matching.followedByEllipsis]) {
    expect(findLinks(input)[0]?.candidates).toEqual(["out.png"]);
  }
  expect(findLinks("cp //foreign/share/src.txt out.png")[0]?.candidates).toEqual(["out.png"]);
});

test("absolute paths, position suffixes and punctuation", () => {
  for (const path of [
    fixture.matching.windowsPathWithLineAndColumn, fixture.matching.wslLocalhostPath,
    "\\\\wsl$\\Ubuntu\\x.gif", fixture.matching.linuxPath, fixture.matching.homePath, "../img/1.png",
  ]) {
    expect(findLinks(fixture.matching.createdPrefix + path + fixture.matching.japaneseTerminator)[0]?.text).toBe(path);
  }
  for (const line of ["x.png.tmp", "x.pngabc", "x.png/other", "\\\\foreign\\share\\x.png"]) {
    expect(findLinks(line)).toEqual([]);
  }
});

test("URLs are single targets, with balanced parentheses and no trailing prose", () => {
  const urls = ["https://example.org/a(b).png?x=1", "http://example.com/", fixture.columns.encodedDriveUri, fixture.columns.wslUri];
  const matches = findLinks(urls.map(url => "(" + url + ").").join(" "));
  expect(matches.map(l => l.text)).toEqual(urls);
  expect(findLinks(fixture.columns.openWithQuotedSpaces)[0]?.text).toBe(fixture.columns.fileUriWithSpaces);
});

test("inclusive cell ranges count wide graphemes across wrapped rows", () => {
  const cells = (s: string) => Array.from(s, text => ({ text, width: text === fixture.wrapping.wideChar ? 2 : 1 }));
  const links = cellLinks([
    [{text:fixture.wrapping.emoji,width:2}, ...cells(fixture.wrapping.firstRow)], cells(fixture.wrapping.secondRow), cells("g)"),
  ], 7);
  expect(links[0]?.text).toBe(fixture.wrapping.recoveredPath);
  expect(links[0]?.range).toEqual({ start: {x:5,y:7}, end:{x:1,y:9} });
});

test("provider uses xterm's wrapped cells", async () => {
  const terminal = createTerminal();
  try {
    terminal.resize(8, 6);
    await new Promise<void>(done => terminal.write(fixture.wrapping.terminalOutput, done));
    const provider = linkProvider(terminal, {});
    const links = await new Promise<ILink[] | undefined>(done => provider.provideLinks(2, done));
    expect(links?.[0]?.text).toBe(fixture.wrapping.embeddedPath);
    expect(links?.[0]?.range.start).toEqual({ x: 5, y: 1 });
  } finally {
    terminal.dispose();
  }
});

test("repository text links keep the path separate from images, URLs and punctuation", () => {
  const path = "docs/plans/xxx.md";
  for (const text of [path, "src/lib/links.ts", "readme.txt", "Cargo.toml", "README.md", "a/b.json"]) {
    expect(findLinks(text)).toEqual([
      { text, kind: "text", candidates: [text], start: 0, end: text.length },
    ]);
    expect(findLinks("\x60" + text + "\x60")).toEqual([
      { text, kind: "text", candidates: [text], start: 1, end: text.length + 1 },
    ]);
  }
  expect(findLinks('"/tmp/my docs/plans/xxx.md"')).toEqual([]);
  const image = "docs/a.md preview.png";
  expect(findLinks('"' + image + '"').map(link => link.text)).toEqual([image]);
  const pair = findLinks(image);
  expect(pair.map(link => link.text)).toEqual(["docs/a.md", "preview.png"]);
  expect(pair[1]?.candidates).toEqual(["preview.png", image]);
  const url = "https://example.org/" + path;
  expect(findLinks("(" + path + ") img/a.png " + url).map(link => [link.kind, link.text]))
    .toEqual([["text", path], ["relative", "img/a.png"], ["web", url]]);
  for (const prefix of ["../", "a/../", "/", "//server/", "C:/", ".git/", "a/.GIT/", "ssh://host/"]) {
    expect(findLinks(prefix + path), prefix).toEqual([]);
  }
  const cells = Array.from(path, text => ({ text, width: 1 }));
  expect(cellLinks([cells.slice(0, 10), cells.slice(10)], 2)).toMatchObject([{
    kind: "text", text: path, range: { start: { x: 1, y: 2 }, end: { x: 7, y: 3 } },
  }]);
});

test("Codex can print a bold label followed by a relative destination", async () => {
  const { terminal, provider, open, send, show, close } = bound();
  const path = "./docs/demo/example.html";
  const label = fixture.candidates.multilingualPath.slice(0, 2);
  try {
    const line = "\x1b[?1049h\x1b[?1003h\x1b[1m" + label + "\x1b[22m (" + path + ")";
    await new Promise<void>(done => terminal.write(line, done));
    const links = await new Promise<ILink[] | undefined>(done => provider.provideLinks(1, done));
    expect(links?.[0]?.range.start).toEqual({ x: 1, y: 1 });
    links![0]!.hover!(mouse("mousemove"), path);
    expect(show).toHaveBeenLastCalledWith(path, "fileLinkHint");
    send("mousedown");
    send("mouseup");
    expect(open).toHaveBeenCalledExactlyOnceWith([path], 1, false, "text");
    expect(findLinks("[" + label + "](" + path + ")")[0]?.text).toBe(path);
    for (const wrong of ["./../docs/a.md", "a/./b.md", "./.git/x.md", "././a.md"]) {
      expect(findLinks(wrong)).toEqual([]);
    }
  } finally { close(); }
});

test("a bold filename labels the path in parentheses, but a plain filename stays separate", async () => {
  const { terminal, provider, open, send, press, copy, close } = bound();
  try {
    const path = "docs/README.md";
    const write = (text: string) => new Promise<void>(done => terminal.write(text, done));
    const links = () => new Promise<ILink[] | undefined>(done => provider.provideLinks(1, done));
    await write("\x1b[?1049hREADME.md (" + path + ")");
    expect((await links())?.map(link => link.text)).toEqual(["README.md", path]);
    await write("\r\x1b[1mREADME.md\x1b[22m (" + path + ")");
    const result = await links();
    expect(result?.map(link => link.text)).toEqual([path]);
    expect(result![0]!.range.start.x).toBe(1);
    result![0]!.hover!(mouse("mousemove"), path);
    press();
    expect(copy).toHaveBeenCalledWith(path);
    send("mousedown");
    send("mouseup");
    expect(open).toHaveBeenCalledExactlyOnceWith([path], 1, false, "text");
  } finally { close(); }
});

test("a link over a graphic does not become an image picker while hover is missing", async () => {
  const { terminal, send, at, available, choose, close } = bound();
  try {
    at.mockReturnValue(true);
    available.mockReturnValue(true);
    await new Promise<void>(done => terminal.write("\x1b[?1049h\x1b[?1003hdocs/demo.html", done));
    send("mousedown");
    send("mouseup");
    expect(choose).not.toHaveBeenCalled();
  } finally { close(); }
});

test("configured extensions also recognize files directly at the root", () => {
  expect(findLinks("sample.rs")).toEqual([]);
  expect(findLinks("sample.RS", { rs: ["tavluk"] })).toMatchObject([{ text: "sample.RS", kind: "text" }]);
});
