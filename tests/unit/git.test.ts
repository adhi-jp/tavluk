import { afterEach, beforeEach, expect, test, vi } from "vitest";
import { render } from "svelte/server";
import GitLine from "../../src/components/GitLine.svelte";
import { Tab } from "../../src/lib/sessions.svelte";
import { Git, description, upstream } from "../../src/lib/git.svelte";
import { ipc, type GitReport, type Repository } from "../../src/lib/ipc";
import { deferred } from "./deferred";

const repo: Repository = {
  kind: "repository", root: "/a", branch: "main", detached: false, upstream: "origin/main",
  ahead: 2, behind: 1, staged: 2, unstaged: 3, untracked: 4, conflicted: 1,
};
const make = () => new Git(3, { id: 1, generation: 2 }, { directory: "/a/sub" });
const flush = () => vi.advanceTimersByTimeAsync(100);
beforeEach(() => {
  vi.useFakeTimers();
  vi.spyOn(ipc, "git").mockResolvedValue(repo);
});
afterEach(() => { vi.useRealTimers(); vi.restoreAllMocks(); });

test("only started tabs refresh and only the focused shown tab polls", async () => {
  const git = make();
  git.show(true, false);
  await flush();
  expect(ipc.git).not.toHaveBeenCalled();
  git.start();
  git.request();
  await flush();
  expect(ipc.git).toHaveBeenCalledOnce();
  git.interval(false);
  git.show(false, false);
  git.interval(true);
  await flush();
  expect(ipc.git).toHaveBeenCalledOnce();
  git.request();
  await flush();
  expect(vi.mocked(ipc.git).mock.lastCall![0].root).toBeUndefined();
  git.show(false, true);
  git.request();
  await flush();
  expect(ipc.git).toHaveBeenCalledTimes(2);
  git.show(true, true);
  await flush();
  git.interval(true);
  await flush();
  expect(ipc.git).toHaveBeenCalledTimes(4);
  git.stop();
  git.request(true);
  await flush();
  expect(ipc.git).toHaveBeenCalledTimes(4);
});

test("polling a subdirectory rediscovers its root while state changes reuse it", async () => {
  const git = make();
  git.show(true, false);
  git.start();
  await flush();
  git.interval(true);
  await flush();
  git.stateChanged();
  await flush();
  git.request();
  git.stateChanged();
  await flush();
  git.interval(true);
  git.request(true);
  await flush();
  git.show(false, false);
  git.show(true, false);
  await flush();
  vi.mocked(ipc.git).mockResolvedValueOnce({ kind: "failed", reason: "failed" });
  git.interval(true);
  await flush();
  git.stateChanged();
  await flush();
  expect(vi.mocked(ipc.git).mock.calls.map(([location]) => location.root)).toEqual([
    undefined, undefined, "/a", undefined, undefined, undefined, undefined, undefined,
  ]);
});

test("polling notices a new nested repository and then reuses that root", async () => {
  const git = make();
  git.show(true, false);
  git.start();
  await flush();
  vi.mocked(ipc.git).mockImplementation(async location =>
    location.root ? repo : { ...repo, root: "/a/sub", branch: "nested" });
  git.interval(true);
  await flush();
  expect(git.repo?.branch).toBe("nested");
  expect(git.location().root).toBe("/a/sub");
  git.interval(true);
  await flush();
  expect(vi.mocked(ipc.git).mock.lastCall![0].root).toBe("/a/sub");
});

test("a new directory clears a timeout and looks up its own repository", async () => {
  const git = make();
  vi.mocked(ipc.git).mockResolvedValueOnce({ kind: "timeout", reason: "timeout" });
  git.show(true, false);
  git.start();
  await flush();
  expect(git.reason).toBe("timeout");
  git.change({ directory: "/b" });
  expect(git.reason).toBe("");
  await flush();
  expect(vi.mocked(ipc.git).mock.lastCall![0]).toMatchObject({ directory: "/b", root: undefined });
});

test("Git line distinguishes unavailable and stale results and omits only zero badges", () => {
  const entry = { id: 1, name: "A", shell: "wsl" as const, directory: "/a" };
  const tab = new Tab(1, { id: 1, generation: 1 }, entry.shell, undefined, entry);
  const line = () => render(GitLine, { props: { tab, entry } }).body;
  tab.git.reason = "failed";
  expect(line()).toContain("Git 取得不可");
  expect(line()).toContain("Git の情報を取得できません。");
  expect(line()).not.toContain("古い情報");
  tab.git.repo = { ...repo, staged: 0, unstaged: 0, conflicted: 0 };
  const html = line();
  expect(html).toContain("古い情報");
  expect(html).toContain("Git の情報が古くなっています。");
  expect(html).toContain("ステージ済み 0　未ステージ 0　未追跡 4　競合 0");
  expect(html).toContain("?4");
  expect(html).not.toMatch(/S0|M0|!0/);
  tab.event({ cwd: "/a" });
  tab.event({ prompt: "C" });
  expect(line()).not.toContain("前回");
  tab.exit(0);
  expect(line()).toContain("前回");
});

test("discard a result after leaving even when back at the same path, then query once", async () => {
  const git = make();
  let resolve!: (value: GitReport) => void;
  vi.mocked(ipc.git).mockReturnValueOnce(new Promise(done => resolve = done));
  git.show(true, false);
  git.start();
  await flush();
  git.change({ directory: "/b" });
  git.change({ directory: "/a/sub" });
  git.request();
  resolve({ kind: "timeout", reason: "late" });
  await flush();
  expect(git.repo).toEqual(repo);
  expect(git.reason).toBe("");
  expect(ipc.git).toHaveBeenCalledTimes(2);
  expect(vi.mocked(ipc.git).mock.calls[1]![0].root).toBeUndefined();
  git.change({ directory: "/b" });
  expect(git.repo).toBeUndefined();
  expect(git.location().root).toBeUndefined();
});

test("failures preserve status and a timeout waits for return or manual refresh", async () => {
  const git = make();
  git.show(true, false);
  git.start();
  await flush();
  vi.mocked(ipc.git).mockRejectedValueOnce("failure");
  git.request();
  await flush();
  expect(git.repo).toEqual(repo);
  expect(git.reason).toBe("failure");
  for (const manual of [true, false]) {
    vi.mocked(ipc.git).mockResolvedValueOnce({ kind: "timeout", reason: "timeout" });
    git.interval(true);
    await flush();
    const count = vi.mocked(ipc.git).mock.calls.length;
    git.request();
    git.interval(true);
    git.show(true, false);
    await flush();
    expect(ipc.git).toHaveBeenCalledTimes(count);
    expect(git.repo).toEqual(repo);
    expect(git.reason).toBe("timeout");
    if (manual) git.request(true);
    else {
      git.show(false, false);
      git.show(true, false);
    }
    await flush();
    expect(git.reason).toBe("");
    expect(ipc.git).toHaveBeenCalledTimes(count + 1);
  }
  vi.mocked(ipc.git).mockResolvedValueOnce({ kind: "noRepository", reason: "none" });
  git.request();
  await flush();
  expect(git.repo).toBeUndefined();
  expect(git.reason).toBe("");
});

test("a repository without trust replaces an earlier state until the folder, a repository or no repository clears it", async () => {
  const git = make();
  const untrusted: GitReport = { kind: "untrusted", root: "/a" };
  git.show(true, false);
  git.start();
  await flush();
  expect(git.repo).toEqual(repo);
  const refuse = async () => {
    vi.mocked(ipc.git).mockResolvedValueOnce(untrusted);
    git.request();
    await flush();
    expect(git.untrusted).toBe("/a");
    expect(git.repo).toBeUndefined();
    expect(git.reason).toBe("");
    expect(git.location().root).toBeUndefined();
  };
  await refuse();
  git.request();
  await flush();
  expect(git.untrusted).toBeUndefined();
  expect(git.repo).toEqual(repo);
  await refuse();
  vi.mocked(ipc.git).mockResolvedValueOnce({ kind: "noRepository", reason: "" });
  git.request();
  await flush();
  expect(git.untrusted).toBeUndefined();
  await refuse();
  git.change({ directory: "/b" });
  expect(git.untrusted).toBeUndefined();
});

test("a report without trust that arrives after leaving the folder is dropped", async () => {
  const git = make();
  const late = deferred<GitReport>();
  vi.mocked(ipc.git).mockReturnValueOnce(late.promise).mockResolvedValue({ kind: "noRepository", reason: "" });
  git.show(true, false);
  git.start();
  await flush();
  git.change({ directory: "/b" });
  late.resolve({ kind: "untrusted", root: "/a" });
  await flush();
  expect(git.untrusted).toBeUndefined();
});

test("a decision drops the answer to an earlier question and hides only the revoked root", async () => {
  const git = make();
  git.show(true, false);
  git.start();
  await flush();
  git.forget("/other");
  git.forget();
  expect(git.repo).toEqual(repo);
  const late = deferred<GitReport>();
  vi.mocked(ipc.git).mockReturnValueOnce(late.promise);
  git.request();
  await flush();
  git.forget("/a");
  expect(git.repo).toBeUndefined();
  late.resolve(repo);
  await flush();
  expect(git.repo).toBeUndefined();
});

test("Git line offers a decision only while the tab runs", () => {
  const entry = { id: 1, name: "A", shell: "wsl" as const, directory: "/a" };
  const tab = new Tab(1, { id: 1, generation: 1 }, entry.shell, undefined, entry);
  const line = (locale: "ja" | "en" = "ja") => render(GitLine, { props: { tab, entry, locale } }).body;
  expect(line()).not.toContain("Git 停止中");
  tab.git.untrusted = "/a";
  expect(line()).toMatch(/<button tabindex="-1" title="[^"]*\n\/a">Git 停止中<\/button>/);
  expect(line("en")).toContain(">Git off</button>");
  tab.exit(0);
  expect(line()).not.toContain("Git 停止中");
});

test("distinguish missing upstream, unknown difference and level", () => {
  expect(upstream(repo)).toBe("↑2 ↓1");
  expect(upstream({ ...repo, upstream: null })).toBe("Upstream なし");
  expect(upstream({ ...repo, ahead: null })).toBe("差分不明");
  expect(upstream({ ...repo, ahead: 0, behind: 0 })).toBe("差分なし");
  expect(description(repo)).toContain("未追跡 4　競合 1");
});
