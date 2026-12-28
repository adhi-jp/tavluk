<script lang="ts">
  import { onMount } from "svelte";
  import type { LetterSurface } from "../lib/letters.svelte";
  import type { Workspace } from "../lib/workspace.svelte";
  import Letter from "./Letter.svelte";

  let { ws, surface }: { ws: Workspace; surface: LetterSurface } = $props();
  let now = $state(Date.now());
  onMount(() => {
    const clock = setInterval(() => now = Date.now(), 60000);
    return () => clearInterval(clock);
  });
</script>

{#each ws.letters.list as letter (letter.id)}
  <Letter {ws} {letter} {surface} {now}/>
{:else}
  <p class="notice-empty">{ws.words.noMessages}</p>
{/each}
