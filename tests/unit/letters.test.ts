import { afterEach, beforeEach, expect, test, vi } from "vitest";
import { tick } from "svelte";
import { render } from "svelte/server";
import Notices from "../../src/components/Notices.svelte";
import TabStrip from "../../src/components/TabStrip.svelte";
import { ipc } from "../../src/lib/ipc";
import type { Letter } from "../../src/lib/letters.svelte";
import { Workspace } from "../../src/lib/workspace.svelte";
import { expose } from "../../src/lib/e2e";
import fixture from "../fixtures/letters.json";

beforeEach(() => {
  vi.stubGlobal("document", { getElementById: () => null, querySelector: () => null });
});
afterEach(() => { vi.restoreAllMocks(); vi.unstubAllGlobals(); vi.useRealTimers(); });

const from = { tab: 1, name: "api", agent: "claude" } as const;
const to = { tab: 2, name: "web", agent: "codex" } as const;
const letter: Letter = { id: 1, time: 1, from, to, text: fixture.message.request, state: "unread" };

function page(ws: Workspace) {
  return render(Notices, { props: { ws } }).body.replace(/<!--.*?-->/g, "");
}

function mockLetterIpc() {
  const invoke = vi.fn();
  vi.stubGlobal("window", { __TAURI_INTERNALS__: { invoke } });
  return invoke;
}

function metadata({ text: _text, ...rest }: Letter) { return rest; }
function alertTexts(ws: Workspace) { return ws.alerts.map(({ text }) => text); }

test("history keeps its heading and tools when letters are off and empty", () => {
  const ws = new Workspace();
  ws.letters.selected = true;
  const html = page(ws);
  expect(html).not.toMatch(new RegExp(fixture.history.noMessagesTab));
  expect(html).toContain(fixture.history.heading);
  expect(html).toContain(fixture.history.unreadFilter);
  expect(html).toContain(fixture.history.markAllRead);
});

test("only notification history offers read controls and only the selected tab takes focus", () => {
  const ws = new Workspace();
  ws.letters.on = true;
  const history = page(ws);
  expect(history).toContain('role="tablist"');
  expect(history).toMatch(/role="tab"[^>]*aria-controls="history" aria-selected="true" tabindex="0"/);
  expect(history).toMatch(/role="tab"[^>]*aria-controls="letters" aria-selected="false" tabindex="-1"/);
  expect(history).toContain(fixture.history.unreadFilter);
  ws.letters.selected = true;
  const letters = page(ws);
  expect(letters).toMatch(/role="tab"[^>]*aria-controls="history" aria-selected="false" tabindex="-1"/);
  expect(letters).toMatch(/role="tab"[^>]*aria-controls="letters" aria-selected="true" tabindex="0"/);
  expect(letters).toContain('role="tabpanel" id="letters" aria-labelledby="letters-title"');
  expect(letters).toContain(fixture.list.empty);
  expect(letters).not.toMatch(new RegExp(fixture.list.noHistoryControls));
});

test("retained letters show delivery states without a zero badge", () => {
  const ws = new Workspace();
  ws.letters.list = [{ ...letter, id: 2, state: "undelivered" }, { ...letter, state: "read" }];
  ws.letters.selected = true;
  const html = page(ws);
  expect(html).toContain(fixture.list.heading);
  expect(html).toMatch(new RegExp(fixture.list.deliveryOrder));
  expect(html).not.toContain('class="count"');
});

test.each(["from", "to"] as const)("a closed %s keeps its name but loses its button", side => {
  const ws = new Workspace();
  ws.repeat();
  ws.active!.name = fixture.people.sender;
  ws.repeat();
  ws.active!.name = fixture.people.receiver;
  ws.letters.list = [{ ...letter, [side]: { ...letter[side], tab: 47 } }];
  ws.letters.selected = true;
  const html = page(ws);
  expect(html).toContain((side === "from" ? "api" : fixture.people.sender) + fixture.people.claudeSuffix);
  expect(html).toContain((side === "to" ? "web" : fixture.people.receiver) + fixture.people.codexSuffix);
  expect(html.includes(fixture.people.openSender)).toBe(side !== "from");
  expect(html.includes(fixture.people.openRecipient)).toBe(side !== "to");
});

test("the bell leads to the notifications even after letters were read", () => {
  const ws = new Workspace();
  ws.letters.on = true;
  ws.openNotices();
  ws.letters.selected = true;
  ws.openNotices();
  expect(page(ws)).toMatch(/id="history-title"[^>]*aria-selected="true"/);
});

test("letters show local times and fold the entire plain text", () => {
  vi.useFakeTimers();
  vi.setSystemTime(new Date(2026, 0, 2, 8, 5));
  const ws = new Workspace();
  ws.letters.selected = true;
  ws.letters.list = [
    { ...letter, id: 2, time: Date.now(), text: "<img>\n" + fixture.body.wideCharacter.repeat(3994) },
    { ...letter, time: new Date(2026, 0, 1, 23, 59).getTime() },
  ];
  const html = page(ws);
  expect(html).toContain(`<time datetime="${new Date(ws.letters.list[0]!.time).toISOString()}">${fixture.list.today}</time>`);
  expect(html).toContain(`<time datetime="${new Date(ws.letters.list[1]!.time).toISOString()}">${fixture.list.yesterday}</time>`);
  expect(html).toContain(fixture.list.unclaimed);
  expect(html).toMatch(/class="text folded" id="letter-2">&lt;img/);
  expect(html).toContain("\n" + fixture.body.wideCharacter.repeat(3994));
});

test("letter expansion survives navigation and history switching, and clears when removed or closed", async () => {
  const ws = new Workspace();
  ws.repeat();
  ws.repeat();
  ws.openNotices();
  const notices = ws.active!;
  ws.letters.list = [letter];
  ws.letters.selected = true;
  ws.letters.expand(letter.id, true);
  const expanded = () => expect(page(ws)).toContain('class="fold" aria-expanded="true" aria-controls="letter-1"');
  expanded();

  ws.select(from.tab);
  ws.select(notices.id);
  expanded();
  ws.openNotices();
  ws.letters.selected = true;
  expanded();

  vi.spyOn(ipc, "letters").mockResolvedValueOnce({ on: true, list: [] }).mockResolvedValue({ on: true, list: [letter] });
  await ws.letters.refresh();
  await ws.letters.refresh();
  expect(page(ws)).toContain('class="text folded" id="letter-1"');

  ws.letters.expand(letter.id, true);
  await ws.close(notices);
  ws.openNotices();
  ws.letters.selected = true;
  expect(page(ws)).toContain('class="text folded" id="letter-1"');
});

test.each([
  ["from", true, 900, 75, 75],
  ["to", true, 900, 75, 75],
  ["to", false, 900, 75, 75],
  ["to", true, 540, 870, 502],
  ["to", true, 540, 4, 8],
  ["to", true, 0, 75, 0],
] as const)(
  "returning restores the %s button (focus=%s, height=%d, saved offset=%d)", async (side, focus, height, offset, expected) => {
    const ws = new Workspace();
    ws.repeat();
    ws.repeat();
    ws.openNotices();
    await tick();
    const notices = ws.active!;
    ws.focused = true;
    ws.letters.selected = true;
    ws.letters.list = [letter];
    const panel = { getBoundingClientRect: () => ({ top: 25 }), clientHeight: 900, scrollTop: 100 };
    const button = {
      getBoundingClientRect: vi.fn(() => ({ top: 25 + 1000 - panel.scrollTop, height: 30 }))
        .mockReturnValueOnce({ top: 25 + offset, height: 30 }),
      scrollIntoView: vi.fn(() => { panel.scrollTop = 1000; }),
      focus: vi.fn(),
    };
    vi.stubGlobal("document", { querySelector: () => null, getElementById: (id: string) =>
      id === "notices" ? panel : id === `letter-1-${side}` ? button : null });

    ws.openLetterTab(letter, side, button as unknown as HTMLButtonElement);
    expect(ws.active?.id).toBe(letter[side].tab);
    panel.clientHeight = height;
    if (!focus) ws.select(notices.id);
    ws.select(notices.id, focus);
    await tick();
    expect(button.scrollIntoView).toHaveBeenCalledWith({ block: "nearest" });
    expect(button.getBoundingClientRect().top - panel.getBoundingClientRect().top).toBe(expected);
    if (focus) expect(button.focus).toHaveBeenCalledWith({ preventScroll: true });
    else expect(button.focus).not.toHaveBeenCalled();
  },
);

test.each([fixture.actions.newLetter, fixture.actions.removedLetter, "bell"] as const)(
  "returning after %s uses the normal notices focus and position", async reason => {
    const ws = new Workspace();
    ws.repeat();
    ws.repeat();
    ws.openNotices();
    await tick();
    const notices = ws.active!;
    ws.focused = true;
    ws.letters.selected = true;
    ws.letters.list = [letter];
    const panel = { getBoundingClientRect: () => ({ top: 25 }), scrollTop: reason === "bell" ? 0 : 300, focus: vi.fn() };
    const button = { getBoundingClientRect: () => ({ top: 100 }), scrollIntoView: vi.fn(), focus: vi.fn() };
    vi.stubGlobal("document", { querySelector: () => null, getElementById: (id: string) =>
      id === "notices" ? panel : id === "letter-1-to" ? button : null });
    ws.openLetterTab(letter, "to", button as unknown as HTMLButtonElement);
    if (reason === fixture.actions.newLetter) {
      vi.spyOn(ipc, "letters").mockResolvedValue({ on: true, list: [{ ...letter, id: 2 }, letter] });
      await ws.letters.refresh();
      expect(button.focus).not.toHaveBeenCalled();
      expect(panel.focus).not.toHaveBeenCalled();
    }
    if (reason === fixture.actions.removedLetter) ws.letters.list = [];

    if (reason === "bell") ws.openNotices();
    else ws.select(notices.id);
    await tick();
    expect(button.focus).not.toHaveBeenCalled();
    expect(button.scrollIntoView).not.toHaveBeenCalled();
    expect(panel.focus).toHaveBeenCalledOnce();
    expect(panel.scrollTop).toBe(0);
  },
);

test.each([["select", true], [fixture.actions.closeRecipient, true], [fixture.actions.closeRecipient, false],
  [fixture.actions.closeOtherTab, true], [fixture.actions.closeOtherTab, false]] as const)(
  "returning after a tab closes restores the letter once (%s, active window=%s)", async (route, focused) => {
    const ws = new Workspace();
    ws.repeat();
    ws.repeat();
    const recipient = ws.active!;
    const another = route === fixture.actions.closeOtherTab ? ws.repeat() : undefined;
    ws.openNotices();
    await tick();
    const notices = ws.active!;
    ws.focused = focused;
    ws.letters.selected = true;
    ws.letters.list = [letter];

    const panel = { getBoundingClientRect: () => ({ top: 25 }), clientHeight: 540, scrollTop: 100, focus: vi.fn() };
    const place = (height: number) => ({
      getBoundingClientRect: vi.fn().mockReturnValue({ top: 25, height }),
      scrollIntoView: vi.fn(() => { panel.scrollTop = 500; }),
      focus: vi.fn(),
    });
    const row = place(1200);
    const senderButton = place(30);
    const recipientButton = place(30);
    const offset = another === undefined ? 375 : 75;
    recipientButton.getBoundingClientRect.mockReturnValueOnce({ top: 25 + offset, height: 30 });
    vi.stubGlobal("document", { querySelector: () => null, getElementById: (id: string) => {
      if (ws.active?.kind !== "notices") return null;
      if (id === "notices") return panel;
      if (id === "letter-1-row") return row;
      if (id === "letter-1-from") return senderButton;
      if (id === "letter-1-to" && ws.tabs.includes(recipient)) return recipientButton;
      return null;
    } });

    ws.openLetterTab(letter, "to", recipientButton as unknown as HTMLButtonElement);
    if (route === "select") ws.select(from.tab);
    if (another !== undefined) ws.select(another);
    await ws.close(another === undefined ? recipient : ws.active!);
    const confirm = ws.confirm;
    expect(confirm).toBeDefined();
    ws.confirm = undefined;
    confirm!.accept();
    if (route === "select") {
      expect(ws.active?.id).toBe(from.tab);
      expect(row.scrollIntoView).not.toHaveBeenCalled();
      ws.select(notices.id);
    }
    await tick();

    expect(ws.active?.id).toBe(notices.id);
    const anchor = another === undefined ? row : recipientButton;
    const unused = another === undefined ? recipientButton : row;
    expect(anchor.scrollIntoView).toHaveBeenCalledOnce();
    expect(panel.scrollTop).toBe(500 - offset);
    expect(panel.focus).not.toHaveBeenCalled();
    expect(senderButton.focus).not.toHaveBeenCalled();
    expect(senderButton.scrollIntoView).not.toHaveBeenCalled();
    expect(unused.focus).not.toHaveBeenCalled();
    expect(unused.scrollIntoView).not.toHaveBeenCalled();
    if (focused) expect(anchor.focus).toHaveBeenCalledWith({ preventScroll: true });
    else expect(anchor.focus).not.toHaveBeenCalled();
    expect(page(ws)).toMatch(/<article[^>]*id="letter-1-row"[^>]*tabindex="-1"[^>]*aria-labelledby="letter-1-meta"/);

    panel.scrollTop = 275;
    ws.select(from.tab, false);
    await tick();
    ws.select(notices.id, false);
    await tick();
    expect(anchor.scrollIntoView).toHaveBeenCalledOnce();
    expect(panel.scrollTop).toBe(275);
  },
);

test.each([false, true])("incoming letters leave notifications and attention unchanged (waiting=%s)", async waiting => {
  vi.spyOn(ipc, "notice").mockResolvedValue();
  vi.spyOn(ipc, "keepNotices").mockResolvedValue();
  const ws = new Workspace();
  const sender = ws.sessions.get(ws.repeat()!)!;
  ws.repeat();
  ws.focused = true;
  ws.openNotices();
  if (waiting) sender.event({ state: "blocked", msg: fixture.message.reviewPrompt });
  await tick();
  const sidebar = () => render(TabStrip, { props: { ws } }).body.replace(/<!--.*?-->/g, "");
  const before = sidebar();
  const notices = structuredClone(ws.notices.list);
  const next = ws.nextAttention?.id;
  if (waiting) {
    expect(before).toContain(fixture.counts.notificationsLabel);
    expect(before).toContain(fixture.counts.attentionLabel);
    expect(before).toContain(fixture.counts.unreadLabel);
    expect(next).toBe(sender.key.id);
  }
  const list = [{ ...letter, id: 3, from: to, to: from }, { ...letter, id: 2 }, letter];
  vi.spyOn(ipc, "letters").mockResolvedValue({ on: true, list });
  ws.letters.change();
  await tick();
  ws.letters.selected = true;
  const html = page(ws);
  expect(html).toContain(fixture.counts.unclaimedMarkup);
  expect(html).toContain(fixture.people.openSender);
  expect(html).toContain(fixture.people.openRecipient);
  const after = sidebar();
  const row = (id: number) => after.slice(after.indexOf(`id="tab-${id}"`), after.indexOf(`id="tab-${id + 1}"`));
  expect(row(1)).toContain(fixture.counts.oneUnclaimedLabel);
  expect(row(2)).toMatch(new RegExp(fixture.counts.twoUnclaimedPattern));
  const withoutMail = (s: string) => s.replace(/<button class="(?:open-)?mail"[^>]*>.*?<\/button>/gs, "");
  expect(withoutMail(after)).toBe(withoutMail(before));
  expect(ws.letters.unread()).toBe(3);
  expect(ws.notices.list).toEqual(notices);
  expect(ws.notices.unread).toBe(Number(waiting));
  expect(ws.sessions.tabs.map(t => t.unread)).toEqual([waiting, false]);
  expect(ws.nextAttention?.id).toBe(next);
  expect(ipc.notice).not.toHaveBeenCalled();
  expect(ws.notices.cards.map(card => card.kind)).toEqual(waiting ? ["blocked"] : []);
  expect(ipc.keepNotices).toHaveBeenCalledTimes(Number(waiting));
});

test("a collapsed group shows its unclaimed letters beside its status breakdown", () => {
  vi.spyOn(ipc, "notice").mockResolvedValue();
  vi.spyOn(ipc, "keepNotices").mockResolvedValue();
  const ws = new Workspace();
  const group = ws.current;
  const sender = ws.sessions.get(ws.repeat()!)!;
  ws.repeat();
  ws.newGroup();
  const outside = ws.repeat(ws.layout.groups.at(-1)!)!;
  ws.openNotices();
  ws.focused = true;
  sender.event({ state: "blocked", msg: fixture.message.reviewPrompt });
  ws.letters.list = [
    { ...letter, id: 5, to: { ...to, tab: outside } },
    { ...letter, id: 4, from: to, to: from },
    { ...letter, id: 3, state: "read" },
    { ...letter, id: 2, state: "undelivered" },
    letter,
  ];
  const sidebar = () => render(TabStrip, { props: { ws } }).body.replace(/<!--.*?-->/g, "");
  const groupRow = (html: string) => html.slice(html.indexOf('id="group-1"'), html.indexOf("</div>", html.indexOf('id="group-1"')));
  expect(groupRow(sidebar())).not.toContain('class="mail"');
  group.collapsed = true;
  const collapsed = sidebar();
  expect(groupRow(collapsed)).toMatch(new RegExp(fixture.counts.twoUnclaimedPattern));
  expect(groupRow(collapsed)).toContain('class="group-count" data-state="blocked"');
  expect(groupRow(collapsed)).not.toContain(fixture.counts.attentionLabel);
  expect(collapsed).not.toContain('id="tab-2"');
  expect(collapsed).toContain(fixture.counts.notificationsLabel);
  expect(ws.nextAttention?.id).toBe(sender.key.id);
});

test.each(["reply", "error"])("a late %s cannot replace the last request's result", async result => {
  const ws = new Workspace();
  let finish!: () => void;
  const read = vi.spyOn(ipc, "letters").mockReturnValueOnce(new Promise((resolve, reject) => {
    finish = () => result === "reply" ? resolve({ on: false, list: [] }) : reject(fixture.errors.oldFailure);
  })).mockResolvedValue({ on: true, list: [letter] });
  const first = ws.letters.refresh();
  await ws.letters.refresh();
  finish();
  await first;
  expect(ws.letters.on).toBe(true);
  expect(ws.letters.list).toEqual([letter]);
  expect(alertTexts(ws)).toEqual([]);
  ws.openNotices();
  expect(read).toHaveBeenCalledTimes(2);
});

test("events during a slow fetch share one follow-up even after failure", async () => {
  const ws = new Workspace();
  let fail!: () => void;
  const read = vi.spyOn(ipc, "letters").mockReturnValueOnce(new Promise((_, reject) => {
    fail = () => reject(fixture.errors.fetch);
  })).mockResolvedValueOnce({ on: true, list: [letter] }).mockResolvedValue({ on: false, list: [] });
  const first = ws.letters.refresh();
  for (let i = 0; i < 20; i++) ws.letters.change();
  expect(read).toHaveBeenCalledOnce();
  fail();
  await first;
  expect(alertTexts(ws)).toEqual([`${fixture.alert.refreshFailed.ja} ${fixture.errors.fetch}`]);
  expect(read).toHaveBeenCalledTimes(2);
  expect(ws.letters.unread()).toBe(1);
  ws.letters.change();
  await tick();
  expect(read).toHaveBeenCalledTimes(3);
  expect(ws.letters.unread()).toBe(0);
});

test("the bell opens notices immediately and retries a failed first letter fetch once", async () => {
  const ws = new Workspace();
  let recover!: () => void;
  const read = vi.spyOn(ipc, "letters").mockRejectedValueOnce(fixture.errors.fetch)
    .mockReturnValueOnce(new Promise(resolve => recover = () => resolve({ on: true, list: [letter] })));
  await ws.letters.refresh();
  expect(ws.letters.list).toEqual([]);

  ws.openNotices();
  expect(ws.active?.kind).toBe("notices");
  expect(page(ws)).toContain(fixture.history.heading);
  expect(ws.letters.list).toEqual([]);
  ws.openNotices();
  ws.openNotices();
  expect(read).toHaveBeenCalledTimes(2);

  recover();
  await vi.waitFor(() => expect(ws.letters.list).toEqual([letter]));
  ws.letters.selected = true;
  expect(page(ws)).toContain(letter.text);
  ws.openNotices();
  expect(page(ws)).toMatch(/id="history-title"[^>]*aria-selected="true"/);
  expect(read).toHaveBeenCalledTimes(2);
});

test("the bell restores a failed letters listener and catches up once", async () => {
  const ws = new Workspace();
  const newer = { ...letter, id: 2 };
  const newest = { ...letter, id: 3 };
  const read = vi.spyOn(ipc, "letters").mockResolvedValueOnce({ on: true, list: [letter] })
    .mockResolvedValueOnce({ on: true, list: [newer, letter] })
    .mockResolvedValue({ on: true, list: [newest, newer, letter] });
  let stale!: () => void;
  let change!: () => void;
  let registered!: () => void;
  const unlisten = vi.fn();
  const listen = vi.fn<(callback: () => void) => Promise<() => void>>()
    .mockImplementationOnce(async callback => { stale = callback; throw fixture.errors.listen; })
    .mockImplementationOnce(callback => {
      change = callback;
      return new Promise(resolve => registered = () => resolve(unlisten));
    });
  await ws.letters.listenForChanges(listen);
  await ws.letters.refresh();
  const alert = `${fixture.alert.refreshFailed.ja} ${fixture.errors.listen}`;
  expect(ws.messages).toEqual([]);
  expect(alertTexts(ws)).toEqual([alert]);

  ws.openNotices();
  expect(ws.active?.kind).toBe("notices");
  ws.openNotices();
  stale();
  change();
  expect(listen).toHaveBeenCalledTimes(2);
  expect(read).toHaveBeenCalledOnce();

  registered();
  await vi.waitFor(() => expect(ws.letters.list).toEqual([newer, letter]));
  expect(alertTexts(ws)).toEqual([alert]);
  ws.openNotices();
  stale();
  expect(listen).toHaveBeenCalledTimes(2);
  expect(read).toHaveBeenCalledTimes(2);

  change();
  await vi.waitFor(() => expect(ws.letters.list).toEqual([newest, newer, letter]));
  ws.stop();
  change();
  ws.stop();
  await vi.waitFor(() => expect(unlisten).toHaveBeenCalledOnce());
  expect(read).toHaveBeenCalledTimes(3);
});

test("subscription and fetch failures recover independently, including during a fetch", async () => {
  const ws = new Workspace();
  const listen = vi.fn().mockRejectedValueOnce(fixture.errors.firstListener)
    .mockRejectedValueOnce(fixture.errors.secondListener).mockResolvedValue(vi.fn());
  const recovered = { ...letter, state: "read" } as const;
  let fetched!: () => void;
  const read = vi.spyOn(ipc, "letters")
    .mockReturnValueOnce(new Promise(resolve => fetched = () => resolve({ on: true, list: [letter] })))
    .mockResolvedValueOnce({ on: true, list: [letter] }).mockRejectedValueOnce(fixture.errors.fetchAfterListener)
    .mockResolvedValue({ on: true, list: [recovered] });
  await ws.letters.listenForChanges(listen);
  ws.dismissAlert(ws.alerts[0]!);
  expect(alertTexts(ws)).toEqual([]);

  const pending = ws.letters.refresh();
  ws.openNotices();
  await vi.waitFor(() => expect(alertTexts(ws)).toEqual([`${fixture.alert.refreshFailed.ja} ${fixture.errors.secondListener}`]));
  expect(read).toHaveBeenCalledOnce();
  fetched();
  await pending;
  expect(read).toHaveBeenCalledTimes(2);

  ws.openNotices();
  await vi.waitFor(() => expect(alertTexts(ws)).toEqual([`${fixture.alert.refreshFailed.ja} ${fixture.errors.fetchAfterListener}`]));
  expect(listen).toHaveBeenCalledTimes(3);
  expect(ws.letters.list).toEqual([letter]);
  ws.openNotices();
  await vi.waitFor(() => expect(ws.letters.list).toEqual([recovered]));
  expect(listen).toHaveBeenCalledTimes(3);
  expect(read).toHaveBeenCalledTimes(4);
  ws.stop();
});

test.each([true, false])("stopping ignores delayed listener callbacks and reports (registered=%s)", async succeeds => {
  const ws = new Workspace();
  const read = vi.spyOn(ipc, "letters").mockResolvedValue({ on: false, list: [] });
  const unlisten = vi.fn();
  let change!: () => void;
  let finish!: () => void;
  const pending = ws.letters.listenForChanges(callback => {
    change = callback;
    return new Promise((resolve, reject) => {
      finish = () => succeeds ? resolve(unlisten) : reject(fixture.errors.staleRegistration);
    });
  });
  ws.stop();
  change();
  finish();
  await pending;
  change();
  ws.stop();
  expect(unlisten).toHaveBeenCalledTimes(Number(succeeds));
  expect(read).not.toHaveBeenCalled();
  expect(alertTexts(ws)).toEqual([]);
});

test("a late session attachment after stopping does not fetch letters", async () => {
  const ws = new Workspace();
  let attached!: () => void;
  vi.spyOn(ipc, "attach").mockReturnValue(new Promise(resolve => {
    attached = () => resolve({ epoch: 1, sessions: [] });
  }));
  const read = vi.spyOn(ipc, "letters").mockResolvedValue({ on: false, list: [] });
  const pending = ws.attach();
  ws.stop();
  attached();
  await pending;
  expect(read).not.toHaveBeenCalled();
});

test("the bell can retry again after an event update and a full fetch both fail", async () => {
  const ws = new Workspace();
  const missing = { on: false, list: [{ ...metadata(letter), id: 2 }] };
  const recovered = { ...letter, state: "read" } as const;
  const reason = fixture.errors.fetch;
  const read = vi.spyOn(ipc, "letters").mockResolvedValueOnce({ on: true, list: [letter] })
    .mockRejectedValueOnce(reason).mockResolvedValueOnce(missing).mockResolvedValueOnce(missing)
    .mockResolvedValue({ on: true, list: [recovered] });
  await ws.letters.refresh();
  ws.letters.change();
  await vi.waitFor(() => expect(alertTexts(ws)).toEqual([`${fixture.alert.refreshFailed.ja} ${reason}`]));
  expect(ws.letters.list).toEqual([letter]);

  ws.openNotices();
  await vi.waitFor(() => expect(alertTexts(ws)).toEqual([fixture.alert.refreshFailed.ja]));
  expect(ws.letters.list).toEqual([letter]);
  expect(ws.letters.on).toBe(true);
  ws.openNotices();
  await vi.waitFor(() => expect(ws.letters.list).toEqual([recovered]));
  ws.openNotices();
  expect(read.mock.calls).toEqual([[[]], [[1]], [[1]], [[]], [[1]]]);
  expect(alertTexts(ws)).toEqual([fixture.alert.refreshFailed.ja]);
});

test("startup and bell failures share one alert in the saved language", async () => {
  vi.stubGlobal("window", { navigator: { language: "en-US" } });
  const ws = new Workspace();
  expect(ws.locale).toBe("en");
  vi.spyOn(ipc, "attach").mockResolvedValue({ epoch: 1, sessions: [] });
  vi.spyOn(ipc, "desktop").mockResolvedValue({
    language: { preference: "ja", locale: "ja" }, layout: null, settings: ws.settings, update: null,
    retained: { tab: 0, group: 0 },
  });
  vi.spyOn(ipc, "poll").mockReturnValue(new Promise(() => {}));
  vi.spyOn(ipc, "setLanguage").mockResolvedValue({ preference: "en", locale: "en" });
  const reason = fixture.errors.offline;
  const read = vi.spyOn(ipc, "letters").mockRejectedValue(reason);
  try {
    await ws.attach();
    expect(ws.locale).toBe("ja");
    expect(ws.messages).toEqual([]);
    const saved = `${fixture.alert.refreshFailed.ja} ${reason}`;
    expect(alertTexts(ws)).toEqual([saved]);
    const id = ws.alerts[0]!.id;

    ws.openNotices();
    expect(ws.active?.kind).toBe("notices");
    expect(read).toHaveBeenCalledTimes(2);
    await tick();
    expect(ws.alerts).toEqual([{ id, text: saved }]);
    await ws.setLanguage("en");
    expect(ws.locale).toBe("en");
    expect(ws.alerts).toEqual([{ id, text: `${fixture.alert.refreshFailed.en} ${reason}` }]);
  } finally { ws.stop(); }
});

test("identical general and letter alerts can be dismissed independently", async () => {
  const ws = new Workspace();
  const read = vi.spyOn(ipc, "letters").mockRejectedValueOnce(fixture.errors.first)
    .mockRejectedValueOnce(fixture.errors.second).mockRejectedValueOnce(fixture.errors.third)
    .mockResolvedValue({ on: true, list: [letter] });
  await ws.letters.refresh();
  expect(ws.messages).toEqual([]);
  const letterAlert = ws.alerts[0]!;
  ws.report(letterAlert.text);
  ws.report(letterAlert.text);
  expect(ws.messages).toEqual([letterAlert.text]);
  expect(alertTexts(ws)).toEqual([letterAlert.text, letterAlert.text]);
  const general = ws.alerts.find(alert => alert.id !== letterAlert.id)!;
  ws.dismissAlert(general);
  expect(ws.alerts).toEqual([letterAlert]);

  ws.report(general.text);
  ws.dismissAlert(letterAlert);
  ws.language = { preference: "en", locale: "en" };
  expect(ws.alerts).toEqual([general]);

  ws.openNotices();
  const failure = (reason: string) => ({ id: letterAlert.id, text: `${fixture.alert.refreshFailed.en} ${reason}` });
  await vi.waitFor(() => expect(ws.alerts).toEqual([general, failure(fixture.errors.second)]));
  ws.openNotices();
  await vi.waitFor(() => expect(ws.alerts).toEqual([general, failure(fixture.errors.third)]));
  ws.dismissAlert(ws.alerts[1]!);
  ws.openNotices();
  await vi.waitFor(() => expect(ws.letters.list).toEqual([letter]));
  expect(ws.alerts).toEqual([general]);
  expect(read).toHaveBeenCalledTimes(4);
});

test("an old successful reply does not clear the latest failure's bell retry", async () => {
  const ws = new Workspace();
  let finish!: () => void;
  const read = vi.spyOn(ipc, "letters").mockReturnValueOnce(new Promise(resolve => {
    finish = () => resolve({ on: true, list: [letter] });
  })).mockRejectedValueOnce(fixture.errors.fetch)
    .mockResolvedValue({ on: true, list: [letter] });
  const old = ws.letters.refresh();
  await ws.letters.refresh();
  finish();
  await old;
  expect(ws.letters.list).toEqual([]);
  ws.openNotices();
  expect(read).toHaveBeenCalledTimes(3);
  await vi.waitFor(() => expect(ws.letters.list).toEqual([letter]));
});

test("letter updates keep cached bodies and apply the latest metadata, order and removals", async () => {
  const invoke = mockLetterIpc();
  const ws = new Workspace();
  const long = { ...letter, id: 3, text: "<img>\n" + fixture.body.wideCharacter.repeat(3994) };
  const empty = { ...letter, id: 2, text: "" };
  const read = { ...long, time: 10, from: { ...from, name: fixture.people.renamedSender }, state: "read" } as const;
  const moved = { ...empty, to: from };
  const newest = { ...letter, id: 4 };
  invoke.mockResolvedValueOnce({ on: true, list: [long, empty, letter] })
    .mockResolvedValueOnce({ on: false, list: [newest, metadata(read), metadata(moved)] })
    .mockResolvedValueOnce({ on: false, list: [] });
  await ws.letters.refresh();
  ws.letters.selected = true;
  ws.letters.expand(long.id, true);
  ws.letters.expand(letter.id, true);
  await ws.letters.refresh();

  expect(ws.letters.on).toBe(false);
  expect(ws.letters.list).toEqual([newest, read, moved]);
  expect(ws.letters.unread(from.tab)).toBe(1);
  expect(ws.letters.unread(to.tab)).toBe(1);
  expect(ws.letters.isExpanded(letter.id)).toBe(false);
  const html = page(ws);
  expect(html).toContain('aria-expanded="true" aria-controls="letter-3"');
  expect(html).toContain(fixture.people.renamedSender);
  expect(html).toContain("&lt;img");

  await ws.letters.refresh();
  expect(ws.letters.list).toEqual([]);
  expect(ws.letters.unread()).toBe(0);
  expect(ws.letters.isExpanded(long.id)).toBe(false);
  expect(invoke.mock.calls.map(([command, args]) => [command, args])).toEqual([
    ["letters", { known: [] }], ["letters", { known: [3, 2, 1] }], ["letters", { known: [4, 3, 2] }],
  ]);
});

test.each([[true, "ja"], [false, "ja"], [false, "en"]] as const)(
  "an unknown body triggers one full fetch (complete=%s, locale=%s)", async (complete, locale) => {
    const invoke = mockLetterIpc();
    const ws = new Workspace();
    ws.language = { preference: locale, locale };
    const updated = { ...letter, state: "read" } as const;
    ws.letters.on = true;
    ws.letters.list = [letter];
    ws.letters.expand(letter.id, true);
    ws.letters.rememberReturn({ id: letter.id, side: "to", offset: 32 });
    invoke.mockResolvedValueOnce({ on: false, list: [{ ...metadata(letter), id: 2 }] })
      .mockResolvedValue({ on: false, list: [complete ? updated : metadata(updated)] });
    await ws.letters.refresh();

    expect(invoke.mock.calls.map(([, args]) => args)).toEqual([{ known: [1] }, { known: [] }]);
    expect(ws.letters.on).toBe(!complete);
    expect(ws.letters.list).toEqual([complete ? updated : letter]);
    expect(alertTexts(ws)).toEqual(complete ? [] : [fixture.alert.refreshFailed[locale]]);
    expect(ws.letters.isExpanded(letter.id)).toBe(true);
    expect(ws.letters.takeReturn()).toMatchObject({ position: { id: 1, side: "to", offset: 32 }, restore: true });
  },
);

test("each update uses the bodies from its own request and coalesces a follow-up", async () => {
  const invoke = mockLetterIpc();
  const ws = new Workspace();
  let reply!: (value: unknown) => void;
  const read = { ...letter, state: "read" } as const;
  ws.letters.list = [letter];
  invoke.mockReturnValueOnce(new Promise(resolve => reply = resolve))
    .mockResolvedValue({ on: true, list: [metadata(read)] });
  const pending = ws.letters.refresh();
  ws.letters.list = [{ ...letter, id: 2 }];
  ws.letters.change();
  ws.letters.change();
  reply({ on: true, list: [metadata(letter)] });
  await pending;

  expect(invoke.mock.calls.map(([, args]) => args)).toEqual([{ known: [1] }, { known: [1] }]);
  expect(ws.letters.list).toEqual([read]);
  expect(alertTexts(ws)).toEqual([]);
});

test.each([fixture.retry.initialReply, fixture.retry.reply, fixture.retry.error] as const)("a superseded %s cannot change the latest result", async stage => {
  const invoke = mockLetterIpc();
  const ws = new Workspace();
  const missing = { on: false, list: [{ ...metadata(letter), id: 2 }] };
  const retry = stage !== fixture.retry.initialReply;
  let finish!: () => void;
  ws.letters.list = [letter];
  if (retry) invoke.mockResolvedValueOnce(missing);
  invoke.mockReturnValueOnce(new Promise((resolve, reject) => {
    finish = () => stage === fixture.retry.error ? reject(fixture.errors.oldFailure) : resolve(retry ? { on: false, list: [letter] } : missing);
  })).mockResolvedValue({ on: true, list: [letter] });
  const pending = ws.letters.refresh();
  await vi.waitFor(() => expect(invoke).toHaveBeenCalledTimes(retry ? 2 : 1));
  await ws.letters.refresh();
  finish();
  await pending;

  expect(invoke).toHaveBeenCalledTimes(retry ? 3 : 2);
  expect(ws.letters.on).toBe(true);
  expect(ws.letters.list).toEqual([letter]);
  expect(alertTexts(ws)).toEqual([]);
});

test("unread totals follow the receiving tabs in the latest list", async () => {
  vi.stubGlobal("window", {});
  const ws = new Workspace();
  expose(ws);
  const list: Letter[] = [
    { ...letter, id: 5, state: "read" }, { ...letter, id: 4, state: "undelivered" },
    { ...letter, id: 3, from: to, to: from }, { ...letter, id: 2 }, letter,
  ];
  vi.spyOn(ipc, "letters").mockResolvedValueOnce({ on: true, list }).mockResolvedValue({ on: false, list: [letter] });
  const counts = () => [ws.letters.unread(), ws.letters.unread(from.tab), ws.letters.unread(to.tab)];
  await ws.letters.refresh();
  expect(window.__tavluk?.letters).toEqual(list);
  expect(counts()).toEqual([3, 1, 2]);
  await ws.letters.refresh();
  expect(window.__tavluk?.letters).toEqual([letter]);
  expect(counts()).toEqual([1, 0, 1]);
});

test.each(["from", "to"])("reload reserves the closed tab id in %s even when letters are off", async side => {
  vi.useFakeTimers();
  const ws = new Workspace();
  const list: Letter[] = [{ ...letter, id: 2 }, { ...letter, [side]: { ...from, tab: 47 }, state: "read" }];
  vi.spyOn(ipc, "letters").mockResolvedValue({ on: false, list });
  vi.spyOn(ipc, "desktop").mockResolvedValue({
    language: ws.language, layout: null, settings: ws.settings, update: null, retained: { tab: 47, group: 0 },
  });
  vi.spyOn(ipc, "attach").mockResolvedValue({ epoch: 1, sessions: [] });
  vi.spyOn(ipc, "poll").mockReturnValue(new Promise(() => {}));
  vi.spyOn(ipc, "save").mockResolvedValue();
  try {
    await ws.attach();
    expect(ws.letters.list).toEqual(list);
    expect(ws.repeat()).toBe(48);
  } finally { ws.stop(); }
});

test("group row creation controls wait for the startup reservations", () => {
  const ws = new Workspace();
  const html = render(TabStrip, { props: { ws } }).body;
  expect(html).toMatch(new RegExp(fixture.list.addTabDisabledPattern));
  expect(html).toMatch(new RegExp(fixture.list.groupMenuDisabledPattern));
});

test.each(["from", "to"] as const)("reload reserves the closed %s and its group when the first letters request fails", async side => {
  vi.useFakeTimers();
  const ws = new Workspace();
  const other = side === "from" ? "to" : "from";
  const closed = { ...letter[side], tab: 2 };
  const open = { ...letter[other], tab: 1 };
  const list: Letter[] = [{ ...letter, [side]: closed, [other]: open, state: "undelivered" }];
  const desktop = {
    language: ws.language, settings: ws.settings, update: null,
    layout: {
      ...ws.layout, active: open.tab,
      groups: [{ ...ws.current, tabs: [{ id: open.tab, name: open.name, shell: "powershell" as const, directory: "~" }] }],
    },
    retained: { tab: closed.tab, group: 2 },
  };
  const error = fixture.errors.fetch;
  vi.spyOn(ipc, "letters").mockRejectedValueOnce(error).mockResolvedValue({ on: true, list });
  vi.spyOn(ipc, "desktop").mockResolvedValue(desktop);
  vi.spyOn(ipc, "attach").mockResolvedValue({ epoch: 1, sessions: [] });
  vi.spyOn(ipc, "poll").mockReturnValue(new Promise(() => {}));
  vi.spyOn(ipc, "save").mockResolvedValue();
  try {
    await ws.attach();
    expect(ws.ready).toBe(true);
    expect(alertTexts(ws)).toEqual([`${fixture.alert.refreshFailed.ja} ${error}`]);
    expect(ws.letters.list).toEqual([]);
    expect(ws.repeat()).toBe(3);
    ws.newGroup();
    expect(ws.layout.groups.at(-1)?.id).toBe(3);

    await ws.letters.refresh();
    expect(ws.letters.list).toEqual(list);
    ws.letters.selected = true;
    const html = page(ws);
    expect(html.includes(fixture.people.openSender)).toBe(side !== "from");
    expect(html.includes(fixture.people.openRecipient)).toBe(side !== "to");
  } finally { ws.stop(); }
});
