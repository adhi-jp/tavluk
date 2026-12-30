import { expect, test, vi } from "vitest";
import { Terminal } from "@xterm/xterm";
import { FitAddon } from "@xterm/addon-fit";
import { WebglAddon } from "@xterm/addon-webgl";
import { bindInput, createTerminal, Display, type AskPaste } from "../../src/lib/terminal";
import { InputQueue } from "../../src/lib/input";
import { deferred } from "./deferred";
import { defaults } from "../../src/lib/settings";
import { ipc } from "../../src/lib/ipc";
import { createKeymap } from "../../src/lib/keys";
import fixture from "../fixtures/terminal.json";

const standard = () => createKeymap({});

test("live settings can only raise scrollback, while new terminals use the current value", () => {
  const displays: Display[] = [];
  try {
    vi.stubGlobal("ResizeObserver", class { observe() {} disconnect() {} });
    vi.stubGlobal("getComputedStyle", () => ({ visibility: "hidden" }));
    vi.spyOn(Terminal.prototype, "open").mockImplementation(() => {});
    const make = (scrollback: number) => {
      const input = new InputQueue(1, { id: displays.length + 1, generation: 1 }, vi.fn(), vi.fn());
      const display = new Display(new EventTarget() as HTMLElement, input, vi.fn(), vi.fn(), vi.fn(), standard, { ...defaults, scrollback });
      displays.push(display);
      return display;
    };
    const first = make(500);
    first.configure({ ...defaults, scrollback: 1, font_size: 21 });
    expect(first.terminal.options.scrollback).toBe(500);
    expect(first.terminal.options.fontSize).toBe(21);
    expect(make(1).terminal.options.scrollback).toBe(1);
    first.configure({ ...defaults, scrollback: 5000 });
    first.configure(defaults);
    expect(first.terminal.options.scrollback).toBe(5000);
  } finally {
    for (const display of displays) display.dispose();
    vi.restoreAllMocks();
    vi.unstubAllGlobals();
  }
});

test("show measures with the selected renderer and never sends the temporary width", () => {
  const host = Object.assign(new EventTarget(), { clientWidth: 1300, clientHeight: 700 }) as HTMLElement;
  const resize = vi.fn();
  let gpu = false;
  let screen: Display | undefined;
  try {
    vi.stubGlobal("ResizeObserver", class { observe() {} disconnect() {} });
    vi.stubGlobal("getComputedStyle", () => ({ visibility: "visible" }));
    vi.spyOn(Terminal.prototype, "open").mockImplementation(() => {});
    vi.spyOn(WebglAddon.prototype, "activate").mockImplementation(() => { gpu = true; });
    vi.spyOn(FitAddon.prototype, "proposeDimensions").mockImplementation(() => ({
      cols: gpu ? 145 : 132, rows: 30,
    }));
    const input = new InputQueue(1, { id: 1, generation: 1 }, vi.fn(), vi.fn());
    screen = new Display(host, input, resize, vi.fn(), vi.fn(), standard);
    expect(screen.terminal.cols).toBe(145);
    screen.show(true);
    screen.show(false);
    gpu = false;
    screen.configure({ ...defaults, font_size: 16 });
    expect(screen.terminal.options.fontSize).toBe(16);
    expect(screen.terminal.cols).toBe(145);
    screen.show(true);
    expect(screen.terminal.cols).toBe(145);
    expect(resize).not.toHaveBeenCalled();
    screen.show(false);
    gpu = false;
    screen.configure({ ...defaults, font_size: 17 });
    screen.configure({ ...defaults, font_size: 18 });
    expect(resize).not.toHaveBeenCalled();
    vi.spyOn(FitAddon.prototype, "proposeDimensions").mockReturnValue({ cols: 102, rows: 27 });
    screen.show(true);
    expect(resize).toHaveBeenCalledExactlyOnceWith(expect.objectContaining({ cols: 102, rows: 27 }));
    vi.spyOn(FitAddon.prototype, "proposeDimensions").mockReturnValue({ cols: 94, rows: 24 });
    screen.configure({ ...defaults, font_size: 19, line_height: 1.2 });
    expect(screen.terminal.options.fontSize).toBe(19);
    expect(screen.terminal.options.lineHeight).toBe(1.2);
    expect(resize).toHaveBeenCalledWith(expect.objectContaining({ cols: 94, rows: 24 }));
  } finally {
    screen?.dispose();
    vi.restoreAllMocks();
    vi.unstubAllGlobals();
  }
});

test("a split inline PNG in a hidden full-screen tab can move without a retransmission or cursor change", async () => {
  let display: Display | undefined;
  try {
    vi.stubGlobal("ResizeObserver", class { observe() {} disconnect() {} });
    vi.stubGlobal("getComputedStyle", () => ({ visibility: "hidden" }));
    vi.spyOn(Terminal.prototype, "open").mockImplementation(() => {});
    const decode = vi.fn(async (_source: Blob, options?: ImageBitmapOptions) => ({
      width: options?.resizeWidth ?? 64, height: options?.resizeHeight ?? 48, close() {},
    }));
    vi.stubGlobal("window", { createImageBitmap: decode });
    vi.stubGlobal("createImageBitmap", decode);
    const send = vi.fn().mockResolvedValue(true);
    const input = new InputQueue(1, { id: 1, generation: 1 }, send, vi.fn());
    display = new Display(new EventTarget() as HTMLElement, input, vi.fn(), vi.fn(), vi.fn(), standard);
    const { terminal, images } = display;
    const write = (data: string) => new Promise<void>(resolve => terminal.write(data, resolve));
    const png = fixture.output.png;
    await write("\x1b[?1049h\x1b[2;4H\x1b_Ga=T,t=d,f=100,c=8,r=3,q=2,i=7,m=1,C=1;" + png.slice(0, 80) + "\x1b\\");
    expect(decode).not.toHaveBeenCalled();
    await write("\x1b_Gm=0,q=2;" + png.slice(80) + "\x1b\\\x1b[6n");
    expect(decode).toHaveBeenCalled();
    expect(images.storageUsage).toBeGreaterThan(0);
    expect(send.mock.calls.map(call => call[2])).toEqual(["\x1b[2;4R"]);
    // Codex moves the thumbnail up when the composer grows, without resending the PNG.
    const place = "\x1b_Ga=p,i=7,c=8,r=3,C=1,q=2;\x1b\\";
    // A stale tile still draws a placeholder even when the bitmap is gone.
    type Cell = { extended: { payload?: unknown } };
    const tile = (x: number, y: number) => (terminal.buffer.active.getLine(y)?.getCell(x) as unknown as Cell).extended.payload;
    expect(tile(3, 3)).toBeDefined();
    expect(images.getImageAtBufferCell(3, 1)).toBeDefined();
    await write("\x1b[1;4H\x1b_Ga=d,d=i,i=7,q=2;\x1b\\");
    expect(images.storageUsage).toBe(0);
    await write(place);
    expect(images.getImageAtBufferCell(3, 0)).toBeDefined();
    expect(images.getImageAtBufferCell(3, 3)).toBeUndefined();
    expect(tile(3, 3)).toBeUndefined();
    expect(terminal.buffer.active.cursorY).toBe(0);
    // Removing one attachment must not leave a placeholder beside the other.
    await write("\x1b[1;14H\x1b_Ga=T,t=d,f=100,c=8,r=3,q=2,i=9,C=1;" + png + "\x1b\\");
    expect(images.getImageAtBufferCell(13, 0)).toBeDefined();
    await write("\x1b_Ga=d,d=I,i=9,q=2;\x1b\\");
    expect(tile(13, 0)).toBeUndefined();
    expect(images.getImageAtBufferCell(3, 0)).toBeDefined();
    await write("\x1b_Ga=d,d=I,i=7,q=2;\x1b\\");
    await write(place);
    expect(images.storageUsage).toBe(0);
    // At 125% scaling three rows round up to 53 pixels. Drawing them at
    // the bottom must not scroll the first line off the alternate screen.
    Object.defineProperty(terminal, "dimensions", { value: { css: { cell: { width: 8.8, height: 17.6 } } } });
    const canvas = { width: 0, height: 0, getContext: () => ({ drawImage() {} }) };
    vi.stubGlobal("document", { createElement: () => canvas });
    await write("\x1b[HX\x1b[" + (terminal.rows - 2) + ";1H");
    await write("\x1b_Ga=T,t=d,f=100,c=8,r=3,q=2,i=8,m=0,C=1;" + png + "\x1b\\");
    expect(images.storageUsage).toBeGreaterThan(0);
    expect(terminal.buffer.active.getLine(0)?.translateToString(true)).toBe("X");
    expect(terminal.buffer.active.cursorY).toBe(terminal.rows - 3);
    await write("\x1b[?1049l");
    expect(images.storageUsage).toBe(0);
  } finally {
    display?.dispose();
    vi.restoreAllMocks();
    vi.unstubAllGlobals();
  }
});

test("terminal parses graphemes and answers DA1 without a renderer", async () => {
  const term = createTerminal();
  try {
    const key = { id: 9, generation: 2 };
    const send = vi.fn().mockResolvedValue(true);
    bindInput(term, new InputQueue(2, key, send, vi.fn()), vi.fn(), vi.fn(), new EventTarget(), standard);
    expect(term.unicode.activeVersion).toBe("15-graphemes");
    expect(term.options.windowsPty).toMatchObject({ backend: "conpty", buildNumber: 21376 });
    expect(term.options.rescaleOverlappingGlyphs).toBe(true);
    const text = fixture.output.unicodeAndQueries;
    const bytes = new TextEncoder().encode(text);
    await new Promise<void>(resolve => {
      term.write(bytes.slice(0, 1));
      term.input("x", true);
      term.write(bytes.slice(1), resolve);
    });
    expect(term.buffer.active.cursorX).toBe(4);
    expect(send.mock.calls).toEqual([[2, key, "x", false, 0], [2, key, "\x1b[?1;2c", true, 0]]);
  } finally {
    term.dispose();
  }
});

test("a paste uses xterm newline conversion and the current bracketed paste mode", async () => {
  const term = createTerminal();
  const key = { id: 9, generation: 2 };
  const send = vi.fn().mockResolvedValue(true);
  const report = vi.fn();
  try {
    // The headless test has no DOM. paste clears this field after sending the text.
    Object.assign(Reflect.get(term, "_core"), { textarea: { value: "" } });
    const handler = vi.spyOn(term, "attachCustomKeyEventHandler");
    vi.spyOn(ipc, "paste").mockResolvedValue(fixture.paste.clipboardText);
    bindInput(term, new InputQueue(2, key, send, report), report, async () => true, new EventTarget(), standard);
    const paste = () => handler.mock.calls[0]![0]({
      type: "keydown", key: "v", ctrlKey: true, preventDefault() {},
    } as KeyboardEvent);
    for (const op of ["h", "l"]) {
      await new Promise<void>(resolve => term.write("\x1b[?2004" + op, resolve));
      expect(paste()).toBe(false);
    }
    await vi.waitFor(() => expect(send.mock.calls).toEqual([
      [2, key, fixture.paste.bracketedText, false, 0, true],
      [2, key, fixture.paste.normalizedText, false, 0],
    ]));
    expect(report).not.toHaveBeenCalled();
  } finally {
    vi.restoreAllMocks();
    term.dispose();
  }
});

test("copying ends the selection so that the next Ctrl+C reaches the program", async () => {
  const term = createTerminal();
  try {
    const copy = vi.spyOn(ipc, "copy").mockResolvedValue();
    const attach = vi.spyOn(term, "attachCustomKeyEventHandler");
    bindInput(term, new InputQueue(1, { id: 1, generation: 1 }, vi.fn(), vi.fn()), vi.fn(), vi.fn(), new EventTarget(), standard);
    const press = attach.mock.calls[0]![0];
    const key = { type: "keydown", key: "c", code: "KeyC", ctrlKey: true, preventDefault: vi.fn() } as unknown as KeyboardEvent;
    // Only an opened terminal has a selection of its own.
    let selected = "text";
    vi.spyOn(term, "hasSelection").mockImplementation(() => !!selected);
    vi.spyOn(term, "getSelection").mockImplementation(() => selected);
    vi.spyOn(term, "clearSelection").mockImplementation(() => { selected = ""; });
    expect(press(key)).toBe(false);
    expect(copy).toHaveBeenCalledExactlyOnceWith("text");
    // The same press, still held down, repeats: it must not reach the program as an interrupt.
    const repeat = { ...key, repeat: true, preventDefault: vi.fn() } as unknown as KeyboardEvent;
    expect(press(repeat)).toBe(false);
    expect(repeat.preventDefault).toHaveBeenCalledOnce();
    // Another key that goes down and up meanwhile does not end this.
    for (const type of ["keydown", "keyup"]) {
      expect(press({ type, key: "Shift", code: "ShiftLeft", ctrlKey: true, preventDefault() {} } as unknown as KeyboardEvent)).toBe(true);
    }
    expect(press(repeat)).toBe(false);
    expect(press({ type: "keyup", key: "c", code: "KeyC", ctrlKey: true } as unknown as KeyboardEvent)).toBe(true);
    expect(press(key)).toBe(true);
    // Without a copy before it, a held Ctrl+C keeps interrupting.
    expect(press(repeat)).toBe(true);
    expect(copy).toHaveBeenCalledOnce();
  } finally {
    term.dispose();
    vi.restoreAllMocks();
  }
});

function pasting(clipboard: string, written: Record<string, string[]> = {}) {
  let keymap = createKeymap(written);
  const terminal = createTerminal();
  const focus = vi.fn();
  // The headless test has no DOM. paste clears this field after sending the text.
  Object.assign(Reflect.get(terminal, "_core"), { textarea: { value: "", focus } });
  const attach = vi.spyOn(terminal, "attachCustomKeyEventHandler");
  let selected = "";
  vi.spyOn(terminal, "hasSelection").mockImplementation(() => !!selected);
  vi.spyOn(terminal, "getSelection").mockImplementation(() => selected);
  vi.spyOn(terminal, "clearSelection").mockImplementation(() => { selected = ""; });
  const read = vi.spyOn(ipc, "paste").mockResolvedValue(clipboard);
  const copy = vi.spyOn(ipc, "copy").mockResolvedValue();
  const send = vi.fn().mockResolvedValue(true);
  const answer = deferred<boolean>();
  const ask = vi.fn<AskPaste>().mockReturnValue(answer.promise);
  const host = new EventTarget();
  const element = new EventTarget();
  vi.spyOn(terminal, "element", "get").mockReturnValue(element as HTMLElement);
  // Listeners of xterm sit below the host and must not see a click that belongs to Tavluk.
  const mouse = (type: string, button: number, shiftKey = false, ctrlKey = false) => {
    const event = Object.assign(new Event(type, { bubbles: true, cancelable: true }), { button, shiftKey, ctrlKey });
    const stop = vi.spyOn(event, "stopPropagation");
    host.dispatchEvent(event);
    // The link handler consumes a Ctrl+click before xterm can start a selection.
    if (!ctrlKey && !event.defaultPrevented) element.dispatchEvent(event);
    return stop.mock.calls.length === 0;
  };
  const report = vi.fn();
  bindInput(terminal, new InputQueue(1, { id: 1, generation: 1 }, send, vi.fn()), report, ask, host, () => keymap);
  return {
    terminal, focus, read, copy, send, ask, answer, mouse, report,
    sent: () => send.mock.calls.map(call => call[2]),
    select(text: string) {
      selected = text;
      Reflect.get(terminal, "_core")._onSelectionChange.fire();
    },
    write: (text: string) => new Promise<void>(resolve => terminal.write(text, resolve)),
    keys(next: Record<string, string[]>) { keymap = createKeymap(next); },
    // What reaches xterm, and whether the browser may still act.
    type(name: string) {
      const parts = name.split("+");
      const preventDefault = vi.fn();
      const passed = attach.mock.calls[0]![0]({
        type: "keydown", key: parts.at(-1), ctrlKey: parts.includes("Ctrl"), altKey: parts.includes("Alt"),
        shiftKey: parts.includes("Shift"), preventDefault,
      } as unknown as KeyboardEvent);
      return { passed, prevented: preventDefault.mock.calls.length > 0 };
    },
    // True if xterm would see the event of the browser.
    nativePaste() {
      const event = new Event("paste", { bubbles: true, cancelable: true });
      const stop = vi.spyOn(event, "stopPropagation");
      host.dispatchEvent(event);
      return { passed: stop.mock.calls.length === 0, prevented: event.defaultPrevented };
    },
    press: () => attach.mock.calls[0]![0]({
      type: "keydown", key: "v", ctrlKey: true, preventDefault() {},
    } as KeyboardEvent),
    // True for each half that reaches the program.
    rightClick: (shiftKey = false) => [mouse("mousedown", 2, shiftKey), mouse("contextmenu", 2, shiftKey)],
    async settled() {
      await vi.waitFor(() => expect(read).toHaveBeenCalled());
      await new Promise(resolve => setTimeout(resolve));
    },
    close() { terminal.dispose(); vi.restoreAllMocks(); },
  };
}

test("only a user Enter from xterm outside paste capture is marked", async () => {
  const terminal = pasting("\r");
  const key = { id: 1, generation: 1 };
  try {
    terminal.press();
    terminal.answer.resolve(true);
    await vi.waitFor(() => expect(terminal.send.mock.calls).toEqual([[1, key, "\r", false, 0]]));

    terminal.terminal.input("\r", true);
    terminal.terminal.input("\r", false);
    terminal.terminal.input("\x1b\r", true);
    Reflect.get(terminal.terminal, "_core").coreService.triggerBinaryEvent("\r");
    await vi.waitFor(() => expect(terminal.send.mock.calls.slice(1)).toEqual([
      [1, key, "\r", false, 0, undefined, true],
      [1, key, "\r", true, 0],
      [1, key, "\x1b\r", false, 0],
      [1, key, [13], false, 0],
    ]));
  } finally { terminal.close(); }
});

test.each([false, true])("literal frames in an unbracketed paste carry no flag when mode is ignored: %s", async ignored => {
  const literal = "\x1b[200~\r\t\x1b[201~";
  const t = pasting(literal);
  try {
    if (ignored) {
      await t.write("\x1b[?2004h");
      t.terminal.options.ignoreBracketedPasteMode = true;
    }
    t.press();
    t.answer.resolve(true);
    await vi.waitFor(() => expect(t.send.mock.calls).toEqual([
      [1, { id: 1, generation: 1 }, literal, false, 0],
    ]));
  } finally { t.close(); }
});

test.each([
  ["a\nb", false, true], ["a\n", false, true], ["a\rb", false, true], ["a", false, false],
  ["a\nb", true, false], ["a\n", true, false],
])("Ctrl+V of %j with bracketed paste %s asks: %s", async (text, bracketed, asks) => {
  const t = pasting(text);
  try {
    if (bracketed) await t.write("\x1b[?2004h");
    t.press();
    await t.settled();
    if (asks) {
      expect(t.ask).toHaveBeenCalledExactlyOnceWith(text, true);
      expect(t.send).not.toHaveBeenCalled();
    } else {
      expect(t.ask).not.toHaveBeenCalled();
      const plain = text.replace("\n", "\r");
      expect(t.sent()).toEqual([bracketed ? `\x1b[200~${plain}\x1b[201~` : plain]);
    }
  } finally { t.close(); }
});

test.each([
  ["a\r\nb", false, true], ["a\nb", true, true], ["a\n", true, true], ["a", false, false], ["a", true, false],
])("a right click with %j and bracketed paste %s asks: %s", async (text, bracketed, asks) => {
  const t = pasting(text);
  try {
    if (bracketed) await t.write("\x1b[?2004h");
    expect(t.rightClick()).toEqual([false, false]);
    expect(t.focus).toHaveBeenCalled();
    await t.settled();
    if (asks) {
      expect(t.ask).toHaveBeenCalledExactlyOnceWith(text, !bracketed);
      expect(t.send).not.toHaveBeenCalled();
    } else {
      expect(t.ask).not.toHaveBeenCalled();
      expect(t.sent()).toEqual([bracketed ? `\x1b[200~${text}\x1b[201~` : text]);
    }
  } finally { t.close(); }
});

test("without text in the clipboard only Ctrl+V reaches the program", async () => {
  const t = pasting("");
  try {
    t.rightClick();
    await t.settled();
    expect(t.send).not.toHaveBeenCalled();
    t.press();
    await vi.waitFor(() => expect(t.sent()).toEqual(["\x16"]));
  } finally { t.close(); }
});

test.each(["Ctrl+c", "mouse"])("a failed copy with %s leaves the selection for a retry", async method => {
  const t = pasting("");
  try {
    t.select("text");
    t.copy.mockRejectedValueOnce("busy");
    if (method === "mouse") t.rightClick();
    else t.type(method);
    await Promise.resolve();
    expect(t.report).toHaveBeenCalledExactlyOnceWith("busy");
    expect(t.terminal.getSelection()).toBe("text");
    expect(t.type("Ctrl+c")).toEqual(taken);
    await Promise.resolve();
    expect(t.copy).toHaveBeenCalledTimes(2);
    expect(t.terminal.hasSelection()).toBe(false);
  } finally { t.close(); }
});

test("a deliberate second copy of a selection follows an intervening link copy", async () => {
  const t = pasting("");
  t.copy.mockRestore();
  const invoke = vi.fn().mockResolvedValue(undefined);
  vi.stubGlobal("window", { __TAURI_INTERNALS__: { invoke } });
  try {
    t.select("text");
    t.type("Ctrl+c");
    void ipc.copy("target");
    t.rightClick();
    await vi.waitFor(() => expect(invoke.mock.calls.map(([, arg]) => arg.text)).toEqual(["text", "target", "text"]));
    await Promise.resolve();
    expect(t.terminal.hasSelection()).toBe(false);
  } finally { t.close(); vi.unstubAllGlobals(); }
});

test("opening a link during a copy leaves the original selection eligible for clearing", async () => {
  const t = pasting("");
  try {
    t.select("text");
    t.type("Ctrl+c");
    t.mouse("mousedown", 0, false, true);
    await Promise.resolve();
    expect(t.terminal.hasSelection()).toBe(false);
  } finally { t.close(); }
});

test("a pending copy cannot cancel a Shift drag before xterm reports the new selection", async () => {
  const t = pasting("");
  try {
    t.select("text");
    t.type("Ctrl+c");
    t.mouse("mousedown", 0, true);
    await Promise.resolve();
    expect(t.terminal.clearSelection).not.toHaveBeenCalled();
  } finally { t.close(); }
});

test.each([true, false])("copy keeps an identical reselection (before mouse release: %s)", async beforeRelease => {
  const t = pasting("");
  try {
    t.select("same");
    t.mouse("mousedown", 2);
    if (beforeRelease) t.select("same");
    t.mouse("contextmenu", 2);
    if (!beforeRelease) t.select("same");
    await Promise.resolve();
    expect(t.copy).toHaveBeenCalledExactlyOnceWith("same");
    expect(t.terminal.getSelection()).toBe("same");
  } finally { t.close(); }
});

test("a right click on a selection copies it, clears it and pastes nothing", async () => {
  const t = pasting(fixture.clipboard.type);
  try {
    t.select(fixture.clipboard.chosenText);
    t.rightClick();
    expect(t.copy).toHaveBeenCalledExactlyOnceWith(fixture.clipboard.chosenText);
    await Promise.resolve();
    expect(t.terminal.hasSelection()).toBe(false);
    expect(t.read).not.toHaveBeenCalled();
    expect(t.focus).toHaveBeenCalled();
    // Output can remove the selection while the button is down.
    t.select(fixture.clipboard.secondCopy);
    t.mouse("mousedown", 2);
    t.select("");
    t.mouse("contextmenu", 2);
    expect(t.copy).toHaveBeenLastCalledWith(fixture.clipboard.secondCopy);
    expect(t.read).not.toHaveBeenCalled();
  } finally { t.close(); }
});

test("a program that uses the mouse keeps the right click unless Shift or a selection claims it", async () => {
  const t = pasting("text");
  try {
    await t.write("\x1b[?1000h");
    expect(t.rightClick()).toEqual([true, true]);
    // The owner at the press keeps the click when the mode changes before the release.
    expect(t.mouse("mousedown", 2)).toBe(true);
    await t.write("\x1b[?1000l");
    expect(t.mouse("contextmenu", 2)).toBe(true);
    expect(t.read).not.toHaveBeenCalled();
    expect(t.mouse("mousedown", 2)).toBe(false);
    await t.write("\x1b[?1000h");
    expect(t.mouse("contextmenu", 2)).toBe(false);
    expect(t.read).toHaveBeenCalledTimes(1);
    expect(t.rightClick(true)).toEqual([false, false]);
    expect(t.read).toHaveBeenCalledTimes(2);
    t.select(fixture.clipboard.chosenText);
    expect(t.rightClick()).toEqual([false, false]);
    expect(t.copy).toHaveBeenCalledExactlyOnceWith(fixture.clipboard.chosenText);
    expect(t.read).toHaveBeenCalledTimes(2);
  } finally { t.close(); }
});

test("the menu key does not paste, also after a press that was released elsewhere", () => {
  const t = pasting("text");
  try {
    expect(t.mouse("contextmenu", 0)).toBe(true);
    t.mouse("mousedown", 2);
    expect(t.mouse("contextmenu", 0)).toBe(true);
    expect(t.read).not.toHaveBeenCalled();
    expect(t.copy).not.toHaveBeenCalled();
  } finally { t.close(); }
});

test.each([true, false])("keys behind an open question follow the answer %s, replies do not wait", async accept => {
  const t = pasting("a\nb");
  try {
    t.press();
    // Pressed while the clipboard is still being read.
    t.terminal.input("\r", true);
    await vi.waitFor(() => expect(t.ask).toHaveBeenCalled());
    await t.write("\x1b[c");
    const sent = () => t.send.mock.calls.map(call => [call[2], call[3]]);
    await vi.waitFor(() => expect(sent()).toEqual([["\x1b[?1;2c", true]]));
    t.answer.resolve(accept);
    await new Promise(resolve => setTimeout(resolve));
    t.terminal.input("x", true);
    await vi.waitFor(() => expect(sent().slice(1).map(([data]) => data).join("")).toBe(accept ? "a\rb\rx" : "x"));
    expect(sent().slice(1).every(([, reply]) => !reply)).toBe(true);
  } finally { t.close(); }
});

test("a question without a warning is asked again if bracketed paste ends meanwhile", async () => {
  const t = pasting("a\nb");
  try {
    await t.write("\x1b[?2004h");
    t.rightClick();
    await vi.waitFor(() => expect(t.ask).toHaveBeenCalledExactlyOnceWith("a\nb", false));
    await t.write("\x1b[?2004l");
    const second = deferred<boolean>();
    t.ask.mockReturnValueOnce(second.promise);
    t.answer.resolve(true);
    await vi.waitFor(() => expect(t.ask).toHaveBeenLastCalledWith("a\nb", true));
    expect(t.send).not.toHaveBeenCalled();
    second.resolve(true);
    await vi.waitFor(() => expect(t.sent()).toEqual(["a\rb"]));
    expect(t.ask).toHaveBeenCalledTimes(2);
  } finally { t.close(); }
});

test("a paste behind stuck input uses the paste mode of its turn", async () => {
  const t = pasting("a\nb");
  try {
    await t.write("\x1b[?2004h");
    const stuck = deferred<boolean>();
    t.send.mockReturnValueOnce(stuck.promise);
    t.terminal.input("x", true);
    t.press();
    await t.settled();
    await t.write("\x1b[?2004l");
    expect(t.ask).not.toHaveBeenCalled();
    stuck.resolve(true);
    await vi.waitFor(() => expect(t.ask).toHaveBeenCalledExactlyOnceWith("a\nb", true));
    expect(t.sent()).toEqual(["x"]);
  } finally { t.close(); }
});

const taken = { passed: false, prevented: true };
const program = { passed: true, prevented: false };

test("the keys of the terminal follow the settings while it is open", async () => {
  const t = pasting("");
  try {
    expect(t.type("Shift+Enter")).toEqual(taken);
    await vi.waitFor(() => expect(t.sent()).toEqual(["\n"]));
    t.keys({ paste: ["F6"], paste_text: ["F7"], line_break: ["Alt+Enter"], copy: ["F8"] });
    for (const name of ["Shift+Enter", "Ctrl+v", "Ctrl+Shift+C"]) expect(t.type(name), name).toEqual(program);
    expect(t.read).not.toHaveBeenCalled();
    expect(t.type("Alt+Enter")).toEqual(taken);
    // Without text only the first way of pasting tells the program about it.
    expect(t.type("F7")).toEqual(taken);
    expect(t.type("F6")).toEqual(taken);
    await vi.waitFor(() => expect(t.sent().join("")).toBe("\n\n\x16"));
    expect(t.read).toHaveBeenCalledTimes(2);
    t.select(fixture.clipboard.chosenText);
    expect(t.type("F8")).toEqual(taken);
    expect(t.copy).toHaveBeenCalledExactlyOnceWith(fixture.clipboard.chosenText);
    expect(t.type("F8")).toEqual(taken);
    expect(t.copy).toHaveBeenCalledOnce();
    t.keys({ paste: [], paste_text: [], line_break: [], copy: [] });
    for (const name of ["F6", "F7", "F8", "Alt+Enter", "Shift+Enter", "Ctrl+v", "Ctrl+Shift+C"]) {
      expect(t.type(name), name).toEqual(program);
    }
  } finally { t.close(); }
});

test.each<Record<string, string[]>>([{}, { copy: [] }, { copy: ["Ctrl+C"], paste: ["Ctrl+C"] }, { copy: ["F8"] }])(
  "Ctrl+C copies a selection and otherwise interrupts with %j", written => {
  const t = pasting("", written);
  try {
    expect(t.type("Ctrl+c")).toEqual(program);
    t.select(fixture.clipboard.chosenText);
    expect(t.type("Ctrl+c")).toEqual(taken);
    expect(t.copy).toHaveBeenCalledExactlyOnceWith(fixture.clipboard.chosenText);
    expect(t.type("Ctrl+c")).toEqual(program);
    expect(t.read).not.toHaveBeenCalled();
  } finally { t.close(); }
});

test("Ctrl+Alt+V reaches the program unless an action has it", async () => {
  const t = pasting("text");
  try {
    expect(t.type("Ctrl+Alt+v")).toEqual(taken);
    await vi.waitFor(() => expect(t.sent()).toEqual(["\x1b\x16"]));
    t.keys({ paste: ["Ctrl+Alt+V"] });
    expect(t.type("Ctrl+Alt+v")).toEqual(taken);
    await vi.waitFor(() => expect(t.sent()).toEqual(["\x1b\x16", "text"]));
  } finally { t.close(); }
});

test("Ctrl+Shift+V without an action goes to the program, and the browser does not paste", () => {
  const t = pasting("text", { paste_text: [] });
  try {
    expect(t.type("Ctrl+Shift+V")).toEqual({ passed: true, prevented: true });
    expect(t.read).not.toHaveBeenCalled();
  } finally { t.close(); }
});

test.each([["a\nb", true], ["a", false], ["", false]])("a paste of the browser with %j asks: %s", async (text, asks) => {
  const t = pasting(text, { paste_text: [] });
  try {
    expect(t.nativePaste()).toEqual(taken);
    await t.settled();
    if (asks) expect(t.ask).toHaveBeenCalledExactlyOnceWith(text, true);
    else expect(t.ask).not.toHaveBeenCalled();
    expect(t.sent()).toEqual(asks || !text ? [] : [text]);
  } finally { t.close(); }
});
