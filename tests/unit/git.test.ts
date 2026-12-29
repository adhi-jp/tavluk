import { afterEach, beforeEach, expect, test, vi } from "vitest";
import { render } from "svelte/server";
import Changes from "../../src/components/Changes.svelte";
import GitLine from "../../src/components/GitLine.svelte";
import { Tab } from "../../src/lib/sessions.svelte";
import { Git, description, fileName, upstream } from "../../src/lib/git.svelte";
import { ipc, type GitReport, type Repository } from "../../src/lib/ipc";
import { Workspace } from "../../src/lib/workspace.svelte";
import { deferred } from "./deferred";
import fixture from "../fixtures/git.json";

const repo: Repository = {
  kind: "repository", root: "/a", branch: "main", detached: false, upstream: "origin/main",
  ahead: 2, behind: 1, staged: 2, unstaged: 3, untracked: 4, conflicted: 1,
  files: { conflicted: [], staged: [], unstaged: [], untracked: [] },
};
const make = () => new Git(3, { id: 1, generation: 2 }, { directory: "/a/sub" });
const timeout = { kind: "timeout", seconds: fixture.timeout.seconds } as const;
const flush = () => vi.advanceTimersByTimeAsync(100);
beforeEach(() => {
  vi.useFakeTimers();
  vi.spyOn(ipc, "git").mockResolvedValue(repo);
});
afterEach(() => { vi.useRealTimers(); vi.restoreAllMocks(); vi.unstubAllGlobals(); });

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
  vi.mocked(ipc.git).mockResolvedValueOnce({ kind: "failed", reason: fixture.errors.failed });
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
  vi.mocked(ipc.git).mockResolvedValueOnce(timeout);
  git.show(true, false);
  git.start();
  await flush();
  expect(git.reason).toEqual(timeout);
  git.change({ directory: "/b" });
  expect(git.reason).toBe("");
  await flush();
  expect(vi.mocked(ipc.git).mock.lastCall![0]).toMatchObject({ directory: "/b", root: undefined });
});

test.each(["en", "ja"] as const)("Git line status abbreviations in %s", locale => {
  const entry = { id: 1, name: "A", shell: "wsl" as const, directory: "/a" };
  const tab = new Tab(1, { id: 1, generation: 1 }, entry.shell, undefined, entry);
  tab.git.repo = repo;
  const html = render(GitLine, { props: { tab, entry, locale } }).body;
  for (const badge of fixture.line.badges) expect(html).toContain(">" + badge + "</span>");
  expect(upstream(repo, locale)).toBe(fixture.divergence.counts);
});

test("Git line distinguishes unavailable and stale results and omits only zero badges", () => {
  const entry = { id: 1, name: "A", shell: "wsl" as const, directory: "/a" };
  const tab = new Tab(1, { id: 1, generation: 1 }, entry.shell, undefined, entry);
  const line = () => render(GitLine, { props: { tab, entry } }).body;
  tab.git.reason = fixture.errors.failed;
  expect(line()).toContain(fixture.line.unavailable);
  expect(line()).toContain(fixture.line.unavailableExplanation);
  expect(line()).not.toContain(fixture.line.stale);
  tab.git.repo = { ...repo, staged: 0, unstaged: 0, conflicted: 0 };
  const html = line();
  expect(html).toContain(fixture.line.stale);
  expect(html).toContain(fixture.line.staleExplanation);
  expect(html).toContain(fixture.line.statusCounts);
  expect(html).toContain("?4");
  expect(html).not.toMatch(/S0|M0|!0/);
  tab.event({ cwd: "/a" });
  tab.event({ prompt: "C" });
  expect(line()).not.toContain(fixture.line.previousPath);
  tab.exit(0);
  expect(line()).toContain(fixture.line.previousPath);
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
  resolve(timeout);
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
  vi.mocked(ipc.git).mockRejectedValueOnce(fixture.errors.failure);
  git.request();
  await flush();
  expect(git.repo).toEqual(repo);
  expect(git.reason).toBe(fixture.errors.failure);
  for (const manual of [true, false]) {
    vi.mocked(ipc.git).mockResolvedValueOnce(timeout);
    git.interval(true);
    await flush();
    const count = vi.mocked(ipc.git).mock.calls.length;
    git.request();
    git.interval(true);
    git.show(true, false);
    await flush();
    expect(ipc.git).toHaveBeenCalledTimes(count);
    expect(git.repo).toEqual(repo);
    expect(git.reason).toEqual(timeout);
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

test("a failed status can confirm trust, preserve a matching result or identify a new root", async () => {
  const git = make();
  const query = async (report: GitReport) => {
    vi.mocked(ipc.git).mockResolvedValueOnce(report);
    git.request(true);
    await flush();
  };
  git.show(true, false);
  git.start();
  await query({ kind: "untrusted", root: "/a" });
  await query({ ...timeout, trustedRoot: "/a" });
  expect(git.untrusted).toBeUndefined();
  expect(git.trustedRoot).toBe("/a");
  await query(repo);
  await query({ kind: "failed", reason: fixture.errors.failed, trustedRoot: "/a" });
  expect(git.repo).toEqual(repo);
  await query({ ...timeout, trustedRoot: "/a/sub" });
  expect(git.repo).toBeUndefined();
  expect(git.trustedRoot).toBe("/a/sub");
  await query({ kind: "noRepository", reason: "" });
  expect(git.trustedRoot).toBeUndefined();
  await query({ ...timeout, trustedRoot: "/a" });
  expect(git.outside).toBe(false);
  git.change({ directory: "/other" });
  expect(git.trustedRoot).toBeUndefined();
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
  expect(line()).not.toContain(fixture.line.gitOff);
  tab.git.untrusted = "/a";
  expect(line()).toMatch(new RegExp(fixture.line.disabledButton));
  expect(line("en")).toContain(fixture.line.gitOffEnglish);
  tab.exit(0);
  expect(line()).not.toContain(fixture.line.gitOff);
});

test("no repository differs from a folder that was not read yet", async () => {
  const git = make();
  vi.mocked(ipc.git).mockResolvedValueOnce({ kind: "noRepository", reason: "" });
  git.show(true, false);
  git.start();
  expect(git.outside).toBe(false);
  await flush();
  expect(git.outside).toBe(true);
  git.change({ directory: "/b" });
  expect(git.outside).toBe(false);
  await flush();
  expect(git.repo).toEqual(repo);
  expect(git.outside).toBe(false);
});

test("a path is divided into its last part and its folder", () => {
  expect(fileName("a.txt")).toEqual({ name: "a.txt", parent: "" });
  expect(fileName(fixture.path.withSpaces)).toEqual({ name: fixture.path.basenameWithSpaces, parent: "src" });
  expect(fileName("out/deep/")).toEqual({ name: "deep/", parent: "out" });
  expect(fileName("notes/")).toEqual({ name: "notes/", parent: "" });
  expect(fileName("a\\b/c")).toEqual({ name: "c", parent: "a\\b" });
});

test("the list of changes has its own text for each state", () => {
  vi.stubGlobal("document", { getElementById: () => null, querySelector: () => null });
  const ws = new Workspace();
  const pane = () => render(Changes, { props: { ws } }).body.replace(/<!--.*?-->/g, "");
  expect(pane()).toContain(fixture.changes.noTab);
  ws.openNotices();
  expect(pane()).toContain(fixture.changes.noTab);
  ws.layout.groups[0]!.tabs.push({ id: 90, name: "A", shell: "wsl", directory: "/a" });
  ws.layout.active = 90;
  expect(pane()).toContain(fixture.changes.onStart);
  const tab = ws.sessions.get(ws.repeat()!)!;
  const { git } = tab;
  expect(pane()).toContain(fixture.changes.checking);
  git.outside = true;
  expect(pane()).toContain(fixture.changes.noRepository);
  git.reason = fixture.errors.details;
  expect(pane()).toMatch(new RegExp(fixture.changes.failureWithDetails, "s"));
  git.untrusted = "/a";
  expect(pane()).toMatch(new RegExp(fixture.changes.trustButton, "s"));
  expect(pane()).not.toContain(fixture.errors.details);
  git.untrusted = undefined;
  git.repo = { ...repo, staged: 0, unstaged: 0, untracked: 0, conflicted: 0 };
  expect(pane()).toMatch(new RegExp(fixture.changes.staleWithDetails, "s"));
  git.repo = {
    ...repo, staged: 1, unstaged: 0, untracked: 1234, conflicted: 1,
    files: {
      conflicted: [{ path: fixture.path.bidiAndNewline, state: "U" }],
      staged: [{ path: "src/new.ts", from: "src/old.ts", state: "R" }],
      unstaged: [],
      untracked: [{ path: fixture.path.replacementCharacter, state: "?" }, { path: fixture.path.replacementCharacter, state: "?" }],
    },
  };
  git.reason = "";
  const html = pane();
  expect(html).toContain(ws.words.previous);
  expect([...html.matchAll(/<h3>(.*?) <span class="count">(.*?)</g)].map(m => m.slice(1))).toEqual([
    [fixture.changes.conflictedSection, "1"], [fixture.changes.stagedSection, "1"], [fixture.changes.untrackedSection, fixture.changes.formattedCount],
  ]);
  expect(html).toContain(fixture.changes.conflictedPathTitle);
  expect(html).toContain(fixture.changes.escapedConflictedPath);
  expect(html).toContain('<li title="src/new.ts\nsrc/old.ts">');
  expect(html).toContain(fixture.changes.previousPathArrow);
  expect(html).toContain(fixture.changes.renameLabel);
  expect(html).not.toContain("<b>");
  expect(html).toContain(fixture.changes.fileLimit);
  expect(html).toContain(fixture.changes.refreshLabel);
  tab.exit(0);
  expect(pane()).toContain(fixture.changes.lastReadAfterExit);
  expect(pane()).toContain("src/old.ts");
  expect(pane()).not.toContain(fixture.changes.refreshLabel);
  git.repo = undefined;
  git.reason = fixture.errors.details;
  expect(pane()).toContain(fixture.changes.noRepository);
  expect(pane()).not.toContain(fixture.errors.details);
  git.outside = false;
  expect(pane()).toContain(fixture.changes.noTab);
  ws.stop();
});

test("distinguish missing upstream, unknown difference and level", () => {
  expect(upstream(repo)).toBe(fixture.divergence.counts);
  expect(upstream({ ...repo, upstream: null })).toBe(fixture.divergence.noUpstream);
  expect(upstream({ ...repo, ahead: null })).toBe(fixture.divergence.unknown);
  expect(upstream({ ...repo, ahead: 0, behind: 0 })).toBe(fixture.divergence.none);
  expect(description(repo)).toContain(fixture.divergence.changedFileCounts);
});
