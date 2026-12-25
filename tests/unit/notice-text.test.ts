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

test("HTML folding, line breaks, images and quoted code blocks are tidied", () => {
  const cases = [
    ["<details>\n<summary>変更したファイル</summary>\n\n- `src/a.ts`\n\n</details>\n\n完了", "変更したファイル\n・src/a.ts\n完了"],
    ["前<details open><summary>ログ</summary>本文</details>次", "前\nログ\n本文\n次"],
    ["<details> <summary>ログ</summary> 本文 </details> 次", "ログ\n本文\n次"],
    ['<DETAILS class="a"><Summary>## 見出し</SUMMARY>- 項目</Details>', "見出し\n・項目"],
    ["成功<br>失敗", "成功\n失敗"],
    ["a<BR/>b<br />c", "a\nb\nc"],
    ["前**太<br>字**と[リ<br>ンク](https://e.example)", "前太\n字とリ\nンク"],
    ["- <summary>a</summary>b\n1. <br>c", "・a\nb\n1. c"],
    ["- <details>\n  <summary>a</summary>\n\n  b\n  </details>\n- c", "・a\nb\n・c"],
    ["項目 | 結果\nテスト | 成功<br>警告", "項目 | 結果\nテスト | 成功 警告"],
    ["> ```sh\n> a\n\n## 結果\n- b", "a\n結果\n・b"],
    ["| a<br>b | c <br/> d |", "a b / c d"],
    ["> | <summary>a</summary> | b |", "a / b"],
    ["![画面](shot.png)", "画面"],
    ["![](a.png)", "![](a.png)"],
    ["> ```diff\n> - old\n> + new\n> ```\n> - 次", "- old\n+ new\n・次"],
    ["> ```\n> > prompt\n>   x\n> ```", "> prompt\n  x"],
    ["> > ~~~\n> > > a\n> >\n> > ~~~\n**次**", "> a\n\n次"],
    ["```\n> - a\n> ```\n```", "> - a\n> ```"],
    ["`<details>` と `<br>`", "<details> と <br>"],
    ["```html\n<details>\n a<br>b\n```", "<details>\n a<br>b"],
    ["Vec<T> と <path> と <detailsX> と <kbd>", "Vec<T> と <path> と <detailsX> と <kbd>"],
  ] as const;
  for (const [input, expected] of cases) expect.soft(tidy(input), input).toBe(expected);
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

test("deep quotes and long runs of spaces take no noticeable time", () => {
  // The page waits for this text, and any program in a tab can send it.
  const deep = "> ".repeat(30);
  const start = performance.now();
  expect(tidy(`${deep}\`\`\`\n${deep}a\n${deep.slice(2)}**b**`)).toBe("a\nb");
  expect(tidy("a" + " ".repeat(65536) + "b")).toBe("a" + " ".repeat(998) + "…");
  expect(performance.now() - start).toBeLessThan(500);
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
