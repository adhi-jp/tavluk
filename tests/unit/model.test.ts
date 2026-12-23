import { expect, test } from "vitest";
import { initial, remove, removeGroup, moveTab, moveGroup, entries, select, directory, folder, repeatDirectory } from "../../src/lib/model";

function example() {
  const layout = initial();
  const tab = (id: number) => ({ id, name: String(id), shell: "pwsh" as const, directory: "~" });
  layout.groups[0]!.tabs.push(tab(4), tab(2), tab(8));
  layout.groups.push({ id: 2, name: "次", collapsed: true, tabs: [tab(9)] });
  layout.active = 2;
  return layout;
}

test("reorder uses insertion gaps and moving a tab preserves its identity and selection", () => {
  const layout = example();
  const a = layout.groups[0]!, b = layout.groups[1]!, tab = a.tabs[1]!;
  moveTab(layout, tab, a, 3);
  expect(a.tabs.map(t => t.id)).toEqual([4, 8, 2]);
  moveTab(layout, tab, b, 0);
  expect(b.tabs[0]).toBe(tab);
  expect(b.collapsed).toBe(false);
  expect(layout.active).toBe(2);
  moveGroup(layout, b, 0);
  expect(entries(layout).map(t => t.id)).toEqual([2, 9, 4, 8]);
});

test("removing a group in either direction preserves tabs and the last group", () => {
  for (const index of [0, 1]) {
    const layout = example();
    const before = entries(layout);
    removeGroup(layout, layout.groups[index]!);
    removeGroup(layout, layout.groups[0]!);
    expect(layout.groups).toHaveLength(1);
    expect(entries(layout)).toEqual(before);
    expect(layout.active).toBe(2);
  }
});

test("closing selects the next neighbour then previous and opens collapsed groups", () => {
  const layout = example();
  remove(layout, 4);
  expect(layout.active).toBe(2);
  select(layout, 8);
  remove(layout, 8);
  expect(layout.active).toBe(9);
  expect(layout.groups[1]!.collapsed).toBe(false);
  remove(layout, 9);
  expect(layout.active).toBe(2);
  remove(layout, 2);
  expect(layout.active).toBeNull();
});

test("reported directories are decoded as text only", () => {
  expect(directory("file://host/home/%E7%8C%AB%20a")).toBe("/home/猫 a");
  expect(folder(directory("C:\\Work\\日本語\\"))).toBe("日本語");
  expect(directory("file://host/%zz")).toBe("/%zz");
  expect(folder("/")).toBe("/");
});

test("PowerShell repeats absolute drive paths but never a server's", () => {
  const profile = { shell: "pwsh" as const, directory: "~" };
  for (const cwd of ["C:\\Work", "d:/"]) {
    expect(repeatDirectory(profile, cwd)).toBe(cwd);
  }
  for (const cwd of ["C:work", "\\work", "\\\\host\\share\\work", "//host/share", "C:\\a\u0085b"]) {
    expect(repeatDirectory(profile, cwd)).toBe("~");
  }
});
