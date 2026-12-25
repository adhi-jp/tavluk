<script lang="ts">
  import { onMount, tick } from "svelte";
  import { ipc, type Shell } from "../lib/ipc";
  import { shellName, type Group } from "../lib/model";
  import type { Workspace } from "../lib/workspace.svelte";
  import Icon from "./Icon.svelte";

  let { ws, group }: { ws: Workspace; group: Group } = $props();
  let dialog: HTMLDialogElement;
  let shell = $state<Shell>("powershell");
  let wsl = $derived(shell.startsWith("wsl"));
  let directory = $state("~");
  let name = $state("");
  let command = $state("");
  let target = $state(0);
  let distros = $state<string[]>([]);
  let error = $state("");
  let working = $state(false);

  onMount(() => {
    shell = ws.settings.new_tab.shell;
    directory = ws.settings.new_tab.directory;
    target = group.id;
    dialog.showModal();
    void ipc.distributions().then(list => distros = list).catch(() => {
      if (wsl) error = ws.words.distributionsFailed;
    });
  });

  async function submit(e: SubmitEvent) {
    e.preventDefault();
    const to = ws.layout.groups.find(g => g.id === target);
    if (!to || working) return;
    working = true;
    error = "";
    try {
      await ws.open({ shell, directory, name, command: command.trim() ? command : undefined }, to);
      dialog.close();
      ws.creating = undefined;
      await tick();
      ws.focus();
    } catch (e) {
      error = e instanceof Error ? e.message : String(e);
    } finally { working = false; }
  }
</script>

<dialog aria-labelledby="new-title" bind:this={dialog} onclose={() => ws.creating = undefined}
  oncancel={e => { if (working) e.preventDefault(); }}>
  <form onsubmit={submit}>
    <h2 id="new-title">{ws.words.newTab}</h2>
    <fieldset disabled={working}>
      <label>{ws.words.state.shell}
        <select bind:value={shell} onchange={() => { directory = "~"; error = ""; }}>
          <option value="pwsh">PowerShell (pwsh)</option>
          <option value="powershell">Windows PowerShell</option>
          <option value="wsl">{ws.words.wslDefault}</option>
          {#if shell.startsWith("wsl:") && !distros.includes(shell.slice(4))}
            <option value={shell}>{shellName(shell)}</option>
          {/if}
          {#each distros as distro (distro)}
            <option value={"wsl:" + distro}>{ws.words.wslDistribution(distro)}</option>
          {/each}
        </select>
      </label>
      <div>
        <label for="directory">{ws.words.startDirectory}</label>
        <div class="path">
          <input id="directory" bind:value={directory} required spellcheck="false" placeholder="~"/>
          {#if !wsl}
            <button type="button" aria-label={ws.words.pickFolder} title={ws.words.pickFolder}
              onclick={async () => {
                try {
                  const path = await ipc.pick();
                  if (path && !wsl) directory = path;
                } catch { error = ws.words.pickFolderFailed; }
              }}><Icon name="folder" size={18}/></button>
          {/if}
        </div>
      </div>
      <label>{ws.words.tabName}<input bind:value={name} placeholder={shellName(shell)}/></label>
      <label>{ws.words.startupCommand}<input bind:value={command} placeholder={ws.words.optional} spellcheck="false"/></label>
      <label>{ws.words.group}
        <select bind:value={target}>
          {#each ws.layout.groups as g (g.id)}<option value={g.id}>{g.name}</option>{/each}
        </select>
      </label>
    </fieldset>
    {#if error}<p class="problem" role="alert">{error}</p>{/if}
    <div class="buttons">
      <button type="button" disabled={working} onclick={() => dialog.close()}>{ws.words.cancel}</button>
      <button class="primary" disabled={working}>{working ? ws.words.checking : ws.words.open}</button>
    </div>
  </form>
</dialog>
