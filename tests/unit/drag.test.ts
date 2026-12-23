import { expect, test } from "vitest";
import { drop } from "../../src/lib/drag";
import { initial } from "../../src/lib/model";

test("dropping on a collapsed header appends and dropping above or below a row inserts at that gap", () => {
  const layout = initial();
  const a = layout.groups[0]!;
  const item = (id: number) => ({ id, name: "tab", directory: "~", shell: "wsl" as const });
  const first = item(1), second = item(2), third = item(3);
  a.tabs.push(first, second);
  const b = { id: 2, name: "hidden", collapsed: true, tabs: [third] };
  layout.groups.push(b);
  drop(layout, first, b);
  expect(b.tabs).toEqual([third, first]);
  expect(b.collapsed).toBe(false);
  drop(layout, second, b, third);
  expect(b.tabs).toEqual([second, third, first]);
  drop(layout, second, b, first, true);
  expect(b.tabs).toEqual([third, first, second]);
  drop(layout, a, b, undefined, true);
  expect(layout.groups).toEqual([b, a]);
});
