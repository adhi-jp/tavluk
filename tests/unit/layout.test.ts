import { expect, test, vi } from "vitest";
import en from "../../src-tauri/i18n/en.json";
import ja from "../../src-tauri/i18n/ja.json";
import { ipc } from "../../src/lib/ipc";
import { restore, Saver } from "../../src/lib/layout";
import { initial, translateNames, type Layout } from "../../src/lib/model";
import fixture from "../fixtures/layout.json";

test("save failures report once until a successful flush or a different error", async () => {
  const save = vi.spyOn(ipc, "save").mockRejectedValue(fixture.save.diskFull);
  const report = vi.fn();
  const saver = new Saver(1, report);
  try {
    await expect(saver.flush()).rejects.toBe(fixture.save.diskFull);
    save.mockResolvedValueOnce();
    saver.changed(initial());
    await expect(saver.flush()).rejects.toBe(fixture.save.diskFull);
    expect(report).toHaveBeenCalledOnce();
    save.mockRejectedValue(fixture.save.denied);
    await expect(saver.flush()).rejects.toBe(fixture.save.denied);
    save.mockResolvedValueOnce();
    await saver.flush();
    await expect(saver.flush()).rejects.toBe(fixture.save.denied);
    expect(report.mock.calls).toEqual([[fixture.save.diskFull], [fixture.save.denied], [fixture.save.denied]]);
  } finally { saver.stop(); save.mockRestore(); }
});

test("both translations determine whether a save failure is repeated", async () => {
  const failure = { en: en.layout.InvalidSelection, ja: ja.layout.InvalidSelection };
  const another = { ...failure, ja: ja.layout.InvalidTab };
  const save = vi.spyOn(ipc, "save").mockRejectedValueOnce(failure)
    .mockRejectedValueOnce({ ja: failure.ja, en: failure.en }).mockRejectedValueOnce(another);
  const report = vi.fn();
  const saver = new Saver(1, report);
  try {
    await expect(saver.flush()).rejects.toEqual(failure);
    await expect(saver.flush()).rejects.toEqual(failure);
    await expect(saver.flush()).rejects.toEqual(another);
    expect(report.mock.calls).toEqual([[failure], [another]]);
  } finally { saver.stop(); save.mockRestore(); }
});

test("layout merges running ids after a page loss without changing saved launch data", () => {
  const saved = initial();
  saved.groups[0]!.tabs.push({ id: 2, shell: "wsl:Ubuntu", directory: "/home", name: fixture.retainedTab.name, command: "ls" });
  saved.active = 2;
  const data = restore(saved, [2, 3].map(id => ({ key: { id, generation: 1 }, shell: "wsl", modes: "", state: "shell", exited: false })));
  expect(data.groups[0]!.tabs).toHaveLength(2);
  expect(data.groups[0]!.tabs[0]?.command).toBe("ls");
  expect(data.active).toBe(2);
});

test("a name without a mark stays unless it is the Japanese default of its own entry", () => {
  const group = (id: number, name: string) => ({ id, name, collapsed: false, tabs: [] });
  const saved: Layout = { ...initial(), groups: [group(1, fixture.legacyNames.main), group(2, fixture.legacyNames.groupTwo), group(5, fixture.legacyNames.otherGroup)] };
  saved.groups[0]!.tabs = [{ id: 1, kind: "notices", name: fixture.legacyNames.notices, shell: "powershell", directory: "~" }];
  const layout = restore(saved, [], "ja");
  const names = () => [...layout.groups.map(g => g.name), layout.groups[0]!.tabs[0]!.name];
  expect(names()).toEqual([fixture.legacyNames.main, fixture.legacyNames.groupTwo, fixture.legacyNames.otherGroup, fixture.legacyNames.notices]);
  translateNames(layout, "en");
  expect(names()).toEqual([fixture.legacyNames.main, fixture.legacyNames.groupTwo, fixture.legacyNames.otherGroup, fixture.legacyNames.notices]);
});

test("a late save cannot replace a newer arrangement, including on exit", async () => {
  let release!: () => void;
  const save = vi.spyOn(ipc, "save").mockResolvedValue().mockReturnValueOnce(new Promise(resolve => release = resolve));
  const saver = new Saver(1, vi.fn());
  const layout = initial();
  saver.changed(layout);
  layout.sidebarWidth = 302;
  const final = saver.flush(layout);
  await Promise.resolve();
  expect(save.mock.calls).toHaveLength(1);
  expect(save.mock.calls[0]![1]?.sidebarWidth).toBe(280);
  release();
  await final;
  expect(save).toHaveBeenLastCalledWith(1, layout, true);
  save.mockRestore();
});

test("periodic sync reconciles a late reviewed icon without touching a newer edit", async () => {
  const layout = initial();
  const group = layout.groups[0]!;
  const next = 'glyph:["X","",-22,-6,88]';
  group.tabs.push({ id: group.id, name: "A", shell: "powershell", directory: "~" });
  const save = vi.spyOn(ipc, "save").mockResolvedValue([
    { target: "tab", id: group.id, before: null, after: next },
    { target: "group", id: group.id, before: next, after: null },
  ]);
  const saver = new Saver(1, vi.fn(), () => layout);
  try {
    group.icon = next;
    await saver.flush();
    expect(group.icon).toBeUndefined();
    expect(group.tabs[0]!.icon).toBe(next);
    group.tabs[0]!.icon = 'glyph:["B",""]';
    await saver.flush();
    expect(group.tabs[0]!.icon).toBe('glyph:["B",""]');
  } finally { saver.stop(); save.mockRestore(); }
});

test("a failed disk flush can recover without editing the synchronized layout", async () => {
  const layout = initial();
  const save = vi.spyOn(ipc, "save").mockResolvedValue([]);
  const saver = new Saver(1, vi.fn(), () => layout);
  try {
    saver.changed(layout);
    await saver.syncForReview();
    save.mockRejectedValueOnce(fixture.save.diskFull);
    await expect(saver.flush()).rejects.toBe(fixture.save.diskFull);
    await saver.flush();
    await saver.syncForReview();
    expect(save).toHaveBeenLastCalledWith(1, null, false);
  } finally { saver.stop(); save.mockRestore(); }
});

test("approval cannot use the previous layout after a failed queued update", async () => {
  const layout = initial();
  const save = vi.spyOn(ipc, "save").mockRejectedValueOnce(fixture.save.diskFull).mockResolvedValue([]);
  const saver = new Saver(1, vi.fn(), () => layout);
  try {
    saver.changed(layout);
    await saver.flush();
    await expect(saver.syncForReview()).rejects.toThrow();
    saver.changed(layout);
    await saver.syncForReview();
    expect(save).toHaveBeenLastCalledWith(1, null, false);
  } finally { saver.stop(); save.mockRestore(); }
});
