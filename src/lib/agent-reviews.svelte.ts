import { readIcon } from "./custom-icon";

type ValueChange = { field: string; before: unknown; after: unknown };
type Place = { type: "home" } | {
  type: "active_tab_with_fallback";
  fallback: { type: "home" } | { type: "new_tab"; directory: string };
};

export type AgentReview = {
  id: string;
  tab: number;
  generation: number;
  agent: "codex" | "claude";
  conversation: string;
  preview:
    | { type: "read"; values: Record<string, unknown>; granted: string[] }
    | { type: "setting"; changes: ValueChange[]; was_explicit: boolean; will_be_explicit: boolean }
    | { type: "icon"; target: "tab" | "group" | "profile"; name: string; before: string | null; after: string | null }
    | { type: "profile"; icon?: string; name: string; shell: string; place: Place; escaped_command: string | null };
};

export function canPreviewIcon(preview: AgentReview["preview"]) {
  const next = preview.type === "icon" ? preview.after : preview.type === "profile" ? preview.icon : null;
  return next == null || !!readIcon(next);
}

export type AgentReviewDecision = "stale" | "refused" | "allowed" | "saved" | "not_applied" | "unknown";
type Decision = { approve: boolean; kind: AgentReview["preview"]["type"] };
type Outcome = Exclude<AgentReviewDecision, "unknown"> | "unknownRead" | "unknownWrite" | "unknownDeny";

function decisionOutcome(result: unknown, { approve, kind }: Decision): Outcome {
  if (result === "stale") return result;
  if (!approve) return result === "refused" ? result : "unknownDeny";
  if (result === "not_applied") return result;
  if (kind === "read") return result === "allowed" ? result : "unknownRead";
  return result === "saved" ? result : "unknownWrite";
}

// Quote values before rendering them. Formatting controls and whitespace must
// stay inside the quoted value and must never rearrange or obscure the dialog.
export function reviewValue(value: unknown) {
  return JSON.stringify(value)?.replace(/[\p{C}\p{White_Space}\p{Default_Ignorable_Code_Point}\u2800]/gu, character =>
    Array.from({ length: character.length }, (_, index) =>
      "\\u" + character.charCodeAt(index).toString(16).padStart(4, "0")).join(""));
}

export class AgentReviews {
  list = $state.raw<AgentReview[]>([]);
  visible = $state(false);
  loading = $state(false);
  failed = $state(false);
  outcome = $state<Outcome>();
  private selected = $state<string>();
  request = $derived(this.list.find(item => item.id === this.selected));

  private enabled = $state(false);
  private decision = $state.raw<Decision>();
  deciding = $derived(this.decision !== undefined);
  canRefresh = $derived(this.enabled && !this.loading && !this.deciding);
  private refreshTask?: { again: boolean; done: Promise<void> };

  constructor(
    private readonly fetch: () => Promise<AgentReview[]>,
    private readonly submit: (id: string, approve: boolean) => Promise<unknown>,
    private readonly syncLayout?: () => Promise<void>,
    private readonly refreshProfiles?: (preview: AgentReview["preview"]) => Promise<void>,
  ) {}

  configure(enabled: boolean) {
    if (this.enabled === enabled) return;
    this.enabled = enabled;
    if (enabled) return this.refresh();
    this.refreshTask = undefined;
    this.loading = false;
    this.failed = this.visible;
    if (this.decision) this.outcome = decisionOutcome(undefined, this.decision);
    else if (this.outcome === "stale") this.outcome = undefined;
    this.decision = undefined;
    this.clearRequests();
  }

  refresh() {
    if (!this.enabled) return;
    if (this.refreshTask) {
      this.refreshTask.again = true;
      return this.refreshTask.done;
    }
    const task = { again: false, done: Promise.resolve() };
    this.refreshTask = task;
    this.loading = true;
    task.done = this.load(task);
    return task.done;
  }

  private async load(task: { again: boolean }) {
    do {
      task.again = false;
      try {
        const list = await this.fetch();
        if (task !== this.refreshTask) return;
        if (task.again) continue;
        this.failed = false;
        this.replace(list);
      } catch {
        if (task !== this.refreshTask) return;
        if (task.again) continue;
        this.failed = true;
        this.clearRequests();
      }
    } while (task.again);
    this.loading = false;
    this.refreshTask = undefined;
  }

  private clearRequests() {
    this.list = [];
    this.selected = undefined;
  }

  private replace(list: AgentReview[]) {
    const selected = this.request;
    this.list = list;
    if (!selected || list.some(item => item.id === selected.id && item.tab === selected.tab &&
        item.generation === selected.generation && item.agent === selected.agent && item.conversation === selected.conversation &&
        JSON.stringify(item.preview) === JSON.stringify(selected.preview))) return;
    this.selected = undefined;
    if (!this.deciding) this.outcome = "stale";
  }

  open() {
    if (this.visible || (!this.list.length && !this.failed)) return;
    this.visible = true;
    this.select(this.list[0]?.id);
  }

  close() {
    if (this.deciding) return;
    this.visible = false;
    this.selected = this.outcome = undefined;
  }

  select(id?: string) {
    if (!this.visible || !this.canRefresh) return;
    this.selected = id && this.list.some(item => item.id === id) ? id : undefined;
    this.outcome = undefined;
  }

  async decide(request: AgentReview, approve: boolean) {
    if (!this.visible || !this.canRefresh || request !== this.request) return;
    if (approve && !canPreviewIcon(request.preview)) return;
    const layout = approve && request.preview.type === "icon" && request.preview.target !== "profile";
    const decision = { approve, kind: request.preview.type };
    this.decision = decision;
    let result: unknown;
    try {
      // Publish edits queued while the dialog was waiting before Rust
      // compares the target. Pull back the approved change before closing.
      if (layout) {
        try { await this.syncLayout?.(); }
        catch {
          // Release the pending review even if the page could not sync.
          await this.submit(request.id, false);
          result = "not_applied";
        }
        if (this.decision !== decision) return;
        if (request.id !== this.request?.id) result = "stale";
      }
      if (result === undefined) result = await this.submit(request.id, approve);
      if (layout && result === "saved") await this.syncLayout?.();
      if (approve && result === "saved" && (request.preview.type === "profile" ||
          (request.preview.type === "icon" && request.preview.target === "profile"))) {
        await this.refreshProfiles?.(request.preview);
      }
    } catch {
      // The request may have reached Tavluk even if the IPC failed.
    }
    if (this.decision !== decision) return;
    this.selected = undefined;
    this.outcome = decisionOutcome(result, decision);
    this.decision = undefined;
    await this.refresh();
  }
}
