<script lang="ts">
  import { generatedLabel, type Notice } from "../lib/notices.svelte";
  import type { Workspace } from "../lib/workspace.svelte";
  import Icon from "./Icon.svelte";

  let { ws, notice }: { ws: Workspace; notice: Notice } = $props();
  let open = $state(false);
  let cut = $state(false);
  const id = $derived("notice-" + notice.id);
  const entry = $derived(ws.tabs.find(t => t.id === notice.tab));
  const name = $derived(entry?.name ?? notice.name);
  const summary = $derived(open ? undefined : notice.generated);
  const text = $derived(summary ?? notice.text);
  const folds = $derived(open || cut || !!notice.generated);
  const disclosure = $derived(notice.generated ? (open ? "AI の文に戻す" : "原文を表示") : (open ? "折りたたむ" : "続きを読む"));
  const tone = $derived(notice.state && ({ 完了: "done", エラー: "error" }[notice.label] ?? "blocked"));

  function watchFold(body: HTMLElement) {
    // Recheck after text changes even if the clamped box has the same size.
    void text;
    const observer = new ResizeObserver(() => {
      cut = body.scrollHeight > body.clientHeight + 1;
    });
    observer.observe(body);
    return () => observer.disconnect();
  }

  function when(time: number) {
    const date = new Date(time);
    const clock = date.toTimeString().slice(0, 5);
    return date.toDateString() === new Date().toDateString() ? clock : `${date.getMonth() + 1}/${date.getDate()} ${clock}`;
  }
</script>

<article data-state={tone || undefined}>
  <div class="notice-meta" id={id + "-meta"}>
    {#if notice.unread}<span class="unread" role="img" aria-label="未読"></span>{/if}
    <time>{when(notice.time)}</time>
    <bdi class="name" title={name}>{name}</bdi>
    {#if notice.state}<span class="state">{summary ? generatedLabel : notice.label}</span>{/if}
    {#if !entry}<span class="closed">閉じたタブ</span>{/if}
  </div>
  {#if folds || entry}
    <div class="notice-actions">
      {#if folds}
        <button class="fold" aria-expanded={open} aria-controls={id} aria-describedby={id + "-meta"}
          onclick={() => open = !open}>
          <Icon name={open ? "down" : "right"} size={14}/>{disclosure}
        </button>
      {/if}
      {#if entry}
        <button class="go" aria-describedby={id + "-meta"} onclick={() => ws.select(notice.tab)}>タブを開く</button>
      {/if}
    </div>
  {/if}
  {#if !notice.state && notice.label}<strong>{notice.label}</strong>{/if}
  {#if text || notice.generated}
    <div class={["text", { folded: !open }]} {id} {@attach !open && watchFold}>{text}</div>
  {/if}
</article>
