import { afterEach, beforeEach, expect, test, vi } from "vitest";
import { render } from "svelte/server";
import { tick } from "svelte";
import Notices from "../../src/components/Notices.svelte";
import Pane from "../../src/components/Pane.svelte";
import { ipc } from "../../src/lib/ipc";
import type { Letter } from "../../src/lib/letters.svelte";
import { Workspace } from "../../src/lib/workspace.svelte";
import fixture from "../fixtures/agent-overview.json";

const reply = fixture.letters.reply as Letter;
const original = fixture.letters.original as Letter;
const pane = (ws: Workspace) => render(Pane, { props: { ws } }).body;
const noticeTab = (ws: Workspace) => render(Notices, { props: { ws } }).body;

beforeEach(() => {
  vi.stubGlobal("window", { innerWidth: 1000 });
  vi.stubGlobal("document", { getElementById: () => null, querySelector: () => null, activeElement: null });
});
afterEach(() => { vi.restoreAllMocks(); vi.unstubAllGlobals(); });

test.each(["en", "ja"] as const)("letters.shared-pane.%s", async locale => {
  const ws = new Workspace();
  ws.language = { preference: locale, locale };
  ws.current.tabs = [
    { id: 1, name: fixture.names[0]!, directory: "~", shell: "pwsh" },
    { id: 2, name: fixture.names[1]!, directory: "~", shell: "pwsh" },
  ];
  ws.select(1);
  ws.openLetterPane();
  ws.letters.selected = true;
  const { text: _text, ...knownReply } = reply;
  const read = vi.spyOn(ipc, "letters").mockResolvedValueOnce({ on: true, list: [reply, original] })
    .mockResolvedValueOnce({ on: true, list: [{ ...knownReply, arrives: "needs_user" }] })
    .mockResolvedValueOnce({ on: true, list: [{ ...knownReply, state: "read" }] });
  await ws.letters.refresh();
  ws.letters.expand(reply.id, true, "pane");
  ws.letters.paneScroll = 37;
  expect(ws.active?.id).toBe(1);
  expect(ws.letters.unread(1)).toBe(1);

  const expected = fixture.expected[locale];
  const right = pane(ws);
  const notices = noticeTab(ws);
  expect(right.indexOf('id="pane-letter-3-row"')).toBeLessThan(right.indexOf('id="pane-letter-2-row"'));
  expect(notices.indexOf('id="letter-3-row"')).toBeLessThan(notices.indexOf('id="letter-2-row"'));
  for (const html of [right, notices]) {
    for (const label of [expected.reply, expected.opportunity, ...expected.priority]) expect(html).toContain(label);
    expect(html).toContain("&lt;check");
    expect(html).toContain('datetime="1970-01-01T00:02:00.000Z"');
  }
  expect(ws.words.letterAge(reply.time, reply.time + 120000)).toBe(expected.age);
  expect(right).toContain('aria-expanded="true" aria-controls="pane-letter-3"');
  expect(notices).not.toContain('aria-expanded="true" aria-controls="letter-3"');
  expect(ws.letters.parent(reply)?.id).toBe(2);

  ws.show("git");
  ws.show("letters");
  expect(ws.letters.paneScroll).toBe(37);
  await ws.letters.refresh();
  expect(ws.letters.list[0]?.text).toBe(reply.text);
  expect(ws.letters.parent(reply)).toBeUndefined();
  expect(pane(ws)).toContain(expected.originalUnavailable);
  expect(pane(ws)).not.toContain(expected.reply);
  expect(pane(ws)).toContain(expected.needsUser);
  expect(ws.letters.unread(1)).toBe(1);

  await ws.letters.refresh();
  expect(ws.letters.unread(1)).toBe(0);
  expect(pane(ws)).toContain(expected.claimed);
  expect(pane(ws)).not.toContain(expected.needsUser);
  expect(read.mock.calls).toEqual([[[]], [[3, 2]], [[3]]]);
  read.mockRejectedValueOnce(fixture.letters.failure);
  await ws.letters.refresh();
  for (const html of [pane(ws), noticeTab(ws)]) {
    expect(html).toContain(expected.recovery.failed);
    expect(html).toContain(expected.recovery.retry);
    expect(html).toContain(expected.claimed);
  }
  read.mockResolvedValueOnce({ on: false, list: [original] });
  await ws.letters.refresh();
  for (const html of [pane(ws), noticeTab(ws)]) {
    expect(html).toContain(expected.recovery.disabled);
    expect(html).toContain(expected.claimed);
  }
  ws.stop();
});

test.each(["en", "ja"] as const)("letters.pane-switching-and-recovery.%s", async locale => {
  const ws = new Workspace();
  ws.language = { preference: locale, locale };
  const expected = fixture.expected[locale].recovery;
  const read = vi.spyOn(ipc, "letters").mockResolvedValueOnce({ on: false, list: [] })
    .mockRejectedValueOnce(fixture.letters.failure).mockResolvedValue({ on: true, list: [] });
  const location = { epoch: 1, key: { id: 1, generation: 1 }, directory: "~" };
  ws.current.tabs = [{ id: 1, name: fixture.names[0]!, directory: "~", shell: "pwsh" }];
  ws.select(1);
  ws.openLetterPane();
  await tick();
  expect(pane(ws)).toContain(expected.connecting);
  await ws.letters.refresh();
  expect(pane(ws)).toContain(expected.disabled);

  await ws.letters.refresh();
  expect(pane(ws)).toContain(expected.failed);
  expect(pane(ws)).toContain(expected.retry);
  ws.letters.retry();
  await vi.waitFor(() => expect(pane(ws)).toContain(expected.empty));
  expect(read).toHaveBeenCalledTimes(3);

  vi.spyOn(ipc, "closeImage").mockResolvedValue();
  vi.spyOn(ipc, "openImage").mockResolvedValue({
    path: "1.png", info: { id: "1", width: 1, height: 1, size: 1, modified: 0 },
  });
  await ws.openImage(location, ["1.png"]);
  expect(ws.view).toBe("image");
  ws.closeView();
  expect(ws.view).toBe("letters");
  ws.show("search");
  expect(ws.view).toBe("search");
  ws.show("letters");
  const activeElement = { closest: vi.fn(() => true) };
  vi.stubGlobal("document", { getElementById: () => null, querySelector: () => null, activeElement });
  const key = { key: "Escape", preventDefault: vi.fn(), stopPropagation: vi.fn() };
  ws.key(key as unknown as KeyboardEvent);
  expect(ws.view).toBeUndefined();
  expect(key.preventDefault).toHaveBeenCalledOnce();
  expect(read).toHaveBeenCalledTimes(3);
  ws.stop();
});
