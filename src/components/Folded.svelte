<script lang="ts">
  import type { Messages } from "../lib/language";
  import { untrack, type Snippet } from "svelte";
  import Icon from "./Icon.svelte";

  let { id, words, text, title, generated, open = $bindable(false), actions }: {
    id: string; words: Messages; text: string; title?: string; generated?: string; open?: boolean; actions?: Snippet;
  } = $props();
  let cut = $state(untrack(() => open));
  const body = $derived(open ? text : generated ?? text);
  const folds = $derived(open || cut || !!generated);
  const disclosure = $derived(generated ? (open ? words.showGenerated : words.showOriginal) : (open ? words.collapse : words.readMore));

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
