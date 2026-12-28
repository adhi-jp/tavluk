<script lang="ts">
  import type { Workspace } from "../lib/workspace.svelte";
  import LetterList from "./LetterList.svelte";

  let { ws }: { ws: Workspace } = $props();
  const failure = $derived(ws.letters.failed || ws.letters.listenerFailed);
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
  {#if failure}
    <div class="letter-status">
      <p class="notice-empty" role="status">{ws.words.lettersPaneFailed}</p>
      <button onclick={() => ws.letters.retry()}>{ws.words.retryLetters}</button>
    </div>
  {:else if ws.letters.loaded && !ws.letters.on}
    <p class="notice-empty" role="status">{ws.words.lettersDisabled}</p>
  {:else if !ws.letters.loaded && !count}
    <p class="notice-empty" role="status">{ws.words.connecting}</p>
  {/if}
  {#if count || (ws.letters.on && !failure)}
    <LetterList {ws} surface="pane"/>
  {/if}
</section>
