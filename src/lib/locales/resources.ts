import en from "./en.json" with { type: "json" };
import ja from "./ja.json" with { type: "json" };
import { formatTemplates, readLabels, validateCatalogs } from "./catalog.ts";

const catalogs = { en, ja: ja satisfies typeof en };

const argumentsByFeature = {
  workspace: {
    defaultGroup: ["id"],
    atHome: ["shell"],
    moveTo: ["group"],
    closeNamedTab: ["name"],
    namedGroupMenu: ["name"],
    addToNamedGroup: ["name"],
    attentionCountOne: [],
    attentionCount: ["count"],
    statusCount: ["state", "count"],
    nextAttentionDetail: ["name", "state"],
  },
  terminal: {
    terminalStartFailed: ["name"],
    exitedWithoutCode: [],
    exited: ["code"],
  },
  shortcuts: {
    withKey: ["label", "key"],
    wrongKey: ["action"],
    doubleKey: ["first", "action", "key"],
    unknownKey: ["action"],
    sameKey: ["action"],
    takenDefault: ["key", "action"],
    nthTabFirst: ["n"],
    nthTabSecond: ["n"],
    nthTabThird: ["n"],
    nthTab: ["n"],
  },
  openTab: {
    wslDistribution: ["distro"],
    shellCommandChoice: ["shell", "command"],
    folderCountOne: [],
    folderCount: ["count"],
    opensShell: ["shell", "folder"],
    opensCommand: ["shell", "folder", "command"],
    eitherWay: ["line"],
  },
  dialogs: {
    confirmDeleteGroupOne: ["name", "to"],
    confirmDeleteGroup: ["name", "count", "to"],
    confirmCloseTab: ["name"],
    runningTabsOne: [],
    runningTabs: ["count"],
    confirmPasteOne: [],
    confirmPaste: ["lines"],
    confirmPasteEnding: ["lines"],
  },
  git: {
    gitTimeout: ["seconds"],
    stagedCount: ["count"],
    unstagedCount: ["count"],
    untrackedCount: ["count"],
    conflictedCount: ["count"],
    divergence: ["ahead", "behind"],
    refreshNamedGit: ["name"],
    commit: ["hash"],
    branch: ["name"],
    changes: ["staged", "unstaged", "untracked", "conflicted"],
    previousPath: ["path"],
    firstFiles: ["shown", "total"],
  },
  search: {
    inGroup: ["name"],
    foundLinesOneEach: [],
    foundLinesOneLine: ["tabs"],
    foundLinesOneTab: ["lines"],
    foundLines: ["lines", "tabs"],
    wrongPattern: ["reason"],
    newestLines: ["shown", "total"],
  },
  preview: {
    modified: ["date"],
    imageSize: ["width", "height", "bytes"],
    imageZoom: ["percent"],
  },
  links: {
    linkTargetHint: ["hint"],
    copyLinkHint: [],
    copyLinkHintWithKey: ["key"],
    copySelectionHint: [],
    copySelectionHintWithKey: ["key"],
    fileLinkHint: [],
    fileLinkHintWithKey: ["key"],
    fileSelectionHint: [],
    fileSelectionHintWithKey: ["key"],
    commitLinkHint: [],
    commitLinkHintWithKey: ["key"],
    commitSelectionHint: [],
    commitSelectionHintWithKey: ["key"],
  },
  update: {
    importantUpdate: ["version"],
    availableUpdate: ["version"],
    updatePreviousFailure: [],
    updateCheckFailed: [],
    updateInUse: ["programs"],
  },
  notices: {
    noticesWithUnread: ["count"],
    unreadCount: ["count"],
    openWaitingTab: ["name", "status"],
  },
  letters: {
    unclaimedCount: ["count"],
    unclaimedMessagesOne: [],
    unclaimedMessages: ["count"],
    agentLabel: ["agent"],
    letterCountOne: [],
    lettersCount: ["count"],
    replyToLetter: ["id"],
  },
  agentQuestions: {
    questionPending: ["count"],
    questionTime: ["seconds"],
    questionListItem: ["tab", "question"],
  },
  agentReviews: {
    reviewPending: ["count"],
    reviewTab: ["id"],
    ambiguousRequests: ["name"],
  },
  settings: {
    range: ["from", "to", "usual"],
    confirmKeyTarget: ["url"],
    confirmTypedKey: ["url"],
    settingsChanged: ["items"],
    wrongNumber: ["from", "to"],
    wrongWholeNumber: ["from", "to"],
  },
} as const;

export function validateFrontendCatalogs() {
  validateCatalogs(en, catalogs, argumentsByFeature);
}

type ArgumentsByFeature = typeof argumentsByFeature;
type Feature = keyof ArgumentsByFeature;
type Templates = { [F in Feature]: { templates: Record<keyof ArgumentsByFeature[F], string> } };

export function resources(locale: keyof typeof catalogs) {
  // Use the validated common shape for every section. Spreading a separate
  // union of both JSON import types per section creates 2^n combinations.
  const catalog: typeof en = catalogs[locale];
  const templates: Templates = catalog;
  const labels = {
    ...readLabels(catalog.start.labels),
    ...readLabels(catalog.workspace.labels),
    ...readLabels(catalog.terminal.labels),
    ...readLabels(catalog.shortcuts.labels),
    ...readLabels(catalog.openTab.labels),
    ...readLabels(catalog.dialogs.labels),
    ...readLabels(catalog.git.labels),
    ...readLabels(catalog.search.labels),
    ...readLabels(catalog.preview.labels),
    ...readLabels(catalog.links.labels),
    ...readLabels(catalog.update.labels),
    ...readLabels(catalog.notices.labels),
    ...readLabels(catalog.letters.labels),
    ...readLabels(catalog.settings.labels),
    ...readLabels(catalog.agentReviews.labels),
    ...readLabels(catalog.agentQuestions.labels),
  };
  const { listSeparator, ...words } = labels;
  return {
    words,
    list: (values: string[]) => values.join(listSeparator),
    format: <F extends Feature>(feature: F) => formatTemplates<ArgumentsByFeature[F]>(templates[feature].templates),
  };
}
