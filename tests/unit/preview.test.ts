import { afterEach, beforeEach, expect, test, vi } from "vitest";
import { ipc, type PreviewImage } from "../../src/lib/ipc";
import { pathInput, Previews } from "../../src/lib/preview.svelte";
import { Workspace } from "../../src/lib/workspace.svelte";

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

test("Escape stays in the terminal unless focus is in the pane", async () => {
  const ws = new Workspace();
  let focused = false;
  vi.stubGlobal("document", {
    querySelector: () => null,
    activeElement: { closest: () => focused },
  });
  ws.layout.active = 1;
  await ws.previews.open(location(1), ["one"]);
  const event = { key: "Escape", preventDefault: vi.fn(), stopPropagation: vi.fn() } as unknown as KeyboardEvent;
  ws.key(event);
  expect(ws.picture).toBeDefined();
  expect(event.preventDefault).not.toHaveBeenCalled();
  focused = true;
  ws.key(event);
  expect(ws.picture).toBeUndefined();
  expect(event.preventDefault).toHaveBeenCalledOnce();
});

test("manual paths accept balanced quotes and preserve inner spaces", () => {
  expect(pathInput('  "C:\\猫 1.png" ')).toBe("C:\\猫 1.png");
  expect(pathInput("'dir/a b.png'")).toBe("dir/a b.png");
  expect(pathInput("a'b.png")).toBe("a'b.png");
});
