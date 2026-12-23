<script lang="ts">
  import { names, type Sessions } from "../lib/sessions.svelte";
  let { sessions }: { sessions: Sessions } = $props();
</script>

<nav aria-label="端末">
  <div class="launch">
    <button disabled={!sessions.ready} onclick={() => sessions.add("powershell")}>PowerShell</button>
    <button disabled={!sessions.ready} onclick={() => sessions.add("wsl")}>WSL</button>
  </div>
  <div class="tabs">
    {#each sessions.tabs as tab (tab.key.id)}
      <div class="tab" class:active={sessions.active === tab}>
        <button class="select" aria-pressed={sessions.active === tab} onclick={() => sessions.select(tab)}>
          <span>{names[tab.shell]}</span>
          <small data-state={tab.state}>{tab.error ? "エラー" : tab.label}</small>
          {#if tab.restored}
            <small class="notice">以前の画面は失われました</small>
          {/if}
        </button>
        <button class="close" aria-label={names[tab.shell] + " を閉じる"} onclick={() => sessions.close(tab)}>×</button>
      </div>
    {/each}
  </div>
</nav>
