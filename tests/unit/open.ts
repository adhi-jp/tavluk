import type { Group, Launch } from "../../src/lib/model";
import type { Workspace } from "../../src/lib/workspace.svelte";

export async function open(ws: Workspace, launch: Launch, group: Group = ws.current) {
  return ws.open(launch, await ws.checkPlace(launch), group);
}
