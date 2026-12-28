import { afterEach, beforeEach, expect, test, vi } from "vitest";
import { ipc, type PreviewImage } from "../../src/lib/ipc";
import { operationText, type OperationMessage } from "../../src/lib/operation-message";
import { pathInput, Previews } from "../../src/lib/preview.svelte";
import { Workspace } from "../../src/lib/workspace.svelte";
import fixture from "../fixtures/preview.json";
import operationAlerts from "../fixtures/operation-alerts.json";

const location = (id: number) => ({ epoch: 1, key: { id, generation: 1 }, directory: "/" });
const info = (id: string) => ({ id, width: 10, height: 20, size: 81, modified: 100 });
const image = (id: string) => ({ path: "/" + id + ".png", info: info(id) });

beforeEach(() => {
  vi.spyOn(ipc, "openImage").mockImplementation(async (_, paths) => image(paths[0]!));
  vi.spyOn(ipc, "closeImage").mockResolvedValue();
});
afterEach(() => { vi.restoreAllMocks(); vi.unstubAllGlobals(); });

test("each tab retains its own image and unpinning returns to the selected tab", async () => {
  const pane = new Previews(vi.fn());
  await pane.open(location(1), ["one"]);
  expect(pane.shown(2)).toBeUndefined();
  await pane.open(location(2), ["two"]);
  pane.pin(pane.shown(1)!);
  expect(pane.shown(2)!.info.id).toBe("one");
  pane.pin(pane.shown(2)!);
  expect(pane.shown(2)!.info.id).toBe("two");
  pane.pin(pane.shown(1)!);
  await pane.open(location(2), ["three"]);
  expect(pane.fixed).toBe(false);
  expect(pane.shown(1)!.info.id).toBe("one");
  expect(ipc.closeImage).toHaveBeenCalledWith("two");
  pane.close(pane.shown(2)!);
  expect(pane.shown(2)).toBeUndefined();
  pane.pin(pane.shown(1)!);
  pane.forget(1);
  expect(pane.shown(null)!.info.id).toBe("one");
  pane.pin(pane.shown(null)!);
  expect(pane.shown(null)).toBeUndefined();
  expect(ipc.closeImage).toHaveBeenCalledTimes(3);
});

test("partial and deleted files keep the previous picture until an update", async () => {
  const pane = new Previews(vi.fn());
  await pane.open(location(1), ["one"]);
  for (const kind of ["waiting", "gone"] as const) {
    pane.change({ kind, id: "one" });
    expect(pane.shown(1)).toMatchObject({ note: kind, version: 0, info: info("one") });
  }
  pane.change({ kind: "updated", ...info("one"), width: 30 });
  expect(pane.shown(1)).toMatchObject({ version: 1, info: { width: 30 } });
  expect(pane.shown(1)?.note).toBeUndefined();
  pane.stop();
  expect(ipc.closeImage).toHaveBeenCalledWith("one");
});

test("superseded or cancelled slow opens release their watchers", async () => {
  const pane = new Previews(vi.fn());
  for (const tab of [1, 2]) {
    let resolve!: (result: PreviewImage) => void;
    vi.mocked(ipc.openImage).mockReturnValueOnce(new Promise(done => resolve = done));
    const first = pane.open(location(tab), ["old"]);
    if (tab === 1) await pane.open(location(tab), ["new"]);
    else pane.forget(tab);
    resolve(image("old"));
    expect(await first).toBe(false);
    expect(ipc.closeImage).toHaveBeenCalledWith("old");
  }
  expect(pane.shown(1)?.info.id).toBe("new");
  expect(pane.shown(2)).toBeUndefined();
});

const place = () => vi.stubGlobal("document", { getElementById: () => null, querySelector: () => null });

test("Git stays open over tabs, an opened image covers it and closing either shows the other", async () => {
  place();
  const ws = new Workspace();
  ws.layout.active = 1;
  ws.show("image");
  expect(ws.view).toBeUndefined();
  ws.show("git");
  ws.layout.active = 2;
  expect(ws.view).toBe("git");
  expect(await ws.openImage(location(2), ["two"])).toBe(true);
  expect(ws.view).toBe("image");
  ws.layout.active = 1;
  expect(ws.view).toBe("git");
  ws.layout.active = 2;
  expect(ws.view).toBe("image");
  ws.closeView();
  expect(ipc.closeImage).toHaveBeenCalledExactlyOnceWith("two");
  expect(ws.view).toBe("git");
  await ws.openImage(location(2), ["three"]);
  ws.show("git");
  expect(ws.view).toBe("git");
  ws.show("image");
  expect(ws.view).toBe("image");
  ws.show("git");
  ws.closeView();
  expect(ws.view).toBe("image");
  expect(ipc.closeImage).toHaveBeenCalledOnce();
  ws.layout.active = 1;
  expect(ws.view).toBeUndefined();
});

test("an image comes to the front only in its own tab and only when it opened", async () => {
  place();
  const ws = new Workspace();
  ws.layout.active = 1;
  await ws.openImage(location(1), ["one"]);
  ws.show("git");
  let refuse!: (reason: string) => void;
  vi.mocked(ipc.openImage).mockReturnValueOnce(new Promise((_, reject) => refuse = reject));
  const late = ws.openImage(location(1), [fixture.openFailure.badPath]);
  refuse(fixture.openFailure.rejected);
  await expect(late).rejects.toBe(fixture.openFailure.rejected);
  expect(ws.view).toBe("git");
  expect(ws.picture?.info.id).toBe("one");
  let resolve!: (result: PreviewImage) => void;
  vi.mocked(ipc.openImage).mockReturnValueOnce(new Promise(done => resolve = done));
  const cancelled = ws.openImage(location(1), ["two"]);
  ws.previews.cancel(1);
  resolve(image("two"));
  expect(await cancelled).toBe(false);
  expect(ws.view).toBe("git");
  await ws.openImage(location(2), ["other"]);
  expect(ws.view).toBe("git");
  ws.layout.active = 2;
  expect(ws.view).toBe("image");
});

test("a pinned image keeps its place over Git until it is released", async () => {
  place();
  const ws = new Workspace();
  ws.layout.active = 1;
  ws.show("git");
  await ws.openImage(location(1), ["one"]);
  ws.previews.pin(ws.picture!);
  ws.layout.active = 2;
  expect(ws.view).toBe("image");
  ws.previews.pin(ws.picture!);
  expect(ws.view).toBe("git");
});

test("Escape stays in the terminal unless focus is in the pane", async () => {
  const ws = new Workspace();
  let focused = false;
  let dialog: object | null = null;
  vi.stubGlobal("document", {
    getElementById: () => null,
    querySelector: () => dialog,
    activeElement: { closest: (selector: string) => focused && selector === "#side" },
  });
  ws.layout.active = 1;
  ws.show("git");
  await ws.openImage(location(1), ["one"]);
  const event = { key: "Escape", preventDefault: vi.fn(), stopPropagation: vi.fn() } as unknown as KeyboardEvent;
  ws.key(event);
  expect(ws.picture).toBeDefined();
  expect(event.preventDefault).not.toHaveBeenCalled();
  focused = true;
  dialog = {};
  ws.key(event);
  dialog = null;
  ws.key({ ...event, isComposing: true });
  ws.key({ ...event, keyCode: 229 });
  expect(ws.view).toBe("image");
  expect(event.preventDefault).not.toHaveBeenCalled();
  ws.key(event);
  expect(ws.picture).toBeUndefined();
  expect(ws.view).toBe("git");
  expect(event.preventDefault).toHaveBeenCalledOnce();
  focused = false;
  ws.key(event);
  expect(ws.view).toBe("git");
  focused = true;
  ws.key(event);
  expect(ws.view).toBeUndefined();
  expect(event.preventDefault).toHaveBeenCalledTimes(2);
});

test("manual paths accept balanced quotes and preserve inner spaces", () => {
  expect(pathInput(fixture.paths.quotedWindows)).toBe(fixture.paths.windows);
  expect(pathInput(fixture.paths.quotedRelative)).toBe(fixture.paths.relative);
  expect(pathInput("a'b.png")).toBe("a'b.png");
});

test("a retained image picker error renders in the current language", async () => {
  const ws = new Workspace();
  ws.language = { preference: "en", locale: "en" };
  ws.ready = true;
  vi.spyOn(ipc, "setLanguage").mockResolvedValue({ preference: "ja", locale: "ja" });
  const change = ws.setLanguage("ja");
  const error: OperationMessage = { key: "pickFileFailed" };
  expect(operationText(error, ws.words)).toBe(operationAlerts.en.pickFileFailed);
  await change;
  expect(operationText(error, ws.words)).toBe(operationAlerts.ja.pickFileFailed);
});
