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
      if (wsl) error = "WSL の一覧を取得できません。WSL のインストールを確認してください。";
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
    <h2 id="new-title">新しいタブ</h2>
    <fieldset disabled={working}>
      <label>シェル
        <select bind:value={shell} onchange={() => { directory = "~"; error = ""; }}>
          <option value="pwsh">PowerShell (pwsh)</option>
          <option value="powershell">Windows PowerShell</option>
          <option value="wsl">WSL（既定）</option>
          {#if shell.startsWith("wsl:") && !distros.includes(shell.slice(4))}
            <option value={shell}>{shellName(shell)}</option>
          {/if}
          {#each distros as distro}
            <option value={"wsl:" + distro}>WSL ・ {distro}</option>
          {/each}
        </select>
      </label>
      <div>
        <label for="directory">開始フォルダー</label>
        <div class="path">
          <input id="directory" bind:value={directory} required spellcheck="false" placeholder="~"/>
          {#if !wsl}
            <button type="button" aria-label="フォルダーを選択" title="フォルダーを選択"
              onclick={async () => {
                try {
                  const path = await ipc.pick();
                  if (path && !wsl) directory = path;
                } catch { error = "フォルダーを選択できません。パスを入力してください。"; }
              }}><Icon name="folder" size={18}/></button>
          {/if}
        </div>
      </div>
      <label>タブ名<input bind:value={name} placeholder={shellName(shell)}/></label>
      <label>起動時のコマンド<input bind:value={command} placeholder="任意" spellcheck="false"/></label>
      <label>グループ
        <select bind:value={target}>
          {#each ws.layout.groups as g}<option value={g.id}>{g.name}</option>{/each}
        </select>
      </label>
    </fieldset>
    {#if error}<p class="problem" role="alert">{error}</p>{/if}
    <div class="buttons">
      <button type="button" disabled={working} onclick={() => dialog.close()}>キャンセル</button>
      <button class="primary" disabled={working}>{working ? "確認中…" : "開く"}</button>
    </div>
  </form>
</dialog>
