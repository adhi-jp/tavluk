import type { AgentReview, AgentReviewDecision } from "./agent-reviews.svelte";
import type { DisplayText, Language, LanguagePreference } from "./language";
import type { MeasurementPage } from "./profiling.svelte";
import type { Layout, Profile } from "./model";
import type { Letter } from "./letters.svelte";
import type { LiveQuestion, QuestionAnswer, ReplyOutcome } from "./question-replies.svelte";
import type { Notice } from "./notices.svelte";
import type { Change as SettingsChange, Form, InstalledFont, Outcome, Settings } from "./settings";
import { invoke } from "@tauri-apps/api/core";

export type LayoutIcon = { target: "tab" | "group"; id: number; before: string | null; after: string | null };
export type Shell = "pwsh" | "powershell" | "wsl" | `wsl:${string}`;
export type Status = "unknown" | "shell" | "idle" | "done" | "error" | "working" | "blocked";
export type Key = Readonly<{ id: number; generation: number }>;
export type Size = { cols: number; rows: number };
export type Details = { state: Status; kind?: "permission" | "question" | "auth"; msg?: string };
export type Existing = Details & { key: Key; shell: Shell; distro?: string | null; modes: string; exited: boolean; code?: number; running?: boolean; cwd?: string };
export type Total = { key: Key; bytes: number };
export type Toast = { lines: string[] };
type NoticeRoute = "foreground" | "failed" | "suppressed" | "content-hidden" | null;
export type ToastGroup = "tabs" | "waits";
export type ToastOwner = { id: number; generation: number; entry: number; status?: Status };
export type UpdateProblem = "previousFailure" | "checkFailed" | { inUse: string[] };
export type Update = { version: string; notes: string; important: boolean; problem: UpdateProblem | null };
export type Directory = { directory: string; hostname?: string };
export type Location = Directory & { epoch: number; key: Key; root?: string };
export type Change = { path: string; from?: string; state: "M" | "A" | "D" | "R" | "C" | "T" | "U" | "?" };
export type Repository = {
  kind: "repository"; root: string; branch: string; detached: boolean;
  upstream: string | null; ahead: number | null; behind: number | null;
  staged: number; unstaged: number; untracked: number; conflicted: number;
  // The first 500 of each kind. The numbers count all of them.
  files: { conflicted: Change[]; staged: Change[]; unstaged: Change[]; untracked: Change[] };
};
export type GitReport = Repository | { kind: "untrusted"; root: string } |
  { kind: "noRepository"; reason: string } | { kind: "failed"; reason: string; trustedRoot?: string } |
  { kind: "timeout"; seconds: number; trustedRoot?: string };
export type CommitFile = {
  key: string; path: string; from?: string; state: string; binary: boolean; patch: string; truncated: boolean;
};
export type Commit = {
  kind: "commit"; root: string; id: string; parents: string[]; author: string; date: string;
  message: string; files: CommitFile[]; truncated: boolean;
};
export type CommitProblem = "invalid" | "noRepository" | "untrusted" | "unknown" | "ambiguous" |
  "notCommit" | "unavailable" | "unsupported" | "timeout" | "tooLarge" | "failed";
export type FileReport = { kind: "file"; root: string; text: string } |
  { kind: "untrusted" | "unavailable" | "tooLarge" | "unsupported" };
export type CommitReport = Commit | { kind: CommitProblem };
// undecided: the user has not said yet whether Tavluk may work in this folder by itself.
export type Checked = Profile & { undecided?: { path: string; repository: boolean } };
export type ImageInfo = { id: string; width: number; height: number; size: number; modified: number };
export type PreviewImage = { path: string; info: ImageInfo };
export type ImageChange = ({ kind: "updated" } & ImageInfo) | { kind: "waiting" | "gone"; id: string };
export type Recent = { images: { path: string; modified: number; size: number }[]; incomplete: boolean };
export type QuestionReceived = { sequence: number; tab: number; sound: boolean };
export type QuestionNotice = {
  sequence: number; tab: number; generation: number; id: string; name: string | null; text: string; time: number;
};
export type LetterRow = Omit<Letter, "text"> & { text?: string };

// Tauri may resend the same payload over postMessage after a lost response.
let inputSerial = 0;

// All tabs share the clipboard. The native commands run on independent threads.
let clipboardReady = Promise.resolve();
let pendingCopy: Promise<void> | undefined;

function onClipboard<T>(operation: () => Promise<T>) {
  const result = clipboardReady.then(operation);
  clipboardReady = result.then(() => {}, () => {});
  return result;
}

export const ipc = {
  git: (location: Location) => invoke<GitReport>("git_status", { location }),
  repositoryFile: (location: Location, path: string) => invoke<FileReport>("repository_file", { location, path }),
  gitCommit: (location: Location, token: string) => invoke<CommitReport>("git_commit", { location, token }),
  trustFolder: (location: Location, root: string, trusted: boolean) =>
    invoke<void>("trust_folder", { location, root, trusted }),
  recent: (location: Location) => invoke<Recent>("recent_images", { location }),
  openImage: (location: Location, candidates: string[]) =>
    invoke<PreviewImage>("open_image", { location, candidates }),
  closeImage: (id: string) => invoke<void>("close_image", { id }),
  viewImage: (id: string) => invoke<void>("view_image", { id }),
  pickImage: () => invoke<string | null>("pick_image"),
  openLink: (location: Location, kind: string, candidates: string[], expected: string[]) =>
    invoke<void>("open_link", { location, kind, candidates, expected }),
  openWeb: (url: string) => invoke<void>("open_web", { url }),
  openFolder: (location: Location) => invoke<void>("open_folder", { location }),
  acknowledgeClose: (id: number) => invoke<boolean>("acknowledge_close", { id }),
  setExitAccepted: (epoch: number, sequence: number, accepted: boolean) =>
    invoke<void>("set_exit_accepted", { epoch, sequence, accepted }),
  selected: (id?: number) => invoke<void>("tab_selected", { id }),
  desktop: () => invoke<{
    language: Language; settings: Settings; layout: Layout | null; warning?: DisplayText | null; notices?: Notice[] | null; update: Update | null;
    pendingQuestions?: QuestionNotice[]; questionThrough?: number;
    retained: { tab: number; group: number };
  }>("desktop"),
  setLanguage: (preference: LanguagePreference) => invoke<Language>("set_language", { preference }),
  restartToUpdate: () => invoke<void>("restart_to_update"),
  save: (epoch: number, layout: Layout | null, flush: boolean) =>
    invoke<LayoutIcon[] | void>("save_layout", { epoch, layout, flush }),
  settings: () => invoke<Settings | null>("refresh_settings"),
  edit: () => invoke<void>("open_settings"),
  settingsForm: () => invoke<Form>("settings_form"),
  saveSettings: (change: SettingsChange) => invoke<Outcome>("save_settings", { change }),
  agentReviews: () => invoke<AgentReview[]>("agent_reviews"),
  reviewAgentRequest: (id: string, approve: boolean) =>
    invoke<AgentReviewDecision>("review_agent_request", { id, approve }),
  liveQuestions: () => invoke<LiveQuestion[]>("live_questions"),
  replyQuestion: (id: string, answer: QuestionAnswer) => invoke<ReplyOutcome>("reply_question", { id, answer }),
  installedFonts: () => invoke<InstalledFont[]>("installed_fonts"),
  distributions: () => invoke<string[]>("distributions"),
  pick: () => invoke<string | null>("pick_directory"),
  validate: (profile: Profile, inherited?: string) => invoke<string>("validate_profile", { profile, inherited }),
  checkFolder: (profile: Profile, reported: boolean) => invoke<Checked>("check_folder", { profile, reported }),
  rememberFolder: (shell: Shell, directory: string, decision?: { path: string; trusted: boolean }) =>
    invoke<void>("remember_folder", { shell, directory, decision }),
  recentFolders: () => invoke<Profile[]>("recent_folders"),
  letters: (known: number[]) => invoke<{ on: boolean; list: LetterRow[] }>("letters", { known }),
  pendingQuestions: (after: number) => invoke<QuestionNotice[]>("pending_questions", { after }),
  keepNotices: (epoch: number, list: Notice[], through: number) =>
    invoke<void>("keep_notices", { epoch, list, through }),
  setProfiling: (epoch: number, enabled: boolean) => invoke<number>("set_profiling", { epoch, enabled }),
  saveProfile: (session: number, page: MeasurementPage) => invoke<boolean>("save_profile", { session, page }),
  writeNotice: (answer: string) => invoke<string | null>("write_notice", { answer }),
  notice: (id: number, notice: Toast | null, context: {
    epoch: number; exitSequence?: number; group?: ToastGroup; owner?: Omit<ToastOwner, "id">; agentText?: boolean;
    resumeExitSequence?: number;
  }) =>
    invoke<NoticeRoute | void | { route: NoticeRoute; resumed: boolean }>("notify_tab", {
      id, epoch: context.epoch, group: context.group ?? "tabs",
      notice: notice && { ...notice, owner: context.owner, exitSequence: context.exitSequence ?? 0, agentText: context.agentText,
        resumeExitSequence: context.resumeExitSequence },
    }),
  attach: () => invoke<{ epoch: number; sessions: Existing[]; toastOwners?: ToastOwner[] }>("pty_attach"),
  start: (epoch: number, key: Key, profile: Profile, size: Size) =>
    invoke<string | null>("pty_start", { epoch, key, profile, ...size }),
  resize: (epoch: number, key: Key, size: Size) =>
    invoke<void>("pty_resize", { epoch, key, ...size }),
  input: (epoch: number, key: Key, data: string | number[], reply: boolean, remaining = 0,
          bracketedPaste?: boolean, explicitEnter?: boolean) =>
    invoke<boolean>("pty_input", { epoch, key, data, reply,
      options: { serial: ++inputSerial, remaining, bracketedPaste, explicitEnter } }),
  async poll(epoch: number, lastBatch: number, totals: Total[], resumeExitSequence?: number) {
    const data = await invoke<ArrayBuffer | number[]>("pty_poll", { epoch, lastBatch, totals, resumeExitSequence });
    // After a fetch failure Tauri sends raw responses as JSON byte arrays for the rest of the page's lifetime.
    return Array.isArray(data) ? new Uint8Array(data).buffer : data;
  },
  ack: (epoch: number, totals: Total[]) => invoke<void>("pty_ack", { epoch, totals }),
  background: (epoch: number, keys: Key[]) => invoke<number[]>("pty_background", { epoch, keys }),
  close: (epoch: number, key: Key) => invoke<void>("pty_close", { epoch, key }),
  get pendingCopy() { return pendingCopy; },
  copy(text: string) {
    const write = onClipboard(() => invoke<void>("copy_text", { text }));
    pendingCopy = write;
    return write.finally(() => {
      if (pendingCopy === write) pendingCopy = undefined;
    });
  },
  paste() {
    // A failed copy cancels the pastes waiting for it. A later copy can still succeed.
    const write = pendingCopy;
    return onClipboard(async () => {
      await write;
      return invoke<string | null>("paste_text");
    });
  },
};
