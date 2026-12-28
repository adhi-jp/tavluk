import { expect, test } from "vitest";
import { blocked, tidy, untitled } from "../../src/lib/notice-text";
import fixture from "../fixtures/notice-text.json";

test("formatting goes, words, numbers and literal code stay", () => {
  const { wideCharacter, emoji, ellipsis } = fixture.limits;
  const cases = [
    ...Object.values(fixture.markdown),
    { input: "**" + wideCharacter.repeat(1000) + "**", expected: wideCharacter.repeat(1000) },
    { input: emoji.repeat(1001), expected: emoji.repeat(999) + ellipsis },
  ];
  for (const { input, expected } of cases) expect(tidy(input, "ja"), input).toBe(expected);
});

test("HTML folding, line breaks, images and quoted code blocks are tidied", () => {
  for (const { input, expected } of Object.values(fixture.folding)) expect.soft(tidy(input, "ja"), input).toBe(expected);
});

test("identifiers, arithmetic, globs and indexed calls stay intact outside inline code", () => {
  for (const text of fixture.preserved) expect(tidy(text, "ja")).toBe(text);
});

test("fences accept descriptions and close only on the same sign at least as long", () => {
  const expected = fixture.fences;
  for (const start of ['```diff title="src/a.ts"', "```12:20:src/a.ts", "~~~diff title=`file`"]) {
    const end = start[0]!.repeat(4);
    expect(tidy(start + expected.openDiff + end + expected.afterFence, "ja")).toBe(expected.closedDiff);
  }
  for (const [fence, other] of [["~~~~", "````"], ["````", "~~~~"]] as const) {
    const body = [other, fence.slice(1), fence + "x", fence + other, "  **literal**"];
    expect(tidy([fence, ...body, fence, expected.formattedNext].join("\n"), "ja")).toBe([...body, expected.next].join("\n"));
  }
  expect(tidy(expected.sameLine, "ja")).toBe(expected.sameLineResult);
});

test("deep quotes and long runs of spaces take no noticeable time", () => {
  // The page waits for this text, and any program in a tab can send it.
  const deep = "> ".repeat(30);
  const start = performance.now();
  expect(tidy(`${deep}\`\`\`\n${deep}a\n${deep.slice(2)}**b**`, "ja")).toBe("a\nb");
  expect(tidy("a" + " ".repeat(65536) + "b", "ja")).toBe("a" + " ".repeat(998) + fixture.limits.ellipsis);
  expect(performance.now() - start).toBeLessThan(500);
});

test("only one fixed beginning from the right source goes and only if text remains", () => {
  const { approvalCommand, answerCalledApprove, fallbackApproval, strict, fallback, repeatQuestionHeading, unrecognizedQuestion } =
    fixture.statusPrefixes;
  expect(blocked(approvalCommand.input, false)).toBe(approvalCommand.expected);
  expect(blocked(answerCalledApprove.input, false)).toBe(answerCalledApprove.expected);
  expect(blocked(fallbackApproval.input, true)).toBe(fallbackApproval.expected);
  for (const text of strict) expect(blocked(text, false)).toBe(text);
  for (const text of fallback) expect(blocked(text, true)).toBe(text);
  expect(untitled(repeatQuestionHeading.input)).toEqual({ heading: "question", text: repeatQuestionHeading.expected });
  for (const text of unrecognizedQuestion) expect(untitled(text)).toEqual({ text });
});

test("a list marker on its own joins the following line in both languages", () => {
  const { source, en, ja } = fixture.list;
  expect(tidy(source, "en")).toBe(en);
  expect(tidy(source, "ja")).toBe(ja);
});

test("a list symbol in fenced code stays on its own line", () => {
  const { source, expected } = fixture.literalMarker;
  expect(tidy(source, "en")).toBe(expected);
  expect(tidy(source, "ja")).toBe(expected);
});
