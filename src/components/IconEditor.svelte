<script lang="ts">
  import { onMount, untrack } from "svelte";
  import {
    defaultGlyphAdjustment, glyphIcon, importIcon, maxGlyphOffset, minGlyphScale, readIcon, validIconFont,
  } from "../lib/custom-icon";
  import { ipc } from "../lib/ipc";
  import type { InstalledFont } from "../lib/settings";
  import type { Workspace } from "../lib/workspace.svelte";
  import CustomIcon from "./CustomIcon.svelte";
  import Icon from "./Icon.svelte";

  let { ws, request }: { ws: Workspace; request: NonNullable<Workspace["iconEditor"]> } = $props();
  const words = $derived(ws.words);
  const initial = untrack(() => readIcon(request.value));
  const glyph = initial && "symbol" in initial ? initial : undefined;
  let dialog: HTMLDialogElement;
  let file = $state<HTMLInputElement>();
  let fonts = $state.raw<InstalledFont[]>([]);
  let mode = $state<"image" | "glyph" | "none">(glyph ? "glyph" : initial ? "image" : "none");
  let image = $state(initial && "pixels" in initial ? untrack(() => request.value) : undefined);
  let symbol = $state(glyph?.symbol ?? "");
  let family = $state(glyph?.font ?? "");
  let adjustment = $state({ ...(glyph?.adjustment ?? defaultGlyphAdjustment) });
  let loading = $state(false);
  let failed = $state(false);
  const badFont = $derived(!validIconFont(family.trim()));
  const value = $derived(mode === "image" ? image : mode === "glyph" ? glyphIcon(symbol, family, adjustment) : undefined);

  onMount(() => {
    dialog.showModal();
    void ipc.installedFonts().then(list => fonts = list).catch(() => {});
  });

  async function choose() {
    const source = file?.files?.[0];
    if (!source || !file) return;
    file.value = "";
    loading = true;
    failed = false;
    try {
      image = await importIcon(source);
      mode = "image";
    } catch {
      failed = true;
    } finally {
      loading = false;
    }
  }

  function apply(e: SubmitEvent) {
    e.preventDefault();
    if (loading || failed || (mode !== "none" && !value)) return;
    request.apply(value);
    dialog.close();
  }
</script>

<dialog class="icon-editor" bind:this={dialog} aria-labelledby="icon-title" onclose={() => {
  ws.iconEditor = undefined;
  ws.focusAfterCancel();
}}>
  <form onsubmit={apply}>
    <h2 id="icon-title">{words.changeIcon}</h2>
    <fieldset disabled={loading}>
      <div class="choices">
        <div class="preview">
          {#if value}<CustomIcon {value} size={32}/>{:else}<Icon name="image" size={24}/>{/if}
        </div>
        <div class="modes">
          <button type="button" aria-pressed={mode === "image"} onclick={() => { failed = false; mode = "image"; }}>{words.image}</button>
          <button type="button" aria-pressed={mode === "glyph"} onclick={() => { failed = false; mode = "glyph"; }}>{words.iconGlyph}</button>
          <button type="button" aria-pressed={mode === "none"} onclick={() => { failed = false; mode = "none"; }}>{words.noIcon}</button>
        </div>
      </div>
      {#if mode === "image"}
        <input type="file" hidden bind:this={file} accept="image/*,.svg,.ico" onchange={choose}/>
        <button class="choose" type="button" onclick={() => file?.click()}>{words.pickFile}</button>
        <p class="note">{words.iconImageHint}</p>
        {#if failed}<p class="problem" role="alert">{words.iconImageError}</p>{/if}
      {:else if mode === "glyph"}
        <label>{words.iconSymbol}
          <input bind:value={symbol} placeholder="U+EC82" spellcheck="false" autocomplete="off" aria-invalid={!!symbol && !badFont && !value}/>
        </label>
        <label>{words.iconFamily}
          <input list="icon-fonts" bind:value={family} autocomplete="off" spellcheck="false" aria-invalid={badFont}/>
        </label>
        <datalist id="icon-fonts">
          {#each fonts as font (font.name)}<option value={font.name}>{font.local ?? font.name}</option>{/each}
        </datalist>
        {#if badFont}<p class="problem" role="alert">{words.iconFontError}</p>
        {:else if symbol && !value}<p class="problem" role="alert">{words.iconGlyphError}</p>{/if}
        <div class="position">
          <label>{words.iconHorizontal}
            <input type="range" min={-maxGlyphOffset} max={maxGlyphOffset}
              bind:value={adjustment.x} aria-valuetext={adjustment.x + "%"}/>
            <span aria-hidden="true">{adjustment.x}%</span>
          </label>
          <label>{words.iconVertical}
            <input type="range" min={-maxGlyphOffset} max={maxGlyphOffset}
              bind:value={adjustment.y} aria-valuetext={adjustment.y + "%"}/>
            <span aria-hidden="true">{adjustment.y}%</span>
          </label>
          <label>{words.iconScale}
            <input type="range" min={minGlyphScale} max="100"
              bind:value={adjustment.scale} aria-valuetext={adjustment.scale + "%"}/>
            <span aria-hidden="true">{adjustment.scale}%</span>
          </label>
          <button type="button" onclick={() => adjustment = { ...defaultGlyphAdjustment }}>{words.resetIconAdjustment}</button>
        </div>
      {/if}
    </fieldset>
    <div class="buttons">
      <button type="button" onclick={() => dialog.close()}>{words.cancel}</button>
      <button class="primary" type="submit" disabled={loading || failed || (mode !== "none" && !value)}>{words.applyIcon}</button>
    </div>
  </form>
</dialog>

<style>
  h2 { margin-bottom: 16px; }
  .choices, .modes { display: flex; align-items: center; gap: 6px; flex-wrap: wrap; }
  .preview {
    display: grid;
    place-items: center;
    width: 52px;
    height: 52px;
    margin-right: 6px;
    border: 1px solid var(--line);
    border-radius: 8px;
    background: var(--background);
    color: var(--secondary);
  }
  .preview :global(.custom-icon) { margin: 0; color: var(--text); }
  .modes button, .choose { padding: 6px 10px; border: 1px solid var(--line); }
  [aria-pressed="true"] { border-color: var(--working); background: var(--raised); color: var(--working); }
  .note { white-space: normal; grid-column: auto; }
  .position { display: grid; grid-template-columns: auto minmax(0, 1fr) 4ch; gap: 6px 12px; }
  .position label { grid-column: 1 / -1; grid-template-columns: subgrid; align-items: center; }
  .position input { margin: 0; padding: 0; accent-color: var(--working); }
  .position span { text-align: right; font-variant-numeric: tabular-nums; }
  .position button { grid-column: 1 / -1; justify-self: end; color: var(--secondary); }
</style>
