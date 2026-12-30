import { afterEach, expect, test, vi } from "vitest";
import { bindLinks, cellLinks, findCommitLinks, findLinks, isCommitToken, linksOnLine } from "../../src/lib/links";
import { createKeymap } from "../../src/lib/keys";
import { DirectoryHistory } from "../../src/lib/directory";
import { createTerminal } from "../../src/lib/terminal";
import fixture from "../fixtures/commit-preview.json";

afterEach(() => vi.restoreAllMocks());

test("commit-links.standalone", () => {
  const { proper, valid, other, overlap } = fixture.terminal;
  expect(findCommitLinks(proper).map(link => link.text)).toEqual(valid);
  expect(findCommitLinks(other)).toEqual([]);
  expect(findLinks(overlap)).toHaveLength(2);
  expect(findCommitLinks(overlap)).toMatchObject([{ text: "abcde", start: overlap.lastIndexOf("abcde") }]);

  for (const length of [4, 40, 64]) expect(findCommitLinks("a".repeat(length))).toHaveLength(1);
  for (const length of [0, 3, 65]) expect(findCommitLinks("a".repeat(length))).toHaveLength(0);
  expect(isCommitToken("aaaa\n")).toBe(false);
  expect(findCommitLinks("\x1b[31mabcd")).toEqual([]);
});

test("commit-links.prose-and-push-ranges", () => {
  for (const { line, hashes } of fixture.terminal.recognized) {
    const links = findCommitLinks(line);
    expect(links.map(link => link.text), line).toEqual(hashes);
    for (const link of links) {
      expect(line.slice(link.start, link.end)).toBe(link.text);
      expect(link.candidates).toEqual([link.text]);
    }
  }
});

test("commit-links.excludes-fields-paths-and-diff-index", () => {
  for (const line of fixture.terminal.excluded) {
    expect(findCommitLinks(line), line).toEqual([]);
  }
});

test("commit-links.image-overlap", () => {
  const { hash, punctuation, relative, space, absolute, filename } = fixture.terminal.imageOverlap;
  for (const [line, image] of [[punctuation, relative], [space, absolute], [filename, filename]] as const) {
    const links = findLinks(line);
    expect(links).toMatchObject([{ text: image }]);
    expect(findCommitLinks(line, links).map(link => link.text)).toEqual(line === filename ? [] : [hash]);
  }
});

test("commit-links.range-coordinates", () => {
  const { rangeCoordinates } = fixture.terminal;
  const cells = Array.from(rangeCoordinates, (text, index) => ({ text, width: index === 0 ? 2 : 1 }));
  expect(cellLinks([cells.slice(0, 5), cells.slice(5)], 3)).toMatchObject([
    {
      text: "a1b2c3d",
      start: 3,
      end: 10,
      range: { start: { x: 4, y: 3 }, end: { x: 4, y: 4 } },
    },
    {
      text: "0b2c3d4",
      start: 12,
      end: 19,
      range: { start: { x: 7, y: 4 }, end: { x: 13, y: 4 } },
    },
  ]);
});

function boundCommitLinks() {
  const terminal = createTerminal();
  const element = new EventTarget();
  const view = new EventTarget();
  Object.defineProperty(element, "ownerDocument", { value: { defaultView: view } });
  Object.defineProperties(terminal, {
    element: { value: element },
    onRender: { value: () => ({ dispose() {} }) },
    onSelectionChange: { value: () => ({ dispose() {} }) },
  });
  const write = (text: string) => new Promise<void>(done => terminal.write(text, done));
  const selection = vi.spyOn(terminal, "hasSelection").mockReturnValue(false);
  vi.spyOn(terminal, "focus").mockImplementation(() => {});
  const open = vi.fn();
  const register = vi.spyOn(terminal, "registerLinkProvider");
  const dispose = bindLinks(terminal, vi.fn(), open, vi.fn(), () => createKeymap({}));
  const passedUp = vi.fn();
  element.addEventListener("mouseup", passedUp);
  const emit = (type: string, options?: Partial<Pick<MouseEvent,
    "button" | "buttons" | "clientX" | "clientY" | "ctrlKey" | "altKey" | "shiftKey" | "metaKey">>) => {
    const event = Object.assign(new Event(type, { cancelable: true }), {
      button: 0, buttons: type === "mouseup" ? 0 : 1, clientX: 20, clientY: 20, ctrlKey: true,
    }, options);
    return (type === "mousemove" || type === "blur" ? view : element).dispatchEvent(event);
  };
  const provider = register.mock.calls[0]![0];
  const hover = () => provider.provideLinks(1, links => links?.[0]?.hover?.({} as MouseEvent, links[0].text));
  return {
    terminal, write, selection, open, hover, emit, passedUp,
    close() { dispose(); terminal.dispose(); },
  };
}

test("commit-links.control-click-in-normal-and-alternate-buffers", async () => {
  const { terminal, write, selection, open, hover, emit, close } = boundCommitLinks();
  const { proper, valid, old, oldHost, current, currentHost } = fixture.terminal;
  const history = new DirectoryHistory(terminal, "wsl", { directory: old, hostname: oldHost });
  try {
    await write(proper);
    hover();
    expect(history.at(linksOnLine(terminal, 1)[0]!.range.start.y)).toEqual({ directory: old, hostname: oldHost });
    expect(emit("mousedown", { ctrlKey: false })).toBe(true);
    emit("mouseup", { ctrlKey: false });
    selection.mockReturnValue(true);
    expect(emit("mousedown")).toBe(true);
    emit("mouseup");
    expect(open).not.toHaveBeenCalled();

    selection.mockReturnValue(false);
    expect(emit("mousedown")).toBe(false);
    await write("\x1b[H\x1b[2J" + valid[1]);
    emit("mouseup");
    expect(open).not.toHaveBeenCalled();

    await write("\x1b[?1049h\x1b]7;file://" + currentHost + current + "\x07" + proper);
    hover();
    expect(terminal.buffer.active.type).toBe("alternate");
    expect(history.at(linksOnLine(terminal, 1)[0]!.range.start.y)).toEqual({ directory: current, hostname: currentHost });
    expect(emit("mousedown")).toBe(false);
    emit("mouseup");
    expect(open).toHaveBeenCalledExactlyOnceWith([valid[0]], 1, false, "commit");
  } finally { close(); }
});

test("commit-links.redraw-keeps-only-the-same-id-at-the-same-cells-in-the-same-buffer", async () => {
  const { write, open, hover, emit, close } = boundCommitLinks();
  const id = fixture.commit.id.slice(0, 12);
  try {
    await write(id);
    hover();
    const clickThrough = async (redraw: string) => {
      expect(emit("mousedown")).toBe(false);
      await write(redraw);
      hover();
      emit("mouseup");
    };
    await clickThrough("\x1b[?1049h\x1b[H" + id);
    expect(open).not.toHaveBeenCalled();
    await clickThrough("\r " + id);
    expect(open).not.toHaveBeenCalled();
    await clickThrough("\r " + id);
    expect(open).toHaveBeenCalledExactlyOnceWith([id], 1, false, "commit");
  } finally { close(); }
});

test("commit-links.drag-threshold-is-per-axis-and-sticky", async () => {
  const { write, open, hover, emit, passedUp, close } = boundCommitLinks();
  const id = fixture.commit.id.slice(0, 12);
  try {
    await write(id);
    hover();
    for (const point of [{ clientX: 24 }, { clientY: 16 }]) {
      expect(emit("mousedown")).toBe(false);
      expect(emit("mousemove", point)).toBe(true);
      expect(emit("mousemove")).toBe(true);
      emit("mouseup");
      expect(open).not.toHaveBeenCalled();
    }

    expect(emit("mousedown")).toBe(false);
    emit("mouseup", { clientX: 24 });
    expect(open).not.toHaveBeenCalled();

    expect(emit("mousedown")).toBe(false);
    const inside = { clientX: 23, clientY: 17 };
    expect(emit("mousemove", inside)).toBe(true);
    emit("mouseup", inside);
    expect(open).toHaveBeenCalledExactlyOnceWith([id], 1, false, "commit");
    expect(passedUp).not.toHaveBeenCalled();
  } finally { close(); }
});

test("commit-links.canceled-press-does-not-open", async () => {
  const { write, open, hover, emit, selection, passedUp, close } = boundCommitLinks();
  const id = fixture.commit.id.slice(0, 12);
  try {
    await write(id);
    hover();
    for (const modifier of [{ ctrlKey: false }, { shiftKey: true }, { altKey: true }, { metaKey: true }]) {
      expect(emit("mousedown")).toBe(false);
      emit("mouseup", modifier);
    }
    expect(emit("mousedown")).toBe(false);
    selection.mockReturnValue(true);
    emit("mouseup");
    selection.mockReturnValue(false);
    expect(open).not.toHaveBeenCalled();

    expect(emit("mousedown")).toBe(false);
    emit("blur");
    emit("mouseup");
    expect(open).not.toHaveBeenCalled();
    expect(passedUp).not.toHaveBeenCalled();

    expect(emit("mousedown")).toBe(false);
    emit("mousemove", { buttons: 0 });
    emit("mouseup");
    expect(open).not.toHaveBeenCalled();
    expect(passedUp).toHaveBeenCalledOnce();

    expect(emit("mousedown")).toBe(false);
    expect(emit("mousedown", { ctrlKey: false })).toBe(true);
    emit("mouseup");
    expect(open).not.toHaveBeenCalled();
    expect(passedUp).toHaveBeenCalledTimes(2);
  } finally { close(); }
});

test("a repository path opens only on a deliberate Ctrl+click on the same text", async () => {
  const { write, open, hover, emit, close, selection } = boundCommitLinks();
  const path = "docs/plans/xxx.md";
  try {
    await write("\x1b[?1049h" + path);
    hover();
    expect(emit("mousedown", { ctrlKey: false })).toBe(true);
    emit("mouseup", { ctrlKey: false });
    selection.mockReturnValue(true);
    expect(emit("mousedown")).toBe(true);
    emit("mouseup");
    selection.mockReturnValue(false);
    expect(emit("mousedown")).toBe(false);
    emit("mouseup", { clientX: 26 });
    expect(emit("mousedown")).toBe(false);
    await write("\rdocs/plans/yyy.md");
    emit("mouseup");
    expect(open).not.toHaveBeenCalled();
    await write("\r" + path);
    hover();
    expect(emit("mousedown")).toBe(false);
    hover();
    emit("mouseup");
    expect(open).toHaveBeenCalledExactlyOnceWith([path], 1, false, "text");
  } finally { close(); }
});

test.each(["a.png", "https://example.org"])("drag and blur also cancel external links: %s", async text => {
  const { write, open, hover, emit, close } = boundCommitLinks();
  try {
    await write(text);
    hover();
    for (const cancel of ["mousemove", "blur"]) {
      expect(emit("mousedown")).toBe(false);
      emit(cancel, { clientX: 30 });
      emit("mouseup");
    }
    expect(open).not.toHaveBeenCalled();
    emit("mousedown");
    emit("mouseup");
    expect(open).toHaveBeenCalledOnce();
  } finally { close(); }
});
