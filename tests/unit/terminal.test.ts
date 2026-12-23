import { expect, test, vi } from "vitest";
import { Terminal } from "@xterm/xterm";
import { FitAddon } from "@xterm/addon-fit";
import { WebglAddon } from "@xterm/addon-webgl";
import { bindInput, createTerminal, Display } from "../../src/lib/terminal";
import { InputQueue } from "../../src/lib/input";
import { ipc } from "../../src/lib/ipc";

test("show measures with the selected renderer and never sends the temporary width", () => {
  const host = { clientWidth: 1300, clientHeight: 700 } as HTMLElement;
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
    screen = new Display(host, input, resize, vi.fn());
    expect(screen.terminal.cols).toBe(145);
    screen.show(true);
    screen.show(false);
    gpu = false;
    screen.show(true);
    expect(screen.terminal.cols).toBe(145);
    expect(resize).not.toHaveBeenCalled();
  } finally {
    screen?.dispose();
    vi.restoreAllMocks();
    vi.unstubAllGlobals();
  }
});

test("terminal parses graphemes and answers DA1 without a renderer", async () => {
  const term = createTerminal();
  try {
    const key = { id: 9, generation: 2 };
    const send = vi.fn().mockResolvedValue(true);
    bindInput(term, new InputQueue(2, key, send, vi.fn()), vi.fn());
    expect(term.unicode.activeVersion).toBe("15-graphemes");
    expect(term.options.windowsPty).toMatchObject({ backend: "conpty", buildNumber: 21376 });
    expect(term.options.rescaleOverlappingGlyphs).toBe(true);
    const text = "猫👩‍💻\x1b[?u\x1b[c";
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

test("Ctrl+V uses xterm newline conversion and the current bracketed paste mode", async () => {
  const term = createTerminal();
  const key = { id: 9, generation: 2 };
  const send = vi.fn().mockResolvedValue(true);
  const report = vi.fn();
  try {
    // The headless test has no DOM. paste clears this field after sending the text.
    Object.assign(Reflect.get(term, "_core"), { textarea: { value: "" } });
    const handler = vi.spyOn(term, "attachCustomKeyEventHandler");
    vi.spyOn(ipc, "paste").mockResolvedValue("one\r\ntwo\nthree");
    bindInput(term, new InputQueue(2, key, send, report), report);
    const paste = () => handler.mock.calls[0]![0]({
      type: "keydown", key: "v", ctrlKey: true, preventDefault() {},
    } as KeyboardEvent);
    for (const op of ["h", "l"]) {
      await new Promise<void>(resolve => term.write("\x1b[?2004" + op, resolve));
      expect(paste()).toBe(false);
    }
    await vi.waitFor(() => expect(send.mock.calls).toEqual([
      [2, key, "\x1b[200~one\rtwo\rthree\x1b[201~", false, 0],
      [2, key, "one\rtwo\rthree", false, 0],
    ]));
    expect(report).not.toHaveBeenCalled();
  } finally {
    vi.restoreAllMocks();
    term.dispose();
  }
});
