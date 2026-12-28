import { expect, test } from "vitest";
import { messages } from "../../src/lib/language";
import { formatTemplates, readLabels, validateCatalogs } from "../../src/lib/locales/catalog";
import { validateFrontendCatalogs } from "../../src/lib/locales/resources";
import fixture from "../fixtures/catalog.json";

const { input, expected, grammar } = fixture;
const signatures = { sample: { line: ["path", "name"] } } as const;

test.each(["en", "ja"] as const)("catalog.messages.%s", locale => {
  const words = messages[locale];
  const opensShell = words.opens(input.shell, input.path);
  expect({
    names: [words.mainGroup, words.defaultGroup(7), words.defaultNoticesName],
    openings: [opensShell, words.opens(input.shell, input.path, input.command), words.eitherWay(opensShell)],
    counts: [
      words.attentionCount(1), words.attentionCount(2),
      words.foundLines(1, 1), words.foundLines(1, 1234), words.foundLines(12345, 1), words.foundLines(12345, 1234),
      words.noticesWithUnread(5),
    ],
    ordinals: [1, 2, 3, 4].map(words.nthTab),
    status: [words.wait.auth, words.openWaitingTab(input.name, words.wait.auth), words.exited(0), words.exited(-1)],
    confirmations: [words.confirmPaste(1), words.confirmPaste(2), words.runningTabs(1), words.runningTabs(2)],
    hints: [words.copyLinkHint(""), words.copyLinkHint(input.key)],
    display: [
      words.shellCommandChoice(input.shell, input.shellCommand), words.imageSize(640, 480, 12345),
      words.imageZoom(125), words.linkTargetHint(words.copyLinkHint()), words.withKey(input.name, input.key),
    ],
    update: words.updateProblem({ inUse: input.programs }),
  }).toEqual(expected[locale]);
});

test("catalog.packaged", () => {
  expect(validateFrontendCatalogs).not.toThrow();
});

test("catalog.escaping", () => {
  const { en, ja } = grammar.catalog;
  expect(() => validateCatalogs(en, { en, ja }, signatures)).not.toThrow();
  const { labels, templates } = ja.sample;
  const format = formatTemplates<typeof signatures.sample>(templates);
  expect(readLabels(labels).title).toBe(grammar.title);
  expect(format("line", { path: input.path, name: input.name })).toBe(grammar.line);
});

test("catalog.missing-label", () => {
  const { en } = grammar.catalog;
  const ja = { sample: { ...grammar.catalog.ja.sample, labels: {} } };
  expect(() => validateCatalogs(en, { en, ja }, signatures)).toThrow("catalog/missing-key: ja.sample.labels.title");
});

test("catalog.extra-label", () => {
  const { en, ja } = grammar.catalog;
  const labels = { ...ja.sample.labels, duplicate: ja.sample.labels.title };
  const candidate = { sample: { ...ja.sample, labels } };
  expect(() => validateCatalogs(en, { en, ja: candidate }, signatures)).toThrow("catalog/extra-key: ja.sample.labels.duplicate");
});

test("catalog.duplicate-top-level-label", () => {
  const { en, ja } = grammar.catalog;
  const another = (title: string) => ({ labels: { title }, templates: {} });
  const reference = { ...en, another: another(en.sample.labels.title) };
  const target = { ...ja, another: another(ja.sample.labels.title) };
  expect(() => validateCatalogs(reference, { en: reference, ja: target }, signatures))
    .toThrow("catalog/duplicate-label: en.another.labels.title");
});

test("catalog.missing-template-in-both-locales", () => {
  const { en, ja } = grammar.catalog;
  const reference = { sample: { ...en.sample, templates: {} } };
  const target = { sample: { ...ja.sample, templates: {} } };
  expect(() => validateCatalogs(reference, { en: reference, ja: target }, signatures))
    .toThrow("catalog/missing-key: en.sample.templates.line");
});

test.each([
  [grammar.invalid.blank, "catalog/invalid-text: ja.sample.templates.line"],
  [grammar.invalid.missingArgument, "catalog/missing-argument: ja.sample.templates.line.name"],
  [grammar.invalid.extraArgument, "catalog/extra-argument: ja.sample.templates.line.owner"],
  [grammar.invalid.brokenBrace, "catalog/invalid-brace: ja.sample.templates.line"],
])("catalog.invalid-template.%# %j", (line, diagnostic) => {
  const { en, ja } = structuredClone(grammar.catalog);
  ja.sample.templates.line = line;
  expect(() => validateCatalogs(en, { en, ja }, signatures)).toThrow(diagnostic);
});
