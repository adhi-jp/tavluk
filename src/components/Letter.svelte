<script lang="ts">
  import type { Letter } from "../lib/letters.svelte";
  import { when } from "../lib/when";
  import type { Workspace } from "../lib/workspace.svelte";
  import Folded from "./Folded.svelte";

  let { ws, letter }: { ws: Workspace; letter: Letter } = $props();
  const agents = { claude: "Claude Code", codex: "Codex" };
  const id = $derived("letter-" + letter.id);
  const from = $derived(ws.tabs.find(t => t.id === letter.from.tab));
  const to = $derived(ws.tabs.find(t => t.id === letter.to.tab));
</script>

{#snippet party(name: string, agent: keyof typeof agents)}
  <span class="party"><bdi class="name" title={name}>{name}</bdi>{ws.words.agentLabel(agents[agent])}</span>
{/snippet}

{#snippet go()}
  {#if from}
    <button class="go" aria-describedby={id + "-meta"} onclick={() => ws.select(letter.from.tab)}>{ws.words.openSender}</button>
  {/if}
  {#if to}
    <button class="go" aria-describedby={id + "-meta"} onclick={() => ws.select(letter.to.tab)}>{ws.words.openRecipient}</button>
  {/if}
{/snippet}

<article class="letter" data-state={letter.state}>
  <div class="notice-meta" id={id + "-meta"}>
    <time>{when(letter.time, ws.locale)}</time>
    {@render party(from?.name ?? letter.from.name, letter.from.agent)} →
    {@render party(to?.name ?? letter.to.name, letter.to.agent)}
    <span class="state">{ws.words.letter[letter.state]}</span>
  </div>
  <Folded {id} words={ws.words} text={letter.text} actions={from || to ? go : undefined}/>
</article>
