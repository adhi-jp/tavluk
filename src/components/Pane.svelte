<script lang="ts">
  import type { View, Workspace } from "../lib/workspace.svelte";
  import Changes from "./Changes.svelte";
  import CommitDetail from "./CommitDetail.svelte";
  import Icon from "./Icon.svelte";
  import LettersPane from "./LettersPane.svelte";
  import Preview from "./Preview.svelte";
  import Search from "./Search.svelte";

  let { ws }: { ws: Workspace } = $props();
  const views = $derived<{ id: View; name: string }[]>([
    { id: "search", name: ws.words.search },
    { id: "git", name: ws.words.git },
    { id: "letters", name: ws.words.messages },
    ...(ws.detail ? [{ id: ws.detail.kind, name: ws.detail.kind === "commit" ? ws.words.commitView : ws.words.fileView }] : []),
    ...(ws.picture ? [{ id: "image" as const, name: ws.words.image }] : []),
  ]);
  const close = $derived(ws.view === "image" ? ws.words.closePreview
    : ws.view === "search" ? ws.words.closeSearch : ws.view === "letters" ? ws.words.closeLetters
    : ws.view === "text" ? ws.words.closeFile
    : ws.view === "commit" ? ws.words.closeCommit : ws.words.closeGit);
  const label = $derived(ws.view === "image" ? ws.words.imagePreview
    : views.find(view => view.id === ws.view)?.name);
  let viewport = $state(window.innerWidth);
  let limit = $derived(Math.max(220, Math.min(8192, viewport - Math.min(ws.layout.sidebarWidth, viewport - 400) - 180)));
  let width = $derived(Math.min(limit, ws.layout.previewWidth));
  let dragWidth = $state<number>();

  function resize(value: number) {
    return Math.round(Math.max(220, Math.min(limit, value)));
  }
</script>

<svelte:window bind:innerWidth={viewport}/>
<aside class="side" id="side" aria-label={label} tabindex="-1"
  style:width={width + "px"} inert={ws.quitting}>
  <div class="grip" role="slider" tabindex="0" aria-label={ws.words.paneWidth}
    aria-valuemin="220" aria-valuemax={limit} aria-valuenow={width}
    onpointerdown={e => {
      if (e.button) return;
      e.currentTarget.setPointerCapture(e.pointerId);
      dragWidth = width;
    }}
    onpointermove={e => {
      if (e.currentTarget.hasPointerCapture(e.pointerId)) dragWidth = resize(viewport - e.clientX);
    }}
    onpointerup={() => {
      if (dragWidth !== undefined) ws.layout.previewWidth = dragWidth;
      dragWidth = undefined;
    }}
    onlostpointercapture={() => dragWidth = undefined}
    onkeydown={e => {
      if (e.key !== "ArrowLeft" && e.key !== "ArrowRight") return;
      e.preventDefault();
      ws.layout.previewWidth = resize(width + (e.key === "ArrowLeft" ? 12 : -12));
    }}></div>
  {#if dragWidth !== undefined}
    <div class="resize-line" style:right={dragWidth + "px"}></div>
  {/if}
  <div class="views">
    <div class="view-switcher">
      {#each views as view (view.id)}
        <button aria-pressed={ws.view === view.id} onclick={() => ws.show(view.id)}>{view.name}</button>
      {/each}
    </div>
    <button title={close + " (Esc)"} aria-label={close} onclick={() => ws.closeView()}><Icon name="close"/></button>
  </div>
  {#if ws.view === "image" && ws.picture}
    {#key ws.picture.info.id}
      <Preview {ws} picture={ws.picture}/>
    {/key}
  {:else if ws.view === "search"}
    <Search {ws}/>
  {:else if ws.view === "letters"}
    <LettersPane {ws}/>
  {:else if ws.view === "commit" && ws.detail?.kind === "commit"}
    {#key ws.detail.token}
      <CommitDetail words={ws.words} token={ws.detail.token} report={ws.detail.report}/>
    {/key}
  {:else if ws.view === "text" && ws.detail?.kind === "text"}
    {#key ws.detail}
      {@const report = ws.detail.report}
      <!-- svelte-ignore a11y_no_noninteractive_tabindex (Keyboard scrolling for long files.) -->
      <section class="file-preview" aria-label={ws.words.fileView} tabindex="0">
        <h2><bdi>{ws.detail.token}</bdi></h2>
        {#if !report}
          <p role="status">{ws.words.fileLoading}</p>
        {:else if report.kind === "file"}
          <bdi>{report.root}</bdi>
          <pre>{report.text}</pre>
        {:else}
          <p role="status">{ws.words.fileProblems[report.kind]}</p>
        {/if}
      </section>
    {/key}
  {:else}
    <Changes {ws}/>
  {/if}
</aside>

<style>
  .file-preview { flex: 1; min-height: 0; overflow: auto; padding: 12px; overflow-wrap: anywhere; }
  .file-preview h2 { margin: 0 0 6px; font-size: 15px; }
  .file-preview > bdi { color: var(--secondary); }
  .file-preview pre { white-space: pre-wrap; tab-size: 4; user-select: text; }
</style>
