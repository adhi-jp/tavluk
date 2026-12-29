import { afterEach, beforeEach, expect, test, vi } from "vitest";
import en from "../../src-tauri/i18n/en.json";
import ja from "../../src-tauri/i18n/ja.json";
import { Tab } from "../../src/lib/sessions.svelte";
import { Workspace } from "../../src/lib/workspace.svelte";
import { ipc } from "../../src/lib/ipc";
import { messages } from "../../src/lib/language";
import { deferred } from "./deferred";
import { open as openTab } from "./open";
import fixture from "../fixtures/sessions.json";
import operationAlerts from "../fixtures/operation-alerts.json";

vi.mock("../../src/lib/terminal", async importOriginal => {
  const { createTerminal } = await importOriginal<typeof import("../../src/lib/terminal")>();
  return { Display: class {
    terminal = createTerminal();
    dispose() { this.terminal.dispose(); }
  } };
});

const key = { id: 7, generation: 2 };
const host = {} as HTMLElement;
beforeEach(() => {
  vi.spyOn(ipc, "validate").mockImplementation(async profile => profile.directory);
  vi.spyOn(ipc, "checkFolder").mockImplementation(async profile => profile);
  vi.spyOn(ipc, "rememberFolder").mockResolvedValue();
  vi.stubGlobal("document", { getElementById: () => null, querySelector: () => null });
});
afterEach(() => { vi.restoreAllMocks(); vi.unstubAllGlobals(); });

test("prompts and state changes refresh Git and missing reports keep the last directory", async () => {
  vi.useFakeTimers();
  const query = vi.spyOn(ipc, "git").mockResolvedValue({
    kind: "repository", root: "C:\\work", branch: "main", detached: false, upstream: null,
    ahead: null, behind: null, staged: 0, unstaged: 0, untracked: 0, conflicted: 0,
    files: { conflicted: [], staged: [], unstaged: [], untracked: [] },
  });
  const tab = new Tab(2, key, "pwsh", undefined,
    { id: key.id, name: "A", shell: "pwsh", directory: "C:\\start" });
  try {
    tab.git.start();
    tab.git.show(true, false);
    await vi.advanceTimersByTimeAsync(100);
    expect(query.mock.calls[0]![0].directory).toBe("C:\\start");
    expect(tab.stale).toBe(true);
    tab.event({ prompt: "A" });
    tab.event({ cwd: "C:\\work" });
    await vi.advanceTimersByTimeAsync(100);
    expect(query.mock.calls[1]![0].directory).toBe("C:\\work");
    expect(query.mock.calls[1]![0].root).toBeUndefined();
    tab.event({ prompt: "C" });
    expect(tab.stale).toBe(false);
    tab.event({ state: "working" });
    await vi.advanceTimersByTimeAsync(100);
    expect(query.mock.calls[2]![0].root).toBe("C:\\work");
    tab.event({ prompt: "A" });
    await vi.advanceTimersByTimeAsync(100);
    expect(query.mock.calls[3]![0].root).toBeUndefined();
    expect(query).toHaveBeenCalledTimes(4);
    expect(tab.stale).toBe(true);
    tab.event({ cwd: "\\\\host\\share" });
    expect(tab.cwd).toBe("C:\\work");
    expect(tab.stale).toBe(true);
  } finally { tab.git.stop(); vi.useRealTimers(); }
});

test("an attached tab keeps a usable report while a command is running", () => {
  const tab = new Tab(3, key, "wsl", {
    key, shell: "wsl", exited: false, state: "working", modes: "", running: true, cwd: "/work",
  });
  expect(tab.cwd).toBe("/work");
  expect(tab.stale).toBe(false);
  tab.event({ prompt: "A" });
  tab.event({ prompt: "C" });
  expect(tab.stale).toBe(true);
});

test("live terminal errors and command warnings follow the locale and remain dismissed", async () => {
  const ws = new Workspace();
  ws.language = { locale: "en", preference: "en" };
  ws.ready = true;
  vi.spyOn(ipc, "setLanguage").mockImplementation(async preference => ({
    preference, locale: preference === "ja" ? "ja" : "en",
  }));
  const input = vi.spyOn(ipc, "input").mockRejectedValue(operationAlerts.detail);
  const tab = new Tab(3, key, "wsl", {
    key, shell: "wsl", exited: false, state: "working", modes: "",
  }, { id: key.id, name: operationAlerts.name, shell: "wsl", directory: "~", command: "ls" }, ws);
  tab.input.push("x");
  await vi.waitFor(() => expect(tab.error).toBe(operationAlerts.en.terminalCommunicationFailed + " " + operationAlerts.detail));
  expect(tab.warning).toBe(operationAlerts.en.previousCommandUnknown);
  await ws.setLanguage("ja");
  expect(tab.warning).toBe(operationAlerts.ja.previousCommandUnknown);
  expect(tab.error).toBe(operationAlerts.ja.terminalCommunicationFailed + " " + operationAlerts.detail);
  expect(input).toHaveBeenCalledOnce();

  tab.dismissError();
  tab.dismissWarning();
  await ws.setLanguage("en");
  expect(tab.error).toBe("");
  expect(tab.warning).toBe("");
  tab.stop();
});

test.each(["/tmp/a b", "/saved"])("repeat stores only the directory Rust chose (%s) and keeps early input", async used => {
  let choose!: (directory: string) => void;
  vi.mocked(ipc.validate).mockReturnValueOnce(new Promise(resolve => choose = resolve));
  const start = vi.spyOn(ipc, "start").mockResolvedValue(null);
  const send = vi.spyOn(ipc, "input").mockResolvedValue(true);
  const ws = new Workspace();
  ws.settings.new_tab = { shell: "wsl:Ubuntu", directory: "/saved" };
  const source = ws.sessions.get(ws.repeat()!)!;
  const entry = ws.active!;
  source.event({ cwd: "file://host/tmp/a%20b" });
  source.event({ prompt: "C" });
  ws.newGroup();
  ws.editing = undefined;
  const id = ws.repeat(ws.layout.groups[1], entry)!;
  const tab = ws.sessions.get(id)!;
  const display = tab.mount(host);
  try {
    expect(ws.active).toMatchObject({ id, directory: "/saved" });
    expect(tab.cwd).toBe("/saved");
    expect(ipc.validate).toHaveBeenCalledExactlyOnceWith(ws.settings.new_tab, "/tmp/a b");
    tab.input.push("pwd\r");
    ws.select(entry.id);
    expect(send).not.toHaveBeenCalled();
    choose(used);
    await vi.waitFor(() => expect(send).toHaveBeenCalledExactlyOnceWith(0, tab.key, "pwd\r", false, 0));
    expect(start.mock.calls[0]![2]).toEqual({ shell: "wsl:Ubuntu", directory: used });
    expect(ws.layout.groups[1]!.tabs[0]!.directory).toBe(used);
    expect(entry.directory).toBe("/saved");
    expect(tab.cwd).toBe(used);
    expect(tab.repeatDirectory).toBe(used);
    expect(tab.history?.at(1).directory).toBe(used);
    expect(ws.messages).toEqual([]);
  } finally { display.dispose(); }
});

test("two quick repeats both validate the pending directory against the original start directory", async () => {
  const ws = new Workspace();
  ws.settings.new_tab = { shell: "wsl", directory: "~" };
  ws.sessions.get(ws.repeat()!)!.event({ cwd: "/work" });
  vi.spyOn(ipc, "start").mockResolvedValue(null);
  const first = ws.sessions.get(ws.repeat()!)!.mount(host);
  const second = ws.sessions.get(ws.repeat()!)!.mount(host);
  try {
    expect(vi.mocked(ipc.validate).mock.calls).toEqual([
      [ws.settings.new_tab, "/work"],
      [ws.settings.new_tab, "/work"],
    ]);
    await vi.waitFor(() => expect(ipc.start).toHaveBeenCalledTimes(2));
  } finally { first.dispose(); second.dispose(); }
});

test("new tabs select immediately and drain their own input after independent checks", async () => {
  let release!: () => void;
  vi.mocked(ipc.validate).mockReturnValueOnce(new Promise(resolve => release = () => resolve("~")));
  const start = vi.spyOn(ipc, "start").mockResolvedValue(null);
  const send = vi.spyOn(ipc, "input").mockResolvedValue(true);
  const ws = new Workspace();
  ws.settings.new_tab.shell = "wsl";
  const first = ws.repeat()!;
  expect(ws.active?.id).toBe(first);
  const slow = ws.sessions.get(first)!;
  const a = slow.mount(host);
  slow.input.push("git ");
  const second = ws.repeat()!;
  expect(ws.active?.id).toBe(second);
  const fast = ws.sessions.get(second)!;
  const b = fast.mount(host);
  try {
    fast.input.push("pwd\r");
    slow.input.push("status\r");
    await vi.waitFor(() => expect(send.mock.calls).toEqual([[0, fast.key, "pwd\r", false, 0]]));
    expect(start).toHaveBeenCalledTimes(1);
    expect(start.mock.calls[0]![1]).toEqual(fast.key);
    release();
    await vi.waitFor(() => expect(send).toHaveBeenLastCalledWith(0, slow.key, fixture.launch.delayedCommand, false, 0));
    expect(start).toHaveBeenCalledTimes(2);
    expect(ws.active?.id).toBe(second);
  } finally { a.dispose(); b.dispose(); }
});

test("closing during directory validation prevents the shell from starting", async () => {
  let release!: () => void;
  const validation = new Promise<string>(resolve => release = () => resolve("~"));
  vi.mocked(ipc.validate).mockReturnValueOnce(validation);
  const start = vi.spyOn(ipc, "start").mockResolvedValue(null);
  const ws = new Workspace();
  const tab = ws.sessions.get(ws.repeat()!)!;
  const display = tab.mount(host);
  try {
    expect(ipc.validate).toHaveBeenCalledOnce();
    await ws.sessions.close(tab);
    release();
    await validation;
    expect(start).not.toHaveBeenCalled();
  } finally { display.dispose(); }
});

test.each(["validate", "start"] as const)("%s failure drops typing without focusing the retry button", async phase => {
  const focus = vi.fn();
  vi.stubGlobal("document", { getElementById: (id: string) => id === "start" ? { focus } : null, querySelector: () => null });
  vi.mocked(ipc.validate).mockImplementationOnce(async profile => {
    if (phase === "validate") throw fixture.launch.invalidFolder;
    return profile.directory;
  });
  const start = vi.spyOn(ipc, "start").mockResolvedValue(null);
  if (phase === "start") start.mockRejectedValueOnce(fixture.launch.invalidFolder);
  vi.spyOn(ipc, "close").mockResolvedValue();
  const send = vi.spyOn(ipc, "input").mockResolvedValue(true);
  const ws = new Workspace();
  const id = ws.repeat()!;
  const tab = ws.sessions.get(id)!;
  const screen = tab.mount(host);
  try {
    tab.input.push("discard\r");
    await vi.waitFor(() => expect(ws.sessions.get(id)).toBeUndefined());
    expect(focus).not.toHaveBeenCalled();
    expect(ws.messages[0]).toContain(fixture.launch.invalidFolder);
    expect(start).toHaveBeenCalledTimes(phase === "validate" ? 0 : 1);
    const entry = ws.active!;
    ws.repeat();
    ws.start(entry);
    expect(ws.active?.id).toBe(id);
    const retry = ws.sessions.get(id)!;
    const display = retry.mount(host);
    try {
      retry.input.push("retry\r");
      await vi.waitFor(() => expect(send.mock.calls).toEqual([[0, retry.key, "retry\r", false, 0]]));
      expect(ipc.validate).toHaveBeenCalledTimes(2);
    } finally { display.dispose(); }
  } finally { screen.dispose(); }
});

test("a retry queues typing and ignores the old exit until the failed session closes", async () => {
  let finish!: () => void;
  let deliver!: (data: ArrayBuffer) => void;
  const close = vi.spyOn(ipc, "close").mockReturnValue(new Promise(resolve => finish = resolve));
  const poll = vi.spyOn(ipc, "poll").mockReturnValue(new Promise(() => {}))
    .mockReturnValueOnce(new Promise(resolve => deliver = resolve));
  const start = vi.spyOn(ipc, "start").mockRejectedValueOnce(fixture.launch.startFailure).mockResolvedValue(null);
  const send = vi.spyOn(ipc, "input").mockResolvedValue(true);
  const ws = new Workspace();
  await ws.sessions.connect();
  const id = ws.repeat()!;
  const first = ws.sessions.get(id)!.mount(host);
  try {
    await vi.waitFor(() => expect(close).toHaveBeenCalledOnce());
    ws.start(ws.active!);
    const retry = ws.sessions.get(id)!;
    const display = retry.mount(host);
    try {
      retry.input.push("queued");
      const exit = new DataView(new ArrayBuffer(21));
      exit.setUint32(0, 1, true);
      exit.setUint32(4, id, true);
      exit.setUint32(8, retry.key.generation, true);
      exit.setUint8(12, 1);
      exit.setUint32(13, 4, true);
      deliver(exit.buffer);
      await vi.waitFor(() => expect(poll).toHaveBeenCalledTimes(2));
      expect(retry.exited).toBe(false);
      expect(start).toHaveBeenCalledOnce();
      expect(send).not.toHaveBeenCalled();
      finish();
      await vi.waitFor(() => expect(send).toHaveBeenCalledWith(0, retry.key, "queued", false, 0));
      expect(start).toHaveBeenCalledTimes(2);
    } finally { display.dispose(); }
  } finally { ws.stop(); first.dispose(); }
});

const invalidTerminalData = {
  en: String(new Error(messages.en.invalidTerminalData)),
  ja: String(new Error(messages.ja.invalidTerminalData)),
};

test.each([
  {
    kind: "invalidFrame",
    first: async () => {
      const packet = new Uint8Array(17);
      packet[12] = 7;
      return packet.buffer;
    },
    expected: invalidTerminalData,
  },
  {
    kind: "outdatedPage",
    first: async () => { throw { en: en.startup.PageOutdated, ja: ja.startup.PageOutdated }; },
    expected: { en: en.startup.PageOutdated, ja: ja.startup.PageOutdated },
  },
  {
    kind: "sequenceMismatch",
    first: async () => { throw { en: en.terminal.OutputSequenceMismatch, ja: ja.terminal.OutputSequenceMismatch }; },
    expected: { en: en.terminal.OutputSequenceMismatch, ja: ja.terminal.OutputSequenceMismatch },
  },
  {
    kind: "externalError",
    first: async () => { throw new Error(messages.en.invalidTerminalData); },
    expected: { en: invalidTerminalData.en, ja: invalidTerminalData.en },
  },
])("a pending stream retry displays the $kind in the current language", async ({ first, expected }) => {
  vi.useFakeTimers();
  const ws = new Workspace();
  ws.ready = true;
  ws.language = { preference: "en", locale: "en" };
  const recovery = deferred<ArrayBuffer>();
  const poll = vi.spyOn(ipc, "poll").mockImplementationOnce(first).mockReturnValueOnce(recovery.promise)
    .mockReturnValue(new Promise(() => {}));
  const ack = vi.spyOn(ipc, "ack").mockResolvedValue();
  vi.spyOn(ipc, "setLanguage").mockResolvedValue({ preference: "ja", locale: "ja" });

  try {
    await ws.sessions.connect();
    await vi.advanceTimersByTimeAsync(0);
    expect(ws.sessions.streamError).toBe(expected.en);
    expect(poll).toHaveBeenCalledExactlyOnceWith(0, 0, []);

    await vi.advanceTimersByTimeAsync(100);
    expect(poll.mock.calls).toEqual([[0, 0, []], [0, 0, []]]);
    await ws.setLanguage("ja");
    expect(ws.sessions.streamError).toBe(expected.ja);
    expect(poll).toHaveBeenCalledTimes(2);

    const batch = new DataView(new ArrayBuffer(4));
    batch.setUint32(0, 1, true);
    recovery.resolve(batch.buffer);
    await vi.advanceTimersByTimeAsync(0);
    expect(ws.sessions.streamError).toBe("");
    expect(poll.mock.calls).toEqual([[0, 0, []], [0, 0, []], [0, 1, []]]);
    expect(ack).not.toHaveBeenCalled();
  } finally {
    ws.stop();
    vi.useRealTimers();
  }
});

test("starting a group focuses the active terminal after it mounts", async () => {
  vi.spyOn(ipc, "start").mockResolvedValue(null);
  const ws = new Workspace();
  const group = ws.current;
  const profile = { shell: "powershell" as const, directory: "~" };
  group.tabs.push({ ...profile, id: 1, name: "A" }, { ...profile, id: 2, name: "B" });
  ws.layout.active = 1;
  const starting = ws.startAll(group);
  const display = ws.sessions.get(1)!.mount(host);
  const focus = vi.spyOn(display.terminal, "focus").mockImplementation(() => {});
  try {
    await starting;
    expect(ws.sessions.tabs).toHaveLength(2);
    expect(ws.active?.id).toBe(1);
    expect(focus).toHaveBeenCalledOnce();
  } finally { display.dispose(); }
});

test("a successful dialog check is not repeated during startup", async () => {
  const ws = new Workspace();
  const start = vi.spyOn(ipc, "start").mockResolvedValue(null);
  const id = await openTab(ws, { shell: "wsl", directory: "~" });
  const display = ws.sessions.get(id!)!.mount(host);
  try {
    await vi.waitFor(() => expect(start).toHaveBeenCalledOnce());
    expect(ipc.checkFolder).toHaveBeenCalledOnce();
    expect(ipc.validate).not.toHaveBeenCalled();
  } finally { display.dispose(); }
});

test("the first keys wait for registration", async () => {
  let register!: () => void;
  vi.spyOn(ipc, "start").mockReturnValue(new Promise(resolve => { register = () => resolve("Ubuntu"); }));
  const send = vi.spyOn(ipc, "input").mockResolvedValue(true);
  const tab = new Tab(2, key, "wsl");
  const display = tab.mount(host);
  try {
    tab.input.push("a");
    expect(send).not.toHaveBeenCalled();
    register();
    await vi.waitFor(() => expect(send).toHaveBeenCalledWith(2, key, "a", false, 0));
    expect(tab.shell).toBe("wsl:Ubuntu");
    expect(tab.error).toBe("");
  } finally {
    display.dispose();
  }
});

test("closing waits for a retried start and releases the session even when it was refused", async () => {
  let refuse!: () => void;
  vi.spyOn(ipc, "start").mockReturnValue(new Promise((_, reject) => {
    refuse = () => reject(fixture.launch.existingSessionFailure);
  }));
  const close = vi.spyOn(ipc, "close").mockResolvedValue();
  const send = vi.spyOn(ipc, "input").mockResolvedValue(true);
  const tab = new Tab(2, key, "powershell");
  const display = tab.mount(host);
  try {
    tab.input.push("a");
    await vi.waitFor(() => expect(ipc.start).toHaveBeenCalledOnce());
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
    key, shell: "wsl", exited: false, state: "blocked", kind: "auth", msg: fixture.attach.waitingMessage,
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
    expect([tab.state, tab.kind, tab.msg]).toEqual(["blocked", "auth", fixture.attach.waitingMessage]);
    tab.event({ state: "blocked", kind: "question", msg: "ok?" });
    expect([tab.kind, tab.msg]).toEqual(["question", "ok?"]);
    tab.event({ state: "done" });
    expect([tab.kind, tab.msg]).toEqual([undefined, undefined]);
  } finally {
    display.dispose();
  }
});

test("only the first prompt starts a command, ahead of early typing and never on reattach", async () => {
  vi.spyOn(ipc, "start").mockResolvedValue(null);
  const send = vi.spyOn(ipc, "input").mockResolvedValue(true);
  const entry = { id: key.id, name: "A", shell: "wsl" as const, directory: "~", command: "ls" };
  const tab = new Tab(2, key, "wsl", undefined, entry);
  const display = tab.mount(host);
  try {
    tab.input.push("next");
    tab.input.push("reply", true);
    await vi.waitFor(() => expect(send).toHaveBeenCalledTimes(1));
    tab.event({ prompt: "A" });
    tab.event({ prompt: "A" });
    await vi.waitFor(() => expect(send.mock.calls.map(c => c[2])).toEqual(["reply", "ls\r", "next"]));
    const old = new Tab(3, key, "wsl", { key, shell: "wsl", modes: "", state: "shell", exited: false }, entry);
    old.event({ prompt: "A" });
    expect(send).toHaveBeenCalledTimes(3);
  } finally { display.dispose(); }
});

test("a delayed prompt does not execute the command or lose the user's input", async () => {
  vi.useFakeTimers();
  vi.spyOn(ipc, "start").mockResolvedValue(null);
  const send = vi.spyOn(ipc, "input").mockResolvedValue(true);
  const tab = new Tab(2, key, "wsl", undefined, { id: 7, name: "A", shell: "wsl", directory: "/", command: "ls" });
  const display = tab.mount(host);
  try {
    tab.input.push("typed");
    await vi.advanceTimersByTimeAsync(5100);
    tab.event({ prompt: "A" });
    expect(tab.warning).toContain(fixture.warnings.commandNotRun);
    expect(send.mock.calls.map(c => c[2])).toEqual(["typed"]);
  } finally { vi.useRealTimers(); display.dispose(); }
});

test("only unknown output counts, prompt redraws are quiet, exit shows a nonzero code", async () => {
  vi.spyOn(ipc, "start").mockResolvedValue(null);
  const tab = new Tab(2, key, "powershell");
  const display = tab.mount(host);
  const write = (s: string) => new Promise<void>(resolve => tab.write(new TextEncoder().encode(s), resolve));
  try {
    expect(tab.busy).toBe(true);
    tab.event({ prompt: "A" });
    tab.event({ state: "shell" });
    expect(tab.busy).toBe(false);
    await write("\x1b[HPS >");
    expect(tab.unread).toBe(false);
    tab.event({ prompt: "C" });
    tab.event({ state: "unknown" });
    await write(fixture.exit.multibyteOutput);
    expect(tab.unread).toBe(true);
    expect(tab.busy).toBe(true);
    tab.exit(12);
    expect(tab.busy).toBe(false);
    expect(tab.label).toBe(fixture.exit.label);
  } finally { display.dispose(); }
});

test("a suspended page rejects a late prompt even before its timer can fire", async () => {
  vi.spyOn(ipc, "start").mockResolvedValue(null);
  const send = vi.spyOn(ipc, "input").mockResolvedValue(true);
  const clock = vi.spyOn(performance, "now").mockReturnValue(0);
  const tab = new Tab(2, key, "wsl", undefined, { id: 7, name: "A", shell: "wsl", directory: "/", command: "ls" });
  const display = tab.mount(host);
  try {
    await vi.waitFor(() => expect(ipc.start).toHaveBeenCalledOnce());
    await Promise.resolve();
    clock.mockReturnValue(5100);
    tab.event({ prompt: "A" });
    expect(tab.warning).toContain(fixture.warnings.commandNotRun);
    expect(send).not.toHaveBeenCalled();
  } finally { display.dispose(); }
});
