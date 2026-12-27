<script lang="ts">
  import type { Messages } from "../lib/language";
  import { keepFocus } from "../lib/rows";
  import { settingNames, type FontKey, type SettingsForm } from "../lib/settings-form.svelte";
  import Hint, { described } from "./Hint.svelte";
  import Icon from "./Icon.svelte";

  let { form, words, key, note }: {
    form: SettingsForm; words: Messages; key: FontKey; note: string;
  } = $props();
  let input: HTMLInputElement;
  const list = $derived(form.list(key));
  const fonts = $derived(key === "terminal.font_families"
    ? form.fonts?.toSorted((a, b) => Number(b.mono) - Number(a.mono)) : form.fonts);
  const installed = $derived(form.fonts && new Set(form.fonts.flatMap(f => [f.name, f.local ?? f.name]).map(f => f.toLowerCase())));
  const missing = (font: string) => installed && !installed.has(font.toLowerCase()) &&
    !/^(serif|sans-serif|monospace|system-ui|ui-.*|emoji|math|cursive|fantasy)$/i.test(font);

  function move(e: MouseEvent, font: string, step: number) {
    const others = list.filter(f => f !== font);
    others.splice(list.indexOf(font) + step, 0, font);
    void keepFocus(e.currentTarget as HTMLButtonElement, () => form.set(key, others));
  }
</script>

<div class="field" role="group" aria-labelledby={key} aria-describedby={key + "-note"}>
  <h3 id={key}>{settingNames(words)[key]}</h3>
  <ul>
    {#each list as font, i (font)}
      <li aria-label={font}>
        <span class="name" title={font}>{font}</span>
        {#if missing(font)}<span class="missing">{words.notInstalled}</span>{/if}
        <span class="tools">
          <button type="button" aria-label={words.up} title={words.up} disabled={!i} onclick={e => move(e, font, -1)}><Icon name="up"/></button>
          <button type="button" aria-label={words.down} title={words.down} disabled={i === list.length - 1}
            onclick={e => move(e, font, 1)}><Icon name="down"/></button>
          <button type="button" aria-label={words.delete} title={words.delete} disabled={list.length === 1}
            onclick={e => keepFocus(e.currentTarget, () => form.set(key, list.filter(f => f !== font)))}><Icon name="close"/></button>
        </span>
      </li>
    {/each}
  </ul>
  <div class="path">
    <input bind:this={input} list={key + "-list"} bind:value={form.typedFonts[key]} aria-label={words.addFont} placeholder={words.addFont} spellcheck="false" autocomplete="off"
      {...described(key, undefined, form.wrong[key])}
      onkeydown={e => {
        if (e.key !== "Enter" || e.isComposing || e.keyCode === 229) return;
        e.preventDefault();
        form.addFont(key);
      }}/>
    <datalist id={key + "-list"}>
      {#each fonts ?? [] as font (font.name)}<option value={font.name} label={font.local}></option>{/each}
    </datalist>
    <button type="button" onclick={() => form.addFont(key)}>{words.add}</button>
    {#if form.isSet(key)}
      <button type="button" onclick={() => {
        form.set(key, null);
        input.focus();
      }}>{words.restoreDefault}</button>
    {/if}
  </div>
  <Hint id={key} {note} problem={form.wrong[key]}/>
</div>
