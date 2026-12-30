import { expect, test } from "vitest";
import { render } from "svelte/server";
import TabStrip from "../../src/components/TabStrip.svelte";
import { groupStatus } from "../../src/lib/attention";
import type { Details } from "../../src/lib/ipc";
import type { Letter } from "../../src/lib/letters.svelte";
import type { Entry } from "../../src/lib/model";
import { moveTab } from "../../src/lib/model";
import { Workspace } from "../../src/lib/workspace.svelte";
import fixture from "../fixtures/agent-overview.json";

test.each(["en", "ja"] as const)("groups.statuses.%s", locale => {
  const ws = new Workspace();
  ws.language = { preference: locale, locale };
  const source = ws.current;
  const tabs: Entry[] = fixture.names.map((name, i) => ({ id: i + 1, name, shell: "pwsh", directory: "~" }));
  tabs[5]!.kind = "notices";
  source.tabs = tabs;
  const states: [number, Details, boolean][] = [
    [0, { state: "working" }, false], [1, { state: "working" }, false], [2, { state: "idle" }, false],
    [3, { state: "unknown" }, false], [4, { state: "blocked" }, true], [6, { state: "blocked", kind: "question" }, false],
  ];
  for (const [index, details, exited] of states) {
    const entry = source.tabs[index]!;
    ws.sessions.start(entry, { key: { id: entry.id, generation: 1 }, shell: entry.shell, modes: "", exited, ...details });
  }
  ws.letters.list = [fixture.letters.reply as Letter];

  const groupRow = () => {
    const html = render(TabStrip, { props: { ws } }).body;
    const start = html.indexOf('id="group-1"');
    return html.slice(start, html.indexOf("</div>", start));
  };
  const counts = () => groupStatus(source.tabs, id => ws.sessions.get(id));
  source.collapsed = true;
  ws.layout.active = tabs[0]!.id;
  const heading = () => {
    const row = groupRow();
    return row.slice(row.indexOf("<span"), row.indexOf("<button")).replace(/<[^>]*>/g, "").trim();
  };
  expect(heading()).toBe(`${source.name} / ${tabs[0]!.name}`);
  expect(groupRow()).toContain(`class="current-tab" title="${tabs[0]!.name}"`);
  expect(groupRow()).toContain('aria-describedby="group-status-1"');
  for (const label of fixture.expected[locale].counts) expect(groupRow()).toContain('title="' + label + '"');
  expect(groupRow()).toContain('class="mail"');
  expect(groupRow()).not.toContain(fixture.expected[locale].attention);
  expect(counts().reduce((sum, { count }) => sum + count, 0)).toBe(7);

  const target = { id: 2, name: fixture.names[7]!, tabs: [], collapsed: true };
  ws.layout.groups.push(target);
  moveTab(ws.layout, source.tabs[0]!, ws.layout.groups[1]!);
  expect(heading()).toBe(source.name);
  expect(groupRow()).not.toContain("current-tab");
  ws.sessions.get(2)!.state = "done";
  ws.letters.list = [];
  expect(counts()).not.toContainEqual(expect.objectContaining({ state: "working" }));
  expect(counts()).toContainEqual({ state: "done", count: 1 });
  expect(groupRow()).not.toContain('class="mail"');

  source.collapsed = false;
  expect(groupRow()).toContain(fixture.expected[locale].attention);
  expect(groupRow()).not.toContain('class="group-count"');
});
