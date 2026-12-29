<script lang="ts">
  import { onMount } from "svelte";
  import type { LetterSurface } from "../lib/letters.svelte";
  import type { Workspace } from "../lib/workspace.svelte";
  import Letter from "./Letter.svelte";

  let { ws, surface }: { ws: Workspace; surface: LetterSurface } = $props();
  let now = $state(Date.now());
  const failure = $derived(ws.letters.failed || ws.letters.listenerFailed);
  onMount(() => {
    const clock = setInterval(() => now = Date.now(), 60000);
    return () => clearInterval(clock);
  });
</script>

{#if failure}
  <div class="letter-status">
    <p class="notice-empty" role="status">{ws.words.lettersPaneFailed}</p>
    <button onclick={() => ws.letters.retry()}>{ws.words.retryLetters}</button>
  </div>
{:else if ws.letters.loaded && !ws.letters.on}
  <p class="notice-empty" role="status">{ws.words.lettersDisabled}</p>
{/if}
{#each ws.letters.list as letter (letter.id)}
  <Letter {ws} {letter} {surface} {now}/>
{:else}
  {#if !failure && ws.letters.on}<p class="notice-empty">{ws.words.noMessages}</p>{/if}
{/each}
