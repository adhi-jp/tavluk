<script lang="ts">
  import type { Workspace } from "../lib/workspace.svelte";
  import LetterList from "./LetterList.svelte";

  let { ws }: { ws: Workspace } = $props();
  const count = $derived(ws.letters.list.length);

  function restoreScroll(node: HTMLElement) {
    node.scrollTop = ws.letters.paneScroll;
  }
</script>

{#if count || ws.letters.loaded}
  <header class="letter-pane-title">{ws.words.lettersCount(count)}</header>
{/if}
<!-- svelte-ignore a11y_no_noninteractive_tabindex (Keyboard users can scroll messages without buttons.) -->
<section class="letter-pane" aria-label={ws.words.messages} tabindex="0"
  {@attach restoreScroll} onscroll={e => ws.letters.paneScroll = e.currentTarget.scrollTop}>
  {#if ws.letters.failed || ws.letters.listenerFailed || count || ws.letters.loaded}
    <LetterList {ws} surface="pane"/>
  {:else}
    <p class="notice-empty" role="status">{ws.words.connecting}</p>
  {/if}
</section>
