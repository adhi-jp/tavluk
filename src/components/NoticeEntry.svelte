<script lang="ts">
  import { generatedLabel, type Notice } from "../lib/notices.svelte";
  import type { Workspace } from "../lib/workspace.svelte";
  import Icon from "./Icon.svelte";

  let { ws, notice }: { ws: Workspace; notice: Notice } = $props();
  let open = $state(false);
  let cut = $state(false);
  let width = $state(0);
  let body = $state<HTMLElement>();
  const id = $derived("notice-" + notice.id);
  const entry = $derived(ws.tabs.find(t => t.id === notice.tab));
  const summary = $derived(open ? undefined : notice.generated);
  const text = $derived(summary ?? notice.text);
  // A click unfolds an entry that has more to show; any other entry opens its tab.
  const folds = $derived(open || cut || !!notice.generated);
  const tone = $derived(notice.state && ({ 完了: "done", エラー: "error" }[notice.label] ?? "blocked"));

  $effect(() => {
    void [width, text];
    if (body && !open) cut = body.scrollHeight > body.clientHeight + 1;
  });

  function when(time: number) {
    const date = new Date(time);
    const clock = date.toTimeString().slice(0, 5);
    return date.toDateString() === new Date().toDateString() ? clock : `${date.getMonth() + 1}/${date.getDate()} ${clock}`;
  }
</script>

<article data-state={tone || undefined} bind:clientWidth={width}>
  <!-- The button covers the whole entry; its text stays outside, so that it can be read on its own. -->
  <button class="entry" aria-expanded={folds ? open : undefined} aria-controls={folds ? id : undefined} disabled={!entry && !folds}
    onclick={() => folds ? open = !open : ws.select(notice.tab)}>
    {#if notice.unread}<span class="unread" role="img" aria-label="未読"></span>{/if}
    <time>{when(notice.time)}</time>
    <bdi>{entry?.name ?? notice.name}</bdi>
    {#if notice.state}<span class="state">{summary ? generatedLabel : notice.label}</span>{/if}
    {#if !entry}<span class="closed">閉じたタブ</span>{/if}
    {#if !folds && entry}<span class="hint" aria-hidden="true">タブを開く</span>{/if}
  </button>
  {#if folds && entry}<button class="go" onclick={() => ws.select(notice.tab)}>タブを開く</button>{/if}
  {#if folds}<span class="fold"><Icon name={open ? "down" : "right"}/></span>{/if}
  {#if !notice.state && notice.label}<strong>{notice.label}</strong>{/if}
  {#if text}<div class="text" class:folded={!open} {id} bind:this={body}>{text}</div>{/if}
</article>
