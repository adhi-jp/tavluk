import { shells } from "../../src-tauri/i18n/fixed.json";
import type { Shell } from "./ipc";
import { messages, type Locale } from "./language";

export type Profile = { shell: Shell; directory: string };
export type Launch = Profile & { icon?: string; command?: string; name?: string };
// autoName: Tavluk gave the name, so it follows the display language.
export type Entry = Launch & { id: number; name: string; kind?: "notices"; autoName?: boolean };
export type Group = { id: number; name: string; icon?: string; autoName?: boolean; collapsed: boolean; tabs: Entry[] };
export type Layout = { version: 1; groups: Group[]; active: number | null; sidebarWidth: number; previewWidth: number };

export function initial(locale: Locale = "ja"): Layout {
  return { version: 1, groups: [{ id: 1, name: messages[locale].mainGroup, autoName: true, collapsed: false, tabs: [] }],
    active: null, sidebarWidth: 280, previewWidth: 420 };
}

export function shellName(shell: Shell) {
  if (shell === "pwsh") return shells.POWERSHELL;
  if (shell === "powershell") return shells.WINDOWS_POWERSHELL;
  return shell === "wsl" ? shells.WSL : shell.slice(4);
}

export function entries(layout: Layout) {
  return layout.groups.flatMap(g => g.tabs);
}

// The groups and the notification list, each with the name that Tavluk gives it.
export function givenNames(layout: Layout, locale: Locale): [Group | Entry, string][] {
  const words = messages[locale];
  return [
    ...layout.groups.map((g): [Group, string] => [g, g.id === 1 ? words.mainGroup : words.defaultGroup(g.id)]),
    ...entries(layout).filter(t => t.kind === "notices").map((t): [Entry, string] => [t, words.defaultNoticesName]),
  ];
}

export function translateNames(layout: Layout, locale: Locale) {
  for (const [item, name] of givenNames(layout, locale)) if (item.autoName) item.name = name;
}

export function rename(item: Group | Entry, typed: string) {
  const name = typed.trim();
  if (!name || name === item.name) return;
  item.name = name;
  item.autoName = false;
}

export function containing(layout: Layout, id: number | null) {
  return layout.groups.find(g => g.tabs.some(t => t.id === id));
}

export function select(layout: Layout, id: number) {
  const group = containing(layout, id);
  if (!group) return;
  group.collapsed = false;
  layout.active = id;
}

export function remove(layout: Layout, id: number) {
  const group = containing(layout, id);
  if (!group) return;
  const before = entries(layout);
  const index = before.findIndex(t => t.id === id);
  group.tabs.splice(group.tabs.findIndex(t => t.id === id), 1);
  if (layout.active === id) {
    const next = before[index + 1] ?? before[index - 1];
    if (next) select(layout, next.id);
    else layout.active = null;
  }
}

export function neighbour(layout: Layout, group: Group) {
  const i = layout.groups.indexOf(group);
  return i < 0 ? undefined : layout.groups[i + 1] ?? layout.groups[i - 1];
}

export function removeGroup(layout: Layout, group: Group) {
  const target = neighbour(layout, group);
  if (!target) return;
  const i = layout.groups.indexOf(group);
  if (layout.groups[i + 1]) target.tabs.unshift(...group.tabs);
  else target.tabs.push(...group.tabs);
  if (group.tabs.some(t => t.id === layout.active)) target.collapsed = false;
  layout.groups.splice(i, 1);
}

// Indices refer to gaps in the list before removal, including the final gap.
function move<T>(from: T[], item: T, to: T[], gap: number) {
  const index = from.indexOf(item);
  if (index < 0) return;
  from.splice(index, 1);
  to.splice(Math.max(0, gap - Number(from === to && index < gap)), 0, item);
}

export function moveTab(layout: Layout, tab: Entry, target: Group, gap = target.tabs.length) {
  const from = containing(layout, tab.id);
  if (!from || !layout.groups.includes(target)) return;
  move(from.tabs, tab, target.tabs, gap);
  target.collapsed = false;
}

export function moveGroup(layout: Layout, group: Group, gap: number) {
  move(layout.groups, group, layout.groups, gap);
}

export function directory(raw: string) {
  if (!raw.startsWith("file://")) return raw;
  const path = raw.slice(7);
  const i = path.indexOf("/");
  if (i < 0) return "";
  try { return decodeURIComponent(path.slice(i)); }
  catch { return path.slice(i); }
}

export function folder(path: string) {
  return path.split(/[\\/]/).filter(Boolean).at(-1) ?? path;
}
