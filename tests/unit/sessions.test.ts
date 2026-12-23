import { afterEach, expect, test, vi } from "vitest";
import { Tab } from "../../src/lib/sessions.svelte";
import { ipc } from "../../src/lib/ipc";

vi.mock("../../src/lib/terminal", async importOriginal => {
  const { createTerminal } = await importOriginal<typeof import("../../src/lib/terminal")>();
  return { Display: class {
    terminal = createTerminal();
    dispose() { this.terminal.dispose(); }
  } };
});

const key = { id: 7, generation: 2 };
const host = {} as HTMLElement;
afterEach(() => vi.restoreAllMocks());

test("the first keys wait for registration", async () => {
  let register!: () => void;
  vi.spyOn(ipc, "start").mockReturnValue(new Promise(resolve => { register = resolve; }));
  const send = vi.spyOn(ipc, "input").mockResolvedValue(true);
  const tab = new Tab(2, key, "wsl");
  const display = tab.mount(host);
  try {
    tab.input.push("a");
    expect(send).not.toHaveBeenCalled();
    register();
    await vi.waitFor(() => expect(send).toHaveBeenCalledWith(2, key, "a", false, 0));
    expect(tab.error).toBe("");
  } finally {
    display.dispose();
  }
});

test("closing waits for a retried start and releases the session even when it was refused", async () => {
  let refuse!: () => void;
  vi.spyOn(ipc, "start").mockReturnValue(new Promise((_, reject) => {
    refuse = () => reject("session exists");
  }));
  const close = vi.spyOn(ipc, "close").mockResolvedValue();
  const send = vi.spyOn(ipc, "input").mockResolvedValue(true);
  const tab = new Tab(2, key, "powershell");
  const display = tab.mount(host);
  try {
    tab.input.push("a");
    const closing = tab.close();
    expect(close).not.toHaveBeenCalled();
    refuse();
    await closing;
    expect(close).toHaveBeenCalledWith(2, key);
    expect(send).not.toHaveBeenCalled();
  } finally {
    display.dispose();
  }
});

test("attach restores modes before output and replaces details on each state event", async () => {
  vi.spyOn(ipc, "resize").mockResolvedValue();
  const tab = new Tab(3, key, "wsl", {
    key, shell: "wsl", exited: false, state: "blocked", kind: "auth", msg: "確認",
    modes: "\x1b[?1;1002;1004;1006;1049;2004h\x1b[?25l",
  });
  const display = tab.mount(host);
  try {
    await new Promise<void>(resolve => tab.write(Uint8Array.of(65), resolve));
    expect(tab.received).toBe(1);
    expect(display.terminal.buffer.active.type).toBe("alternate");
    expect(display.terminal.buffer.active.cursorX).toBe(1);
    expect(display.terminal.modes).toMatchObject({
      applicationCursorKeysMode: true, mouseTrackingMode: "drag", sendFocusMode: true,
      bracketedPasteMode: true, showCursor: false,
    });
    expect([tab.state, tab.kind, tab.msg]).toEqual(["blocked", "auth", "確認"]);
    tab.event({ state: "blocked", kind: "question", msg: "ok?" });
    expect([tab.kind, tab.msg]).toEqual(["question", "ok?"]);
    tab.event({ state: "done" });
    expect([tab.kind, tab.msg]).toEqual([undefined, undefined]);
  } finally {
    display.dispose();
  }
});
