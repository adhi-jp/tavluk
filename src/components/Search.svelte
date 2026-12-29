<script lang="ts">
  import { tick } from "svelte";
  import { excerpt } from "../lib/search";
  import type { Result, Scope } from "../lib/search.svelte";
  import type { Workspace } from "../lib/workspace.svelte";
  import Icon from "./Icon.svelte";

  let { ws }: { ws: Workspace } = $props();
  const words = $derived(ws.words);
  const search = $derived(ws.search);
  const switches = $derived([
    { option: "matchCase", text: "Aa" }, { option: "wholeWord", text: "ab" }, { option: "regex", text: ".*" },
  ] as const);
  const notes = $derived.by(() => {
    const { outcome, found } = search;
    const list: string[] = [];
    if (search.lineGone) list.push(words.lineGone);
    if (search.busy) return [...list, words.searching];
    if (outcome === "found") {
      const lines = found.reduce((sum, { total }) => sum + total, 0);
      list.push(lines ? words.foundLines(lines, found.length) : words.nothingFound);
    } else if (typeof outcome === "object") list.push(words.wrongPattern(outcome.wrongPattern));
    else if (outcome) list.push(words[outcome]);
    if (search.fullScreen) list.push(words.fullScreenNote);
    return list;
  });
  let input: HTMLInputElement;
  let list: HTMLDivElement;

  $effect(() => {
    if (search.current) list.querySelector('[aria-current="true"]')?.scrollIntoView({ block: "nearest" });
  });

  $effect.pre(() => {
    void search.found;
    void search.busy;
    if (!list) return;
    // New results can take away the line that has the focus. The keys must not get lost with it.
    if (list.contains(document.activeElement)) void tick().then(() => {
      if (document.activeElement === document.body) input.focus();
    });
    else list.scrollTop = 0;
  });

  // Svelte blocks for every part of 2,000 lines kept the page busy for more than 100 ms.
  function line(node: HTMLElement, result: Result) {
    const update = ({ lines, index, ranges }: Result) => node.replaceChildren(
      ...excerpt(lines[index]!, ranges).map(({ text, match }) => {
        if (!match) return text;
        const mark = document.createElement("mark");
        mark.textContent = text;
        return mark;
      }));
    update(result);
    return { update };
  }

  const composing = (e: KeyboardEvent) => e.isComposing || e.keyCode === 229;
  const lines = () => [...list.querySelectorAll<HTMLElement>(".result")];

  async function queryKey(e: KeyboardEvent) {
    if (composing(e) || (e.key !== "Enter" && e.key !== "ArrowDown")) return;
    e.preventDefault();
    if (e.key === "Enter") void search.step(e.shiftKey ? -1 : 1);
    else {
      if (search.busy) {
        if (!await search.waitForResults()) return;
        // An earlier Enter may have selected a line from the same results.
        await tick();
        if (search.busy || document.activeElement !== input) return;
      }
      (list.querySelector<HTMLElement>('[aria-current="true"]') ?? list.querySelector<HTMLElement>(".result"))?.focus();
    }
  }

  function listKey(e: KeyboardEvent) {
    if (composing(e) || !["ArrowUp", "ArrowDown", "Home", "End"].includes(e.key)) return;
    e.preventDefault();
    const all = lines();
    const at = all.indexOf(document.activeElement as HTMLElement);
    if (e.key === "ArrowUp" && at <= 0) input.focus();
    else all[e.key === "Home" ? 0 : e.key === "End" ? all.length - 1 : at + (e.key === "ArrowUp" ? -1 : 1)]?.focus();
  }
</script>

<div class="search">
  <input id="search-text" type="text" autocomplete="off" spellcheck="false" bind:this={input}
    placeholder={words.searchText} aria-label={words.searchText} value={search.query}
    oninput={e => search.set({ query: e.currentTarget.value })} onkeydown={queryKey}/>
  <div class="switches">
    {#each switches as { option, text } (option)}
      {@const name = option === "regex" ? words.regularExpression : words[option]}
      <button aria-pressed={search[option]} aria-label={name} title={name}
        onclick={() => search.set({ [option]: !search[option] })}>{text}</button>
    {/each}
  </div>
  <div class="scope">
    <select id="search-scope" aria-label={words.searchScope} title={words.searchScope} value={search.scope}
      onchange={e => search.set({ scope: e.currentTarget.value as Scope })}>
      <option value="all">{words.allTabs}</option>
      <option value="tab">{words.thisTab}</option>
      {#each ws.layout.groups as group (group.id)}
        <option value={"group:" + group.id}>{words.inGroup(group.name)}</option>
      {/each}
    </select>
    <button title={words.searchAgain} aria-label={words.searchAgain} onclick={() => search.again()}><Icon name="refresh"/></button>
  </div>
</div>
<div class="search-notes" role="status">
  {#each notes as note (note)}<p>{note}</p>{/each}
</div>
<!-- svelte-ignore a11y_no_static_element_interactions -->
<div class="results" hidden={search.busy} aria-busy={search.busy} bind:this={list} onkeydown={listKey}>
  <!-- No keys: the lines of the next search take over the elements of these. -->
  {#each search.found as { entry, total, results }}
    <h3><span class="name" title={entry.name}>{entry.name}</span> <span class="count">{total.toLocaleString(ws.locale)}</span></h3>
    {#if total > results.length}<p>{words.newestLines(results.length, total)}</p>{/if}
    {#each results as result}
      <!-- svelte-ignore a11y_consider_explicit_label -->
      <button class="result" aria-current={search.current === result ? "true" : undefined} onclick={() => search.jump(result)}>
        <span use:line={result}></span>
      </button>
    {/each}
  {/each}
</div>
