import { ipc, type Directory, type GitReport, type Key, type Location, type Repository } from "./ipc";

import { messages, type Locale } from "./language";

export function upstream(repo: Repository, locale: Locale = "ja") {
  if (!repo.upstream) return messages[locale].noUpstream;
  if (repo.ahead === null || repo.behind === null) return messages[locale].divergenceUnknown;
  if (!repo.ahead && !repo.behind) return messages[locale].noDivergence;
  return "↑" + repo.ahead + " ↓" + repo.behind;
}

export function description(repo: Repository, locale: Locale = "ja") {
  const words = messages[locale];
  return [
    repo.detached ? words.commit(repo.branch) : words.branch(repo.branch),
    [repo.upstream, upstream(repo, locale)].filter(Boolean).join(" · "),
    words.changes(repo.staged, repo.unstaged, repo.untracked, repo.conflicted),
  ].join("\n");
}

export class Git {
  directory = $state.raw<Directory>({ directory: "~" });
  repo = $state.raw<Repository>();
  reason = $state("");
  private revision = 0;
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
    const root = this.directory.directory === directory.directory ? this.repo?.root : undefined;
    return { ...directory, key: this.key, epoch: this.epoch, root };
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
    if (this.directory.directory !== next.directory) {
      this.revision++;
      this.repo = undefined;
      this.paused = false;
      this.reason = "";
      this.directory = next;
      this.request();
    } else if (this.directory.hostname !== next.hostname) this.directory = next;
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
      if (report.kind === "repository" || report.kind === "noRepository") {
        this.repo = report.kind === "repository" ? report : undefined;
        this.reason = "";
      } else {
        this.reason = report.reason;
        this.paused = report.kind === "timeout";
      }
    }
    if (this.pending) this.schedule(this.pending);
  }
}
