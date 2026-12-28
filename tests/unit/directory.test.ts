import { test, expect } from "vitest";
import { createTerminal } from "../../src/lib/terminal";
import { DirectoryHistory, reported } from "../../src/lib/directory";
import { linksOnLine } from "../../src/lib/links";
import fixture from "../fixtures/directory.json";

test("shell reports supply a local path and keep the WSL hostname separate", () => {
  expect(reported("wsl", fixture.wslReport.encodedPath)).toEqual({ directory: fixture.wslReport.decodedPath, hostname: "host" });
  for (const value of ["file://host//server/share", "//server", "file://host/%2Fserver", "/a/../b", "/a\nb"]) {
    expect(reported("wsl:Test", value)).toBeUndefined();
  }
  for (const value of ["file://host/C:/share", "\\\\server\\share", "//server", "D:relative", "C:\\a\r"]) {
    expect(reported("pwsh", value)).toBeUndefined();
  }
});

test("directory markers are placed during parsing, survive scrolling and leave with history", async () => {
  const term = createTerminal();
  const write = (text: string) => new Promise<void>(done => term.write(text, done));
  try {
    term.resize(40, 3);
    term.options.scrollback = 2;
    const history = new DirectoryHistory(term, "wsl", { directory: "/start" });
    await write("old.png\r\n\x1b]7;file://host/one\x07a.png\r\n\x1b]7;file://host/one\x07b.png\r\n");
    await write("\x1b]7;file://host/two\x1b\\c.png");
    expect(term.markers).toHaveLength(2);
    expect(history.at(1).directory).toBe("/start");
    expect(history.at(linksOnLine(term, 2)[0]!.range.start.y)).toEqual({ directory: "/one", hostname: "host" });
    expect(history.at(4).directory).toBe("/two");
    await write("\r\n\r\n\r\n");
    expect(term.markers).toHaveLength(1);
    expect(history.at(1).directory).toBe("/one");
    expect(history.at(2).directory).toBe("/two");
    await write("\r\n\r\n");
    expect(term.markers).toHaveLength(0);
    expect(history.at(1).directory).toBe("/two");
  } finally { term.dispose(); }
});

test("PowerShell quotes, split OSC, same-line replacement and alternate screen", async () => {
  const term = createTerminal();
  const write = (text: string) => new Promise<void>(done => term.write(text, done));
  try {
    const history = new DirectoryHistory(term, "pwsh", { directory: "~" });
    await write(fixture.powerShellReport.firstChunk);
    await write('1"\x1b\\a.png');
    expect(term.markers).toHaveLength(1);
    expect(history.at(1).directory).toBe(fixture.powerShellReport.directory);
    await write('\r\n\x1b[?1049h\x1b]9;9;"D:\\other"\x07');
    expect(history.at(1).directory).toBe("D:\\other");
    await write("\x1b[H\x1b[2J\x1b[?1049l");
    expect(history.at(1).directory).toBe(fixture.powerShellReport.directory);
    expect(history.at(2).directory).toBe(fixture.powerShellReport.directory);
    await write('\x1b]9;9;"D:\\other"\x07new.png');
    expect(history.at(2).directory).toBe("D:\\other");
  } finally { term.dispose(); }
});

const changes = "\x1b]7;/one\x07one.png\r\n\x1b]7;/two\x07two.png";

test.each([0, 10])("clear and new output in one write with scrollback %i", async scrollback => {
  const term = createTerminal();
  const write = (text: string) => new Promise<void>(done => term.write(text, done));
  try {
    term.resize(40, 3);
    term.options.scrollback = scrollback;
    const history = new DirectoryHistory(term, "wsl", { directory: "/start" });
    await write("old.png\r\nolder.png\r\n" + changes);
    await write("\x1b[H\x1b[2Jnew.png\r\nsecond.png");
    const top = term.buffer.active.baseY;
    if (scrollback) {
      expect(top).toBe(1);
      expect(history.at(1).directory).toBe("/start");
    }
    expect(history.at(top + 1).directory).toBe("/two");
    expect(history.at(top + 2).directory).toBe("/two");
    await write("\x1b[H\x1b[2J\x1b[3Jlast.png\r\nnext.png");
    expect(term.buffer.active.baseY).toBe(0);
    expect(history.at(1).directory).toBe("/two");
    expect(history.at(2).directory).toBe("/two");
  } finally { term.dispose(); }
});

test.each(["\x1b[H\x1b[J", "\x1b[H\x1b[2J", "\x1bc"])("erase %j keeps the latest directory", async erase => {
  const term = createTerminal();
  try {
    const history = new DirectoryHistory(term, "wsl", { directory: "/start" });
    await new Promise<void>(done => term.write(changes + erase + "new.png\r\nnext.png", done));
    expect(term.buffer.active.getLine(0)?.translateToString(true)).toBe("new.png");
    expect(history.at(1).directory).toBe("/two");
    expect(history.at(2).directory).toBe("/two");
    expect(term.markers).toHaveLength(0);
  } finally { term.dispose(); }
});

test("erase below a partial row preserves that row until its marker is trimmed", async () => {
  const term = createTerminal();
  const write = (text: string) => new Promise<void>(done => term.write(text, done));
  try {
    term.resize(40, 3);
    term.options.scrollback = 0;
    const history = new DirectoryHistory(term, "wsl", { directory: "/start" });
    await write(changes + "\x1b[1;8H\x1b[0J\r\nnew.png");
    expect(history.at(1).directory).toBe("/one");
    expect(history.at(2).directory).toBe("/two");
    await write("\r\n\r\nlast.png");
    expect(term.markers).toHaveLength(0);
    expect(history.at(1).directory).toBe("/two");
  } finally { term.dispose(); }
});

test("erasing inside one directory adds no markers and a later report still wins", async () => {
  const term = createTerminal();
  try {
    const history = new DirectoryHistory(term, "wsl", { directory: "/one" });
    await new Promise<void>(done => term.write("line\x1b[J\r\n".repeat(20), done));
    expect(term.markers).toHaveLength(0);
    await new Promise<void>(done => term.write("x\x1b[J\x1b]7;/two\x07\r\na.png\r\nb.png", done));
    const row = term.buffer.active.baseY + term.buffer.active.cursorY + 1;
    expect(history.at(row - 1).directory).toBe("/two");
    expect(history.at(row).directory).toBe("/two");
  } finally { term.dispose(); }
});

test("redrawing the same rows cannot accumulate markers", async () => {
  const term = createTerminal();
  const history = new DirectoryHistory(term, "wsl", { directory: "/" });
  try {
    const redraw = (n: number) => "\x1b[H\x1b]7;file://host/a" + n + "\x07\r\n\x1b]7;file://host/b" + n + "\x07";
    await new Promise<void>(done => term.write(Array.from({ length: 30 }, (_, i) => redraw(i)).join(""), done));
    expect(term.markers).toHaveLength(2);
    expect(history.at(1).directory).toBe("/a29");
    expect(history.at(2).directory).toBe("/b29");
  } finally { term.dispose(); }
});
