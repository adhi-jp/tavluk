import { afterEach, beforeEach, expect, test, vi } from "vitest";
import { tick } from "svelte";
import { render } from "svelte/server";
import Notices from "../../src/components/Notices.svelte";
import TabStrip from "../../src/components/TabStrip.svelte";
import { ipc } from "../../src/lib/ipc";
import type { Letter } from "../../src/lib/letters.svelte";
import { Workspace } from "../../src/lib/workspace.svelte";
import { expose } from "../../src/lib/e2e";

beforeEach(() => {
  vi.stubGlobal("document", { getElementById: () => null, querySelector: () => null });
});
afterEach(() => { vi.restoreAllMocks(); vi.unstubAllGlobals(); vi.useRealTimers(); });

const from = { tab: 1, name: "api", agent: "claude" } as const;
const to = { tab: 2, name: "web", agent: "codex" } as const;
const letter: Letter = { id: 1, time: 1, from, to, text: "確認してください", state: "unread" };

function page(ws: Workspace) {
  return render(Notices, { props: { ws } }).body.replace(/<!--.*?-->/g, "");
}

test("history keeps its heading and tools when letters are off and empty", () => {
  const ws = new Workspace();
  ws.letters.selected = true;
  const html = page(ws);
  expect(html).not.toMatch(/tablist|tabpanel|伝言/);
  expect(html).toContain('<h3 id="history-title">通知履歴</h3>');
  expect(html).toContain("未読のみ");
  expect(html).toContain("すべて既読にする");
});

test("only notification history offers read controls and only the selected tab takes focus", () => {
  const ws = new Workspace();
  ws.letters.on = true;
  const history = page(ws);
  expect(history).toContain('role="tablist"');
  expect(history).toMatch(/role="tab"[^>]*aria-controls="history" aria-selected="true" tabindex="0"/);
  expect(history).toMatch(/role="tab"[^>]*aria-controls="letters" aria-selected="false" tabindex="-1"/);
  expect(history).toContain("未読のみ");
  ws.letters.selected = true;
  const letters = page(ws);
  expect(letters).toMatch(/role="tab"[^>]*aria-controls="history" aria-selected="false" tabindex="-1"/);
  expect(letters).toMatch(/role="tab"[^>]*aria-controls="letters" aria-selected="true" tabindex="0"/);
  expect(letters).toContain('role="tabpanel" id="letters" aria-labelledby="letters-title"');
  expect(letters).toContain("伝言はありません");
  expect(letters).not.toMatch(/未読のみ|すべて既読にする/);
});

test("retained letters show delivery states without a zero badge", () => {
  const ws = new Workspace();
  ws.letters.list = [{ ...letter, id: 2, state: "undelivered" }, { ...letter, state: "read" }];
  ws.letters.selected = true;
  const html = page(ws);
  expect(html).toContain("伝言");
  expect(html).toMatch(/届かず[^]*取得済み/);
  expect(html).not.toContain('class="count"');
});

test.each(["from", "to"] as const)("a closed %s keeps its name but loses its button", side => {
  const ws = new Workspace();
  ws.repeat();
  ws.active!.name = "送信側";
  ws.repeat();
  ws.active!.name = "受信側";
  ws.letters.list = [{ ...letter, [side]: { ...letter[side], tab: 47 } }];
  ws.letters.selected = true;
  const html = page(ws);
  expect(html).toContain((side === "from" ? "api" : "送信側") + "</bdi>（Claude Code）");
  expect(html).toContain((side === "to" ? "web" : "受信側") + "</bdi>（Codex）");
  expect(html.includes("送信元を開く")).toBe(side !== "from");
  expect(html.includes("宛先を開く")).toBe(side !== "to");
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
    { ...letter, id: 2, time: Date.now(), text: "<img>\n" + "猫".repeat(3994) },
    { ...letter, time: new Date(2026, 0, 1, 23, 59).getTime() },
  ];
  const html = page(ws);
  expect(html).toContain("<time>08:05</time>");
  expect(html).toContain("<time>1/1 23:59</time>");
  expect(html).toContain("未取得");
  expect(html).toMatch(/class="text folded" id="letter-2">&lt;img/);
  expect(html).toContain("\n" + "猫".repeat(3994));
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

test.each(["new letter", "removed letter", "bell"] as const)(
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
    if (reason === "new letter") {
      vi.spyOn(ipc, "letters").mockResolvedValue({ on: true, list: [{ ...letter, id: 2 }, letter] });
      await ws.letters.refresh();
      expect(button.focus).not.toHaveBeenCalled();
      expect(panel.focus).not.toHaveBeenCalled();
    }
    if (reason === "removed letter") ws.letters.list = [];

    if (reason === "bell") ws.openNotices();
    else ws.select(notices.id);
    await tick();
    expect(button.focus).not.toHaveBeenCalled();
    expect(button.scrollIntoView).not.toHaveBeenCalled();
    expect(panel.focus).toHaveBeenCalledOnce();
    expect(panel.scrollTop).toBe(0);
  },
);

test.each([["select", true], ["close recipient", true], ["close recipient", false],
  ["close another tab", true], ["close another tab", false]] as const)(
  "returning after a tab closes restores the letter once (%s, active window=%s)", async (route, focused) => {
    const ws = new Workspace();
    ws.repeat();
    ws.repeat();
    const recipient = ws.active!;
    const another = route === "close another tab" ? ws.repeat() : undefined;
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
  if (waiting) sender.event({ state: "blocked", msg: "確認" });
  await tick();
  const sidebar = () => render(TabStrip, { props: { ws } }).body.replace(/<!--.*?-->/g, "");
  const before = sidebar();
  const notices = structuredClone(ws.notices.list);
  const next = ws.nextAttention?.id;
  if (waiting) {
    expect(before).toContain('aria-label="通知の一覧（未読 1 件）"');
    expect(before).toContain('aria-label="1 件の要確認"');
    expect(before).toContain('aria-label="未読"');
    expect(next).toBe(sender.key.id);
  }
  const list = [{ ...letter, id: 3, from: to, to: from }, { ...letter, id: 2 }, letter];
  vi.spyOn(ipc, "letters").mockResolvedValue({ on: true, list });
  ws.letters.change();
  await tick();
  ws.letters.selected = true;
  const html = page(ws);
  expect(html).toContain('伝言<span class="count" aria-label="未取得 3 件">3</span>');
  expect(html).toContain("送信元を開く");
  expect(html).toContain("宛先を開く");
  const after = sidebar();
  const row = (id: number) => after.slice(after.indexOf(`id="tab-${id}"`), after.indexOf(`id="tab-${id + 1}"`));
  expect(row(1)).toContain('aria-label="未取得の伝言 1 件"');
  expect(row(2)).toMatch(/aria-label="未取得の伝言 2 件" title="未取得の伝言 2 件"><svg.*<\/svg>2<\/span>/);
  expect(after.replace(/<span class="mail".*?<\/span>/g, "")).toBe(before);
  expect(ws.letters.unread()).toBe(3);
  expect(ws.notices.list).toEqual(notices);
  expect(ws.notices.unread).toBe(Number(waiting));
  expect(ws.sessions.tabs.map(t => t.unread)).toEqual([waiting, false]);
  expect(ws.nextAttention?.id).toBe(next);
  expect(ipc.notice).toHaveBeenCalledTimes(Number(waiting));
  expect(ipc.keepNotices).toHaveBeenCalledTimes(Number(waiting));
});

test("a collapsed group shows the unclaimed letters of its tabs beside its attention count", () => {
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
  sender.event({ state: "blocked", msg: "確認" });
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
  expect(groupRow(collapsed)).toMatch(/aria-label="未取得の伝言 2 件" title="未取得の伝言 2 件"><svg.*<\/svg>2<\/span>/);
  expect(groupRow(collapsed)).toContain('aria-label="1 件の要確認"');
  expect(collapsed).not.toContain('id="tab-2"');
  expect(collapsed).toContain('aria-label="通知の一覧（未読 1 件）"');
  expect(ws.nextAttention?.id).toBe(sender.key.id);
});

test.each(["reply", "error"])("a late %s cannot replace the last request's result", async result => {
  const ws = new Workspace();
  let finish!: () => void;
  vi.spyOn(ipc, "letters").mockReturnValueOnce(new Promise((resolve, reject) => {
    finish = () => result === "reply" ? resolve({ on: false, list: [] }) : reject("古いエラー");
  })).mockResolvedValue({ on: true, list: [letter] });
  const first = ws.letters.refresh();
  await ws.letters.refresh();
  finish();
  await first;
  expect(ws.letters.on).toBe(true);
  expect(ws.letters.list).toEqual([letter]);
  expect(ws.messages).toEqual([]);
});

test("events during a slow fetch share one follow-up even after failure", async () => {
  const ws = new Workspace();
  let fail!: () => void;
  const read = vi.spyOn(ipc, "letters").mockReturnValueOnce(new Promise((_, reject) => {
    fail = () => reject("伝言を取得できません。");
  })).mockResolvedValueOnce({ on: true, list: [letter] }).mockResolvedValue({ on: false, list: [] });
  const first = ws.letters.refresh();
  for (let i = 0; i < 20; i++) ws.letters.change();
  expect(read).toHaveBeenCalledOnce();
  fail();
  await first;
  expect(ws.messages).toEqual(["伝言を取得できません。"]);
  expect(read).toHaveBeenCalledTimes(2);
  expect(ws.letters.unread()).toBe(1);
  ws.letters.change();
  await tick();
  expect(read).toHaveBeenCalledTimes(3);
  expect(ws.letters.unread()).toBe(0);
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
  expect(html).toMatch(/title="このグループにタブを追加"[^>]* disabled/);
  expect(html).toMatch(/title="グループのメニュー"[^>]* disabled/);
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
  const error = "伝言を取得できません。";
  vi.spyOn(ipc, "letters").mockRejectedValueOnce(error).mockResolvedValue({ on: true, list });
  vi.spyOn(ipc, "desktop").mockResolvedValue(desktop);
  vi.spyOn(ipc, "attach").mockResolvedValue({ epoch: 1, sessions: [] });
  vi.spyOn(ipc, "poll").mockReturnValue(new Promise(() => {}));
  vi.spyOn(ipc, "save").mockResolvedValue();
  try {
    await ws.attach();
    expect(ws.ready).toBe(true);
    expect(ws.messages).toContain(error);
    expect(ws.letters.list).toEqual([]);
    expect(ws.repeat()).toBe(3);
    ws.newGroup();
    expect(ws.layout.groups.at(-1)?.id).toBe(3);

    await ws.letters.refresh();
    expect(ws.letters.list).toEqual(list);
    ws.letters.selected = true;
    const html = page(ws);
    expect(html.includes("送信元を開く")).toBe(side !== "from");
    expect(html.includes("宛先を開く")).toBe(side !== "to");
  } finally { ws.stop(); }
});
