<script lang="ts">
  import { noticeLabel, type Notice } from "../lib/notices.svelte";
  import { when } from "../lib/when";
  import type { Workspace } from "../lib/workspace.svelte";
  import Folded from "./Folded.svelte";

  let { ws, notice }: { ws: Workspace; notice: Notice } = $props();
  let open = $state(false);
  const id = $derived("notice-" + notice.id);
  const entry = $derived(ws.tabs.find(t => t.id === notice.tab));
  const name = $derived(entry?.name ?? notice.name);
  const heading = $derived(noticeLabel(notice, ws.locale));
  const tone = $derived(notice.state && (notice.status ?? "blocked"));
</script>

{#snippet go()}
  <button class="go" aria-describedby={id + "-meta"} onclick={() => ws.select(notice.tab)}>{ws.words.openTab}</button>
{/snippet}

<article data-state={tone || undefined}>
  <div class="notice-meta" id={id + "-meta"}>
    {#if notice.unread}<span class="unread" role="img" aria-label={ws.words.unread}></span>{/if}
    <time>{when(notice.time, ws.locale)}</time>
    <bdi class="name" title={name}>{name}</bdi>
    {#if notice.state}<span class="state">{!open && notice.generated ? ws.words.generatedNotice : heading}</span>{/if}
    {#if !entry}<span class="closed">{ws.words.closedTab}</span>{/if}
  </div>
  <Folded {id} words={ws.words} bind:open text={notice.text} generated={notice.generated}
    title={notice.state ? undefined : heading} actions={entry && go}/>
</article>
