import { moveGroup, moveTab, type Entry, type Group, type Layout } from "./model";

export type Item = Entry | Group;

export function drop(layout: Layout, item: Item, group: Group, tab?: Entry, after = false) {
  if ("tabs" in item) moveGroup(layout, item, layout.groups.indexOf(group) + Number(after));
  else moveTab(layout, item, group, tab ? group.tabs.indexOf(tab) + Number(after) : group.tabs.length);
}

export type Action = { label: string; run: () => void; disabled?: boolean };
export type Menu = { x: number; y: number; name: string; actions: Action[] };
