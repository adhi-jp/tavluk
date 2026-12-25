<script lang="ts">
  import { generatedLabel, type Notice } from "../lib/notices.svelte";
  import { when } from "../lib/when";
  import type { Workspace } from "../lib/workspace.svelte";
  import Folded from "./Folded.svelte";

  let { ws, notice }: { ws: Workspace; notice: Notice } = $props();
  let open = $state(false);
  const id = $derived("notice-" + notice.id);
  const entry = $derived(ws.tabs.find(t => t.id === notice.tab));
  const name = $derived(entry?.name ?? notice.name);
  const tone = $derived(notice.state && ({ 完了: "done", エラー: "error" }[notice.label] ?? "blocked"));
</script>

{#snippet go()}
  <button class="go" aria-describedby={id + "-meta"} onclick={() => ws.select(notice.tab)}>タブを開く</button>
{/snippet}

<article data-state={tone || undefined}>
  <div class="notice-meta" id={id + "-meta"}>
    {#if notice.unread}<span class="unread" role="img" aria-label="未読"></span>{/if}
    <time>{when(notice.time)}</time>
    <bdi class="name" title={name}>{name}</bdi>
    {#if notice.state}<span class="state">{!open && notice.generated ? generatedLabel : notice.label}</span>{/if}
    {#if !entry}<span class="closed">閉じたタブ</span>{/if}
  </div>
  <Folded {id} bind:open text={notice.text} generated={notice.generated}
    title={notice.state ? undefined : notice.label} actions={entry && go}/>
</article>
