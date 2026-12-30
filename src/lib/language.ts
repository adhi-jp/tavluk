import type { UpdateProblem } from "./ipc";
import { resources } from "./locales/resources";

export type Locale = "en" | "ja";
export type LanguagePreference = "system" | Locale;
export type Language = { preference: LanguagePreference; locale: Locale };
export type LocalizedText = Record<Locale, string>;
export type DisplayText = string | LocalizedText;

export function isLocalizedText(value: unknown): value is LocalizedText {
  return typeof value === "object" && value !== null &&
    "en" in value && typeof value.en === "string" && "ja" in value && typeof value.ja === "string";
}

export function displayText(value: DisplayText, locale: Locale) {
  return typeof value === "string" ? value : value[locale];
}

export function textIdentity(value: DisplayText) {
  return JSON.stringify(typeof value === "string" ? value : [value.en, value.ja]);
}

// Only used while connecting. The desktop supplies the saved preference and Windows UI language.
export function startupLanguage(language: string): Language {
  return { preference: "system", locale: /^ja(-|$)/i.test(language) ? "ja" : "en" };
}

function load(locale: Locale) {
  const { words, list, format } = resources(locale);
  const workspace = format("workspace");
  const terminal = format("terminal");
  const shortcuts = format("shortcuts");
  const openTab = format("openTab");
  const dialogs = format("dialogs");
  const git = format("git");
  const search = format("search");
  const preview = format("preview");
  const links = format("links");
  const update = format("update");
  const notices = format("notices");
  const letters = format("letters");
  const settings = format("settings");
  const questions = format("agentQuestions");
  const reviews = format("agentReviews");
  const number = (value: number) => value.toLocaleString(locale);
  const relativeTime = new Intl.RelativeTimeFormat(locale, { numeric: "always" });
  const ordinals = ["nthTabFirst", "nthTabSecond", "nthTabThird"] as const;

  return {
    ...words,
    questionPending: (count: number) => questions("questionPending", { count: number(count) }),
    questionTime: (seconds: number) => questions("questionTime", { seconds: number(seconds) }),
    questionListItem: (tab: string, question: string) => questions("questionListItem", { tab, question }),
    reviewPending: (count: number) => reviews("reviewPending", { count: number(count) }),
    reviewTab: (id: number) => reviews("reviewTab", { id: number(id) }),
    ambiguousRequests: (name: string) => reviews("ambiguousRequests", { name }),
    defaultGroup: (id: number) => workspace("defaultGroup", { id }),
    terminalStartFailed: (name: string) => terminal("terminalStartFailed", { name }),
    exited: (code: number) => code ? terminal("exited", { code }) : terminal("exitedWithoutCode"),
    atHome: (shell: string) => workspace("atHome", { shell }),
    moveTo: (group: string) => workspace("moveTo", { group }),
    closeNamedTab: (name: string) => workspace("closeNamedTab", { name }),
    namedGroupMenu: (name: string) => workspace("namedGroupMenu", { name }),
    addToNamedGroup: (name: string) => workspace("addToNamedGroup", { name }),
    attentionCount: (count: number) => count === 1
      ? workspace("attentionCountOne") : workspace("attentionCount", { count }),
    statusCount: (state: string, count: number) => workspace("statusCount", { state, count: number(count) }),
    statusCounts: (counts: string[]) => list(counts),
    nextAttentionDetail: (name: string, state: string) => workspace("nextAttentionDetail", { name, state }),
    withKey: (label: string, key: string) => shortcuts("withKey", { label, key }),
    wrongKey: (action: string) => shortcuts("wrongKey", { action }),
    doubleKey: (first: string, action: string, key: string) => shortcuts("doubleKey", { first, action, key }),
    unknownKey: (action: string) => shortcuts("unknownKey", { action }),
    wslDistribution: (distro: string) => openTab("wslDistribution", { distro }),
    shellCommandChoice: (shell: string, command: string) => openTab("shellCommandChoice", { shell, command }),
    folderCount: (count: number) => count === 1 ? openTab("folderCountOne") : openTab("folderCount", { count }),
    opens: (shell: string, folder: string, command?: string) => command
      ? openTab("opensCommand", { shell, folder, command }) : openTab("opensShell", { shell, folder }),
    eitherWay: (line: string) => openTab("eitherWay", {
      line: locale === "en" ? line[0]!.toLowerCase() + line.slice(1) : line,
    }),
    confirmDeleteGroup: (name: string, count: number, to: string) => count === 1
      ? dialogs("confirmDeleteGroupOne", { name, to }) : dialogs("confirmDeleteGroup", { name, count, to }),
    confirmCloseTab: (name: string) => dialogs("confirmCloseTab", { name }),
    runningTabs: (count: number) => count === 1 ? dialogs("runningTabsOne") : dialogs("runningTabs", { count }),
    confirmPaste: (lines: number, trailingBreak = false) => lines === 1 ? dialogs("confirmPasteOne")
      : dialogs(trailingBreak ? "confirmPasteEnding" : "confirmPaste", { lines }),
    gitCount: (kind: "staged" | "unstaged" | "untracked" | "conflicted", count: number) => git(`${kind}Count`, { count }),
    gitTimeout: (seconds: number) => git("gitTimeout", { seconds: number(seconds) }),
    divergence: (ahead: number, behind: number) => git("divergence", { ahead, behind }),
    refreshNamedGit: (name: string) => git("refreshNamedGit", { name }),
    commit: (hash: string) => git("commit", { hash }),
    branch: (name: string) => git("branch", { name }),
    changes: (staged: number, unstaged: number, untracked: number, conflicted: number) =>
      git("changes", { staged, unstaged, untracked, conflicted }),
    previousPath: (path: string) => git("previousPath", { path }),
    firstFiles: (shown: number, total: number) => git("firstFiles", { shown: number(shown), total: number(total) }),
    inGroup: (name: string) => search("inGroup", { name }),
    foundLines: (lines: number, tabs: number) => {
      if (lines === 1) return tabs === 1 ? search("foundLinesOneEach") : search("foundLinesOneLine", { tabs: number(tabs) });
      if (tabs === 1) return search("foundLinesOneTab", { lines: number(lines) });
      return search("foundLines", { lines: number(lines), tabs: number(tabs) });
    },
    wrongPattern: (reason: string) => search("wrongPattern", { reason }),
    newestLines: (shown: number, total: number) => search("newestLines", { shown: number(shown), total: number(total) }),
    modified: (date: string) => preview("modified", { date }),
    imageSize: (width: number, height: number, bytes: number) => preview("imageSize", { width, height, bytes: number(bytes) }),
    imageZoom: (percent: number) => preview("imageZoom", { percent }),
    linkTargetHint: (hint: string) => links("linkTargetHint", { hint }),
    copyLinkHint: (key?: string) => key ? links("copyLinkHintWithKey", { key }) : links("copyLinkHint"),
    copySelectionHint: (key?: string) => key ? links("copySelectionHintWithKey", { key }) : links("copySelectionHint"),
    fileLinkHint: (key?: string) => key ? links("fileLinkHintWithKey", { key }) : links("fileLinkHint"),
    fileSelectionHint: (key?: string) => key ? links("fileSelectionHintWithKey", { key }) : links("fileSelectionHint"),
    commitLinkHint: (key?: string) => key ? links("commitLinkHintWithKey", { key }) : links("commitLinkHint"),
    commitSelectionHint: (key?: string) => key ? links("commitSelectionHintWithKey", { key }) : links("commitSelectionHint"),
    importantUpdate: (version: string) => update("importantUpdate", { version }),
    availableUpdate: (version: string) => update("availableUpdate", { version }),
    updateProblem: (problem: UpdateProblem) => {
      if (problem === "previousFailure") return update("updatePreviousFailure");
      if (problem === "checkFailed") return update("updateCheckFailed");
      return update("updateInUse", { programs: list(problem.inUse) });
    },
    noticesWithUnread: (count: number) => notices("noticesWithUnread", { count }),
    unreadCount: (count: number) => notices("unreadCount", { count }),
    openWaitingTab: (name: string, status: string) => notices("openWaitingTab", { name, status }),
    unclaimedCount: (count: number) => letters("unclaimedCount", { count }),
    unclaimedMessages: (count: number) => count === 1
      ? letters("unclaimedMessagesOne") : letters("unclaimedMessages", { count }),
    lettersCount: (count: number) => count === 1 ? letters("letterCountOne") : letters("lettersCount", { count: number(count) }),
    replyToLetter: (id: number) => letters("replyToLetter", { id: number(id) }),
    letterAge: (time: number, now: number) => {
      const minutes = Math.max(0, Math.floor((now - time) / 60000));
      if (minutes === 0) return words.letterJustNow;
      if (minutes < 60) return relativeTime.format(-minutes, "minute");
      const hours = Math.floor(minutes / 60);
      if (hours < 24) return relativeTime.format(-hours, "hour");
      return relativeTime.format(-Math.floor(hours / 24), "day");
    },
    agentLabel: (agent: string) => letters("agentLabel", { agent }),
    range: (from: string, to: string, usual: string) => settings("range", { from, to, usual }),
    confirmKeyTarget: (url: string) => settings("confirmKeyTarget", { url }),
    confirmTypedKey: (url: string) => settings("confirmTypedKey", { url }),
    sameKey: (action: string) => shortcuts("sameKey", { action }),
    takenDefault: (key: string, action: string) => shortcuts("takenDefault", { key, action }),
    nthTab: (n: number) => shortcuts(ordinals[n - 1] ?? "nthTab", { n }),
    settingsChanged: (items: string[]) => settings("settingsChanged", { items: list(items) }),
    wrongNumber: (from: string, to: string, whole: boolean) =>
      settings(whole ? "wrongWholeNumber" : "wrongNumber", { from, to }),
  };
}

export const messages = { ja: load("ja"), en: load("en") };
export type Messages = typeof messages.ja;
