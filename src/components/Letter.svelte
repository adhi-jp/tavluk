<script lang="ts">
  import { agents } from "../../src-tauri/i18n/fixed.json";
  import type { Letter, LetterSurface } from "../lib/letters.svelte";
  import { when } from "../lib/when";
  import type { Workspace } from "../lib/workspace.svelte";
  import Folded from "./Folded.svelte";

  let { ws, letter, surface, now }: { ws: Workspace; letter: Letter; surface: LetterSurface; now: number } = $props();
  const agentNames = { claude: agents.CLAUDE_DISPLAY_NAME, codex: agents.CODEX_DISPLAY_NAME };
  const prefix = $derived(surface === "pane" ? "pane-letter-" : "letter-");
  const id = $derived(prefix + letter.id);
  const parent = $derived(ws.letters.parent(letter));
  const from = $derived(ws.tabs.find(t => t.id === letter.from.tab));
  const to = $derived(ws.tabs.find(t => t.id === letter.to.tab));

  function showParent() {
    const current = ws.letters.parent(letter);
    if (!current) return;
    const row = document.getElementById(prefix + current.id + "-row");
    row?.scrollIntoView({ block: "nearest" });
    row?.focus({ preventScroll: true });
  }
</script>

{#snippet party(name: string, agent: keyof typeof agentNames)}
  <span class="party"><bdi class="name" title={name}>{name}</bdi>{ws.words.agentLabel(agentNames[agent])}</span>
{/snippet}

{#snippet go()}
  {#if from}
    <button class="go" id={id + "-from"} aria-describedby={id + "-meta"}
      onclick={e => ws.openLetterTab(letter, "from", e.currentTarget, surface)}>{ws.words.openSender}</button>
  {/if}
  {#if to}
    <button class="go" id={id + "-to"} aria-describedby={id + "-meta"}
      onclick={e => ws.openLetterTab(letter, "to", e.currentTarget, surface)}>{ws.words.openRecipient}</button>
  {/if}
{/snippet}

<article class="letter" id={id + "-row"} tabindex="-1" aria-labelledby={id + "-meta"} data-state={letter.state}>
  <div class="notice-meta" id={id + "-meta"}>
    <time datetime={new Date(letter.time).toISOString()}>{when(letter.time, ws.locale)}</time>
    <span>{ws.words.letterAge(letter.time, now)}</span>
    {@render party(from?.name ?? letter.from.name, letter.from.agent)} →
    {@render party(to?.name ?? letter.to.name, letter.to.agent)}
    <span class="letter-priority" data-priority={letter.priority ?? "normal"}>{ws.words.letterPriority[letter.priority ?? "normal"]}</span>
    <span class="state">{ws.words.letter[letter.state]}</span>
    {#if letter.state === "unread"}<span>{ws.words.letterOpportunity[letter.arrives ?? "unknown"]}</span>{/if}
    {#if parent}
      <button class="letter-parent" onclick={showParent}>{ws.words.replyToLetter(parent.id)}</button>
    {:else if letter.answers !== undefined}
      <span>{ws.words.letterParentUnavailable}</span>
    {/if}
  </div>
  <Folded {id} words={ws.words} text={letter.text} actions={from || to ? go : undefined}
    bind:open={() => ws.letters.isExpanded(letter.id, surface), open => ws.letters.expand(letter.id, open, surface)}/>
</article>
