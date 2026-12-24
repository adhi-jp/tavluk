import { expect, test } from "vitest";
import { blocked, tidy, untitled } from "../../src/lib/notice-text";

test("formatting goes, words, numbers and literal code stay", () => {
  const cases = [
    ["## 結果", "結果"],
    ["**太字** と __強調__", "太字 と __強調__"],
    ["これは**太字**です。**1回目**：**Enter** で送信", "これは太字です。1回目：Enter で送信"],
    ["計画です。**本体は変更していません。**Codexの計画は**未確認**API", "計画です。本体は変更していません。Codexの計画は未確認API"],
    ["`__init__` and 2 * 3 * 4 and snake_case_name", "__init__ and 2 * 3 * 4 and snake_case_name"],
    ["Use `[a](b)` and `**x**`", "Use [a](b) and **x**"],
    ["``a`b`` and `x`", "a`b and x"],
    ["[説明](https://e.example)", "説明"],
    ["説明は[ここ](a) と [次](b)", "説明はここ と 次"],
    ["- a\n  - b\n* c\n+ d\n1. a", "・a\n・b\n・c\n・d\n1. a"],
    ["| a | b |\n|---|---|\n| `a|b` | **c** |", "a / b\na|b / c"],
    ["> 引用\r\n---\n\n  \n* * *\n次", "引用\n次"],
    ["**[結果](a)** は `**x**` です。**`未検証`**", "結果 は **x** です。未検証"],
    ["---\n##\n**\n>\n|---|---|\n", ""],
    ["[]() **!!!**", ""],
    ["✅", "✅"],
    ["## 結果\n\n```diff\n- removed\n+ added\n\n  # comment\n```\n- 次", "結果\n- removed\n+ added\n\n  # comment\n・次"],
    ["```\n  # comment\n- removed", "  # comment\n- removed"],
    ["```text\n保留\n  **literal**", "保留\n  **literal**"],
    ["**" + "猫".repeat(1000) + "**", "猫".repeat(1000)],
    ["🐕".repeat(1001), "🐕".repeat(999) + "…"],
  ] as const;
  for (const [input, expected] of cases) expect(tidy(input), input).toBe(expected);
});

test("identifiers, arithmetic, globs and indexed calls stay intact outside inline code", () => {
  for (const text of [
    "__init__ と __x__",
    "2**10 = 1024、2**20 = 1048576",
    "src/**/*.ts と tests/**/*.ts",
    "a**x** と **y**B と 3**x** と **y**4",
    "/**a** と **b**/",
    "**a**b**c**",
    "handlers[i](event) と f2[i](x) と _[a](b)",
  ]) expect(tidy(text)).toBe(text);
});

test("fences accept descriptions and close only on the same sign at least as long", () => {
  for (const start of ['```diff title="src/a.ts"', "```12:20:src/a.ts", "~~~diff title=`file`"]) {
    const end = start[0]!.repeat(4);
    expect(tidy(start + "\n- old\n+ new\n  " + end + "  \n- 次")).toBe("- old\n+ new\n・次");
  }
  for (const [fence, other] of [["~~~~", "````"], ["````", "~~~~"]] as const) {
    const body = [other, fence.slice(1), fence + "x", fence + other, "  **literal**"];
    expect(tidy([fence, ...body, fence, "**次**"].join("\n"))).toBe([...body, "次"].join("\n"));
  }
  expect(tidy("```a`b```\n- 次")).toBe("a`b\n・次");
});

test("only one fixed beginning from the right source goes and only if text remains", () => {
  expect(blocked("approve Bash: touch a", false)).toBe("Bash: touch a");
  expect(blocked("answer: approve `a`", false)).toBe("approve `a`");
  expect(blocked("Approval requested: **a**", true)).toBe("**a**");
  for (const s of ["approve ", "answer:  ", "X answer: a", "Approval requested: X"]) expect(blocked(s, false)).toBe(s);
  for (const s of ["answer: a", "approve a", "Approval requested: "]) expect(blocked(s, true)).toBe(s);
  expect(untitled("Question: Question: X")).toEqual({ label: "質問", text: "Question: X" });
  for (const text of ["Question: ", "X Question: a"]) expect(untitled(text)).toEqual({ label: "", text });
});
