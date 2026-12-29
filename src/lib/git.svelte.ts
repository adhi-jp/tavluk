import { ipc, type Directory, type GitReport, type Key, type Location, type Repository } from "./ipc";

import { messages, type Locale } from "./language";

type GitReason = string | Extract<GitReport, { kind: "timeout" }>;

export function gitReason(reason: GitReason | undefined, locale: Locale) {
  return typeof reason === "object" ? messages[locale].gitTimeout(reason.seconds) : reason;
}

export function upstream(repo: Repository, locale: Locale = "ja") {
  const words = messages[locale];
  if (!repo.upstream) return words.noUpstream;
  if (repo.ahead === null || repo.behind === null) return words.divergenceUnknown;
  if (!repo.ahead && !repo.behind) return words.noDivergence;
  return words.divergence(repo.ahead, repo.behind);
}

export function description(repo: Repository, locale: Locale = "ja") {
  const words = messages[locale];
  return [
    repo.detached ? words.commit(repo.branch) : words.branch(repo.branch),
    [repo.upstream, upstream(repo, locale)].filter(Boolean).join(" · "),
    words.changes(repo.staged, repo.unstaged, repo.untracked, repo.conflicted),
  ].join("\n");
}

// Git separates folders with a slash everywhere. An untracked folder ends with one.
export function fileName(path: string) {
  const end = path.lastIndexOf("/", path.length - 2);
  return { name: path.slice(end + 1), parent: path.slice(0, Math.max(0, end)) };
}

// A line break in a name must not look like the end of the path.
export function oneLine(path: string) {
  return path.replace(/[\n\v\f\r\x85\u2028\u2029]/g, " ");
}

export class Git {
  directory = $state.raw<Directory>({ directory: "~" });
  repo = $state.raw<Repository>();
  reason = $state.raw<GitReason>("");
  // The root of a repository in which Git does not run until the user trusts it.
  untrusted = $state<string>();
  // Use this root only to withdraw trust. It provides no repository status.
  private failedRoot = $state<string>();
  get trustedRoot() { return this.repo?.root ?? this.failedRoot; }
  // The folder was looked at and is in no repository.
  outside = $state(false);
  // Remember roots seen while a directory was current. A past root can veto a
  // later lookup, but only Rust decides which root encloses a directory.
  private previousRoots = new Map<string, string>();
  private revision = $state(0);
  get contextRevision() { return this.revision; }
  private started = false;
  private shown = false;
  private collapsed = true;
  private paused = false;
  private pending?: "discover" | "refresh";
  private querying = false;
  private timer?: ReturnType<typeof setTimeout>;

  constructor(private epoch: number, private key: Key, initial: Directory) {
    this.directory = initial;
  }

  location(directory = this.directory): Location {
    const samePlace = this.directory.directory === directory.directory && this.directory.hostname === directory.hostname;
    const root = samePlace ? this.repo?.root : undefined;
    return { ...directory, key: this.key, epoch: this.epoch, root };
  }

  commitLocation(directory: Directory): Location {
    const location = this.location(directory);
    const samePlace = this.directory.directory === directory.directory && this.directory.hostname === directory.hostname;
    location.root ??= (samePlace ? this.untrusted : undefined) ?? this.previousRoots.get(this.directoryKey(directory));
    return location;
  }

  private directoryKey(directory: Directory) {
    return JSON.stringify([directory.directory, directory.hostname]);
  }

  private rememberRoot() {
    const root = this.repo?.root ?? this.untrusted;
    if (!root) return;
    const key = this.directoryKey(this.directory);
    this.previousRoots.delete(key);
    this.previousRoots.set(key, root);
    if (this.previousRoots.size > 64) this.previousRoots.delete(this.previousRoots.keys().next().value!);
  }

  start() {
    this.started = true;
    this.request();
  }

  stop() {
    this.started = false;
    this.revision++;
    this.pending = undefined;
    clearTimeout(this.timer);
    this.timer = undefined;
  }

  show(shown: boolean, collapsed: boolean) {
    const returned = shown && !this.shown;
    const expanded = !collapsed && this.collapsed;
    this.shown = shown;
    this.collapsed = collapsed;
    if (returned) this.paused = false;
    if (returned || expanded) this.request();
  }

  change(next: Directory) {
    if (this.directory.directory !== next.directory || this.directory.hostname !== next.hostname) {
      this.rememberRoot();
      this.revision++;
      this.repo = undefined;
      this.untrusted = undefined;
      this.failedRoot = undefined;
      this.outside = false;
      this.paused = false;
      this.reason = "";
      this.directory = next;
      this.request();
    }
  }

  interval(focused: boolean) {
    if (this.shown && focused && !this.querying) {
      // A subdirectory can become its own worktree without a change of cwd.
      this.schedule(this.directory.directory === this.repo?.root ? "refresh" : "discover");
    }
  }

  stateChanged() {
    this.schedule("refresh");
  }

  private eligible() {
    return this.started && !this.paused && (this.shown || !this.collapsed);
  }

  request(manual = false) {
    if (manual) this.paused = false;
    this.schedule("discover");
  }

  // An answer to a question from before a decision about trust no longer counts.
  forget(revoked?: string) {
    this.revision++;
    if (!revoked || this.trustedRoot !== revoked) return;
    this.repo = undefined;
    this.failedRoot = undefined;
    this.reason = "";
  }

  private schedule(mode: "discover" | "refresh") {
    if (!this.eligible()) return;
    // A prompt, its state and the working directory usually arrive together.
    if (this.pending !== "discover") this.pending = mode;
    if (!this.querying && !this.timer) this.timer = setTimeout(() => void this.refresh(), 60);
  }

  private async refresh() {
    this.timer = undefined;
    if (!this.pending || !this.eligible()) return;
    this.querying = true;
    const location = this.location();
    if (this.pending === "discover" || this.reason) location.root = undefined;
    this.pending = undefined;
    const revision = this.revision;
    let report: GitReport;
    try {
      report = await ipc.git(location);
    } catch (error) {
      report = { kind: "failed", reason: String(error) };
    }
    this.querying = false;
    if (revision === this.revision) {
      if (report.kind === "repository" || report.kind === "noRepository" || report.kind === "untrusted") {
        this.repo = report.kind === "repository" ? report : undefined;
        this.failedRoot = undefined;
        this.untrusted = report.kind === "untrusted" ? report.root : undefined;
        this.outside = report.kind === "noRepository";
        this.reason = "";
      } else {
        if (report.trustedRoot) {
          if (this.repo?.root !== report.trustedRoot) this.repo = undefined;
          this.failedRoot = report.trustedRoot;
          this.untrusted = undefined;
          this.outside = false;
        }
        this.reason = report.kind === "timeout" ? report : report.reason;
        this.paused = report.kind === "timeout";
      }
    }
    if (this.pending) this.schedule(this.pending);
  }
}
