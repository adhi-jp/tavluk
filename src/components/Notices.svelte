<script lang="ts">
  import type { Workspace } from "../lib/workspace.svelte";
  import Icon from "./Icon.svelte";

  let { ws }: { ws: Workspace } = $props();

  function when(time: number) {
    const date = new Date(time);
    const clock = date.toTimeString().slice(0, 5);
    return date.toDateString() === new Date().toDateString() ? clock : date.toLocaleDateString("ja-JP") + " " + clock;
  }
</script>

<section id="notices" aria-labelledby="notices-title" tabindex="-1">
  <h2 id="notices-title"><Icon name="bell" size={20}/>通知の一覧</h2>
  {#each ws.notices.list as notice (notice.id)}
    {@const entry = ws.tabs.find(t => t.id === notice.tab)}
    <button disabled={!entry} onclick={() => ws.select(notice.tab)}>
      <span class="source">
        {#if notice.unread}<span class="unread" role="img" aria-label="未読"></span>{/if}
        <time>{when(notice.time)}</time>
        <bdi>{entry?.name ?? notice.name}</bdi>
        {#if !entry}<span>閉じたタブ</span>{/if}
      </span>
      {#if notice.label}<strong>{notice.label}</strong>{/if}
      {#if notice.text}<span>{notice.text}</span>{/if}
    </button>
  {:else}
    <p>通知はありません</p>
  {/each}
</section>
