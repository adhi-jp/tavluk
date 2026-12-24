<script lang="ts">
  import { ipc } from "../lib/ipc";
  import type { Workspace } from "../lib/workspace.svelte";
  import AiKey from "./AiKey.svelte";
  import Icon from "./Icon.svelte";
  import NoticeEntry from "./NoticeEntry.svelte";

  let { ws }: { ws: Workspace } = $props();
  let editing = $state<{ url: string; stored: boolean }>();

  async function editKey() {
    const ai = ws.settings.ai;
    if (!ai?.entered) return;
    const stored = await ipc.hasAiKey();
    if (ws.settings.ai?.entered && ws.settings.ai.url === ai.url) editing = { url: ai.url, stored };
  }
</script>

<section id="notices" aria-labelledby="notices-title" tabindex="-1">
  <header>
    <h2 id="notices-title"><Icon name="bell" size={20}/>通知の一覧</h2>
    {#if ws.settings.ai?.entered}
      <button onclick={() => editKey().catch(ws.report)}>AI のキー</button>
    {/if}
  </header>
  {#each ws.notices.list as notice (notice.id)}
    <NoticeEntry {ws} {notice}/>
  {:else}
    <p>通知はありません</p>
  {/each}
</section>
{#if editing}
  <AiKey {ws} url={editing.url} stored={editing.stored} close={() => editing = undefined}/>
{/if}
