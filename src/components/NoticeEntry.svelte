<script lang="ts">
  import { noticeLabel, unreviewedQuestion, type Notice } from "../lib/notices.svelte";
  import { when } from "../lib/when";
  import type { Workspace } from "../lib/workspace.svelte";
  import Folded from "./Folded.svelte";

  let { ws, notice }: { ws: Workspace; notice: Notice } = $props();
  let open = $state(false);
  const id = $derived("notice-" + notice.id);
  const entry = $derived(ws.tabs.find(t => t.id === notice.tab));
  const name = $derived(entry?.name ?? notice.name);
  const inMeta = $derived(notice.state || notice.heading === "question");
  const heading = $derived(noticeLabel(notice, ws.locale));
  const tone = $derived(notice.state && (notice.status ?? "blocked"));
  const needsReview = $derived(unreviewedQuestion(notice));

  function reviewQuestion() {
    document.getElementById(id + "-row")?.focus({ preventScroll: true });
    ws.notices.reviewQuestion(notice.id);
  }
</script>

{#snippet actions()}
  {#if needsReview}
    <button class="go" aria-describedby={id + "-meta"} onclick={reviewQuestion}>{ws.words.reviewQuestion}</button>
  {/if}
  {#if entry}
    <button class="go" aria-describedby={id + "-meta"} onclick={() => ws.select(notice.tab)}>{ws.words.openTab}</button>
  {/if}
{/snippet}

<article id={id + "-row"} tabindex="-1" aria-labelledby={id + "-meta"}
  data-state={tone || undefined}>
  <div class="notice-meta" id={id + "-meta"}>
    {#if notice.unread}<span class="unread" role="img" aria-label={ws.words.unread}></span>{/if}
    <time>{when(notice.time, ws.locale)}</time>
    <bdi class="name" title={name}>{name}</bdi>
    {#if inMeta}<span class="state">{!open && notice.generated ? ws.words.generatedNotice : heading}</span>{/if}
    {#if !entry}<span class="closed">{ws.words.closedTab}</span>{/if}
  </div>
  <Folded {id} words={ws.words} bind:open text={notice.text} generated={notice.generated}
    title={inMeta ? undefined : heading} actions={entry || needsReview ? actions : undefined}/>
</article>
