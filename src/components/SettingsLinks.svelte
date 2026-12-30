<script lang="ts">
  import { tick } from "svelte";
  import type { Messages } from "../lib/language";
  import { linkKinds } from "../lib/settings";
  import { extensionAction, maxExtensions, type SettingsForm } from "../lib/settings-form.svelte";
  import Hint, { described } from "./Hint.svelte";

  let { form, words }: { form: SettingsForm; words: Messages } = $props();

  async function addExtension() {
    const index = form.extensions.length;
    form.setExtension(index, ["", "tavluk"]);
    await tick();
    document.getElementById(`links.extensions.${index}`)?.focus();
  }
</script>

{#snippet action(id: string, name: string, value: string | string[], set: (next: string | string[]) => void)}
  {@const problem = form.wrong[id]}
  {@const command = Array.isArray(value) ? value : undefined}
  <select {id} aria-label={name} value={command ? "command" : value}
    {...described(id, undefined, command ? undefined : problem)}
    onchange={e => set(e.currentTarget.value === "command" ? [""] : e.currentTarget.value)}>
    {#if id !== "links.web"}<option value="tavluk">{words.linkActions.tavluk}</option>{/if}
    {#if id !== "links.commit"}<option value="windows">{words.linkActions.windows}</option>{/if}
    <option value="command">{words.linkActions.command}</option>
    <option value="none">{words.linkActions.none}</option>
  </select>
  {#if command}
    <div class="field command">
      <label>{words.linkProgram}
        <input spellcheck="false" autocomplete="off" placeholder={words.linkProgramExample} value={command[0]}
          {...described(id, words.linkCommandNote, problem)}
          oninput={e => set([e.currentTarget.value, ...command.slice(1)])}/>
      </label>
      <label>{words.linkArguments}
        <textarea spellcheck="false" autocomplete="off" rows="2" value={command.slice(1).join("\n")}
          oninput={e => set([command[0]!, ...(e.currentTarget.value ? e.currentTarget.value.split("\n") : [])])}></textarea>
      </label>
      <Hint {id} note={words.linkCommandNote} {problem}/>
    </div>
  {:else if problem}
    <div class="command"><Hint {id} {problem}/></div>
  {/if}
{/snippet}

<p class="hint">{words.linkActionNote}</p>
<div class="types">
  {#each linkKinds as kind (kind)}
    {@const key = `links.${kind}` as const}
    {@const name = words.settingNames[key]}
    <div class="rule">
      <label for={key}>{name}</label>
      {@render action(key, name, form.value(key) as string | string[], next => form.set(key, next))}
    </div>
  {/each}
</div>

<h3>{words.settingNames["links.extensions"]}</h3>
<p class="hint">{words.linkExtensionNote}</p>
{#each form.extensions as row, index (index)}
  {@const id = `links.extensions.${index}`}
  {@const name = row[0]!}
  <div class="rule extension" role="group" aria-label={name || words.linkExtension}>
    <input {id} aria-label={words.linkExtension} spellcheck="false" autocomplete="off"
      placeholder={words.linkExtension} value={name} {...described(id, undefined, form.wrong[id])}
      oninput={e => form.setExtension(index, [e.currentTarget.value, ...row.slice(1)])}/>
    {@render action(id + ".action", words.linkOpenWith, extensionAction(row),
      next => form.setExtension(index, [name, ...(Array.isArray(next) ? next : [next])]))}
    <button type="button" onclick={() => form.setExtension(index)}>{words.delete}</button>
    {#if form.wrong[id]}<div class="command"><Hint {id} problem={form.wrong[id]}/></div>{/if}
  </div>
{/each}
{#if form.form?.invalid.includes("links.extensions")}
  <p class="problem" role="alert">{words.linkExtensionUnreadable}</p>
  {#if form.changed("links.extensions")}
    <button type="button" class="add" onclick={() => form.discardExtensions()}>{words.linkDiscardExtensions}</button>
  {/if}
{:else}
  <button type="button" class="add" disabled={form.extensions.length >= maxExtensions}
    {...described("links.extensions", undefined, form.wrong["links.extensions"])} onclick={addExtension}>{words.linkAddExtension}</button>
  <Hint id="links.extensions" note={form.extensions.length >= maxExtensions ? words.linkExtensionLimit : undefined}
    problem={form.wrong["links.extensions"]}/>
{/if}

<style>
  .types { display: grid; gap: 8px; }
  .rule { display: grid; grid-template-columns: minmax(0, 2fr) minmax(0, 3fr); align-items: center; gap: 8px; }
  .extension { grid-template-columns: minmax(0, 2fr) minmax(0, 3fr) auto; }
  .extension button { grid-area: 1 / 3; }
  .command { grid-column: 1 / -1; }
  .add { justify-self: start; }
  textarea {
    color: inherit; font: inherit; background: var(--background); border: 1px solid var(--line);
    border-radius: 5px; padding: 6px 9px; min-width: 0; resize: vertical;
  }
</style>
