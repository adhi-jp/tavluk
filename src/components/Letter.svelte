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
    <button class="go" id={id + "-from"} aria-describedby={id + "-meta"}
      onclick={e => ws.openLetterTab(letter, "from", e.currentTarget)}>{ws.words.openSender}</button>
  {/if}
  {#if to}
    <button class="go" id={id + "-to"} aria-describedby={id + "-meta"}
      onclick={e => ws.openLetterTab(letter, "to", e.currentTarget)}>{ws.words.openRecipient}</button>
  {/if}
{/snippet}

<article class="letter" id={id + "-row"} tabindex="-1" aria-labelledby={id + "-meta"} data-state={letter.state}>
  <div class="notice-meta" id={id + "-meta"}>
    <time>{when(letter.time, ws.locale)}</time>
    {@render party(from?.name ?? letter.from.name, letter.from.agent)} →
    {@render party(to?.name ?? letter.to.name, letter.to.agent)}
    <span class="state">{ws.words.letter[letter.state]}</span>
  </div>
  <Folded {id} words={ws.words} text={letter.text} actions={from || to ? go : undefined}
    bind:open={() => ws.letters.isExpanded(letter.id), open => ws.letters.expand(letter.id, open)}/>
</article>
