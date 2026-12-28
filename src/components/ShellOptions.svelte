<script lang="ts">
  import type { Shell } from "../lib/ipc";
  import { shellName } from "../lib/model";
  import type { Workspace } from "../lib/workspace.svelte";

  let { ws, shell }: { ws: Workspace; shell: Shell | "" } = $props();
  const distros = $derived(ws.distributions ?? []);
</script>

<option value="pwsh">{ws.words.shellCommandChoice(shellName("pwsh"), "pwsh")}</option>
<option value="powershell">{shellName("powershell")}</option>
<option value="wsl">{ws.words.wslDefault}</option>
{#if shell.startsWith("wsl:") && !distros.includes(shell.slice(4))}
  <option value={shell}>{shellName(shell as Shell)}</option>
{/if}
{#each distros as distro (distro)}
  <option value={"wsl:" + distro}>{ws.words.wslDistribution(distro)}</option>
{/each}
