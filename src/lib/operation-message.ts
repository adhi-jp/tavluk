import type { Messages } from "./language";
import type { Entry } from "./model";

type OpenTabFailure = "groupRemoved" | "retryOpen";
type OperationLabel = OpenTabFailure | "distributionsFailed" | "folderUnknown" | "imageDisplayFailed" |
  "noticesFailed" | "otherEnvironment" | "pasteDropped" | "pickFileFailed" | "pickFolderFailed" | "refusedLink" |
  "retryProfile" | "startToOpenImage";
type TabName = string | { kind: "notices" };

export type OperationMessage =
  | { key: OperationLabel }
  | { key: "connectionFailed" | "terminalCloseFailed"; detail: string }
  | { key: "aiNoticeFailed"; cause: "empty" } | { key: "aiNoticeFailed"; cause: "external"; detail: string }
  | { key: "terminalStartFailed"; name?: TabName; detail: string }
  | { key: "ambiguousRequests"; id: number; name?: TabName };

export function operationTabName(entry?: Entry): TabName | undefined {
  return entry?.kind === "notices" && entry.autoName ? { kind: "notices" } : entry?.name;
}

function displayName(name: TabName | undefined, words: Messages) {
  return typeof name === "object" ? words.defaultNoticesName : name;
}

export function operationText(message: OperationMessage, words: Messages): string {
  switch (message.key) {
    case "ambiguousRequests":
      return words.ambiguousRequests(displayName(message.name, words) ?? words.reviewTab(message.id));
    case "terminalStartFailed":
      return words.terminalStartFailed(displayName(message.name, words) ?? words.terminal) + " " + message.detail;
    case "aiNoticeFailed":
      return words.aiNoticeFailed + " " + (message.cause === "empty" ? words.emptyAiReply : message.detail);
    case "connectionFailed":
    case "terminalCloseFailed":
      return words[message.key] + " " + message.detail;
    default:
      return words[message.key];
  }
}

export class OpenTabError extends Error {
  constructor(readonly key: OpenTabFailure, words: Messages) {
    super(words[key]);
  }
}
