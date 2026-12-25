<script lang="ts">
  import type { Snippet } from "svelte";
  import Icon from "./Icon.svelte";

  let { id, text, title, generated, open = $bindable(false), actions }: {
    id: string; text: string; title?: string; generated?: string; open?: boolean; actions?: Snippet;
  } = $props();
  let cut = $state(false);
  const body = $derived(open ? text : generated ?? text);
  const folds = $derived(open || cut || !!generated);
  const disclosure = $derived(generated ? (open ? "AI の文に戻す" : "原文を表示") : (open ? "折りたたむ" : "続きを読む"));

  function watchFold(node: HTMLElement) {
    // Recheck after text changes even if the clamped box has the same size.
    void body;
    const observer = new ResizeObserver(() => {
      cut = node.scrollHeight > node.clientHeight + 1;
    });
    observer.observe(node);
    return () => observer.disconnect();
  }
</script>

{#if folds || actions}
  <div class="notice-actions">
    {#if folds}
      <button class="fold" aria-expanded={open} aria-controls={id} aria-describedby={id + "-meta"}
        onclick={() => open = !open}>
        <Icon name={open ? "down" : "right"} size={14}/>{disclosure}
      </button>
    {/if}
    {@render actions?.()}
  </div>
{/if}
{#if title}<strong>{title}</strong>{/if}
{#if body || generated}
  <div class={["text", { folded: !open }]} {id} {@attach !open && watchFold}>{body}</div>
{/if}
