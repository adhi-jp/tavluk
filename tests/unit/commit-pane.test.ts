import { afterEach, beforeEach, expect, test, vi } from "vitest";
import { render } from "svelte/server";
import CommitDetail from "../../src/components/CommitDetail.svelte";
import Pane from "../../src/components/Pane.svelte";
import { ipc, type Commit, type CommitReport, type Repository } from "../../src/lib/ipc";
import { messages } from "../../src/lib/language";
import type { Entry } from "../../src/lib/model";
import { Workspace } from "../../src/lib/workspace.svelte";
import { deferred } from "./deferred";
import fixture from "../fixtures/commit-preview.json";

const commit = fixture.commit as Commit;
const { old, oldHost, current, currentHost, next, valid: [token, alternate] } = fixture.terminal;

beforeEach(() => {
  vi.stubGlobal("window", { innerWidth: 1000 });
  vi.stubGlobal("document", { activeElement: null, getElementById: () => null, querySelector: () => null });
});
afterEach(() => { vi.restoreAllMocks(); vi.unstubAllGlobals(); });

function setup() {
  const ws = new Workspace();
  const entry: Entry = { id: 1, name: commit.author, shell: "wsl", directory: current };
  ws.current.tabs = [entry, { ...entry, id: 2 }];
  ws.sessions.epoch = 1;
  ws.sessions.start(entry, { key: { id: 1, generation: 3 }, shell: "wsl", modes: "", state: "idle", exited: false, cwd: current });
  const tab = ws.sessions.get(1)!;
  tab.git.change({ directory: current, hostname: currentHost });
  ws.select(1);
  const place = tab.git.location({ directory: old, hostname: oldHost });
  const open = (prefix = token!) => ws.follow(tab, place, [prefix], false, true);
  return { ws, tab, place, open };
}

test.each(["en", "ja"] as const)("commit-pane.inert-metadata.%s", locale => {
  const words = messages[locale];
  const preview = (report: CommitReport) => render(CommitDetail, { props: { words, token: token!, report } }).body;
  const html = preview(commit);
  const labels = fixture.expected[locale];
  for (const text of [commit.id, commit.root, commit.date, ...commit.parents, labels.binary, labels.parent, labels.truncated]) {
    expect(html).toContain(text);
  }
  expect(html).toContain("&lt;script");
  expect(html).not.toMatch(/<script|<a\s/);
  expect(html.match(/<details(?:\s|>)/g)).toHaveLength(2);
  expect(preview({ ...commit, parents: [] })).toContain(labels.root);
  expect(preview({ kind: "ambiguous" })).toContain(labels.ambiguous);
});

test("commit-pane.historical-location-and-image-precedence", async () => {
  const { ws, tab, place, open } = setup();
  const read = vi.spyOn(ipc, "gitCommit").mockResolvedValue(commit);
  const trust = vi.spyOn(ipc, "trustFolder");
  const image = vi.spyOn(ipc, "openImage");
  open();
  expect(ws.active?.id).toBe(tab.key.id);
  expect(ws.view).toBe("commit");
  expect(render(Pane, { props: { ws } }).body).toContain(ws.words.commitLoading);
  await vi.waitFor(() => expect(ws.commit?.report).toEqual(commit));
  expect(render(Pane, { props: { ws } }).body).toContain(commit.id);
  expect(read).toHaveBeenCalledExactlyOnceWith(place, token);
  expect(place).toMatchObject({ epoch: 1, key: { id: 1, generation: 3 }, directory: old, hostname: oldHost });
  expect(place.root).toBeUndefined();
  expect(trust).not.toHaveBeenCalled();
  expect(image).not.toHaveBeenCalled();

  image.mockResolvedValue({ path: "1.png", info: { id: "1", width: 1, height: 1, size: 1, modified: 0 } });
  vi.spyOn(ipc, "closeImage").mockResolvedValue();
  await ws.openImage(place, ["1.png"]);
  expect(ws.view).toBe("image");
  ws.closeView();
  expect(ws.view).toBe("commit");
  ws.show("letters");
  expect(ws.view).toBe("letters");
  expect(ws.commit).toBeUndefined();
  ws.stop();
});

test.each(["tab", "cwd", "host", "trust", "epoch", "view", "close", "retire"] as const)(
  "commit-pane.stale.%s", async change => {
    const { ws, tab, open } = setup();
    const request = deferred<CommitReport>();
    vi.spyOn(ipc, "gitCommit").mockReturnValue(request.promise);
    open();
    expect(ws.view).toBe("commit");
    switch (change) {
      case "tab": ws.select(2); ws.select(1); break;
      case "cwd": tab.git.change({ directory: next }); break;
      case "host": tab.git.change({ directory: current, hostname: oldHost }); break;
      case "trust": tab.git.forget(commit.root); break;
      case "epoch": ws.sessions.epoch++; break;
      case "view": ws.show("letters"); break;
      case "close": ws.closeView(); break;
      case "retire":
        vi.spyOn(ipc, "close").mockResolvedValue();
        await ws.sessions.close(tab);
        break;
    }
    request.resolve(commit);
    await request.promise;
    expect(ws.commit).toBeUndefined();
    expect(ws.view).toBe(change === "view" ? "letters" : undefined);
    ws.stop();
  },
);

test("commit-pane.past-root-veto", async () => {
  const { ws, tab, open } = setup();
  const a = { directory: old, hostname: oldHost };
  const b = { directory: current, hostname: currentHost };
  tab.git.change(a);
  tab.git.repo = { root: commit.root } as Repository;
  tab.git.change(b);
  tab.git.repo = { root: current } as Repository;
  const read = vi.spyOn(ipc, "gitCommit").mockResolvedValue({ ...commit, root: current });
  open();
  await vi.waitFor(() => expect(ws.commit?.report?.kind).toBe("unavailable"));
  expect(read).toHaveBeenCalledExactlyOnceWith(expect.objectContaining({ root: commit.root, directory: old }), token);
  ws.stop();
});

test("commit-pane.superseded-and-known-root", async () => {
  const { ws, tab, open } = setup();
  const request = deferred<CommitReport>();
  const read = vi.spyOn(ipc, "gitCommit").mockReturnValueOnce(request.promise)
    .mockResolvedValueOnce({ kind: "untrusted" }).mockResolvedValueOnce(commit);
  open();
  open(alternate);
  await vi.waitFor(() => expect(ws.commit?.report?.kind).toBe("untrusted"));
  request.resolve(commit);
  await request.promise;
  expect(ws.commit?.report?.kind).toBe("untrusted");

  tab.git.repo = { root: current } as Repository;
  const location = tab.git.location();
  expect(tab.git.location({ directory: current, hostname: oldHost }).root).toBeUndefined();
  ws.follow(tab, location, [token!], false, true);
  await vi.waitFor(() => expect(ws.commit?.report?.kind).toBe("unavailable"));
  expect(read).toHaveBeenLastCalledWith(expect.objectContaining({ root: current }), token);
  ws.stop();
});
