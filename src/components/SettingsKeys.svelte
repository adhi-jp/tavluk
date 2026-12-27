<script lang="ts">
  import { tick } from "svelte";
  import { actions, inSidebar, inTerminal, type Action } from "../lib/keys";
  import type { Messages } from "../lib/language";
  import { actionName, type SettingsForm } from "../lib/settings-form.svelte";
  import Icon from "./Icon.svelte";

  let { form, words }: { form: SettingsForm; words: Messages } = $props();
  const groups = $derived([
    { name: words.keyScopes.everywhere, actions: actions.filter(action => !inTerminal(action) && !inSidebar(action)) },
    { name: words.keyScopes.terminal, actions: actions.filter(inTerminal) },
    { name: words.keyScopes.sidebar, actions: actions.filter(inSidebar), note: words.sidebarKeysNote },
  ]);

  // The button that was pressed goes away.
  async function change(e: MouseEvent, action: Action, names: string[] | null) {
    const row = (e.currentTarget as HTMLElement).closest("li")!;
    form.setKeys(action, names);
    await tick();
    row.querySelector<HTMLButtonElement>(".add")?.focus();
  }
</script>

<p class="hint">{words.keysNote}</p>
{#each groups as group (group.name)}
  <h3>{group.name}</h3>
  {#if group.note}<p class="hint">{group.note}</p>{/if}
  <ul class="keys">
    {#each group.actions as action (action)}
      {@const { names, isSet, doubles, taken } = form.keysOf(action)}
      {@const recording = form.recording === action}
      {@const problem = form.wrong["keys." + action] ?? (recording && form.unusable ? words.unusableKey : "")}
      <li aria-label={actionName(words, action)} class:wrong={!!doubles.length || !!form.wrong["keys." + action]}>
        <span class="action">{actionName(words, action)}</span>
        <span class="keycaps">
          {#each names as name (name)}
            <span class="keycap"><kbd id={`keys.${action}.${name}`}>{name}</kbd><button type="button" aria-label={words.delete} title={words.delete}
              aria-describedby={`keys.${action}.${name}`} onclick={e => change(e, action, names.filter(other => other !== name))}><Icon name="close" size={13}/></button></span>
          {/each}
        </span>
        <span class="tools">
          <button type="button" class="add" class:recording aria-describedby={`keys.${action}-problem`} onclick={() => form.record(action)}
            onblur={() => { if (form.recording === action) form.recording = undefined; }}>{recording ? words.pressKey : words.addKey}</button>
          {#if isSet}<button type="button" onclick={e => change(e, action, null)}>{words.restoreDefault}</button>{/if}
        </span>
        <div id={`keys.${action}-problem`}>
          {#each doubles as double (double)}<p class="problem">{double}</p>{/each}
          {#each taken as used (used)}<p class="hint">{used}</p>{/each}
          {#if problem}<p class="problem" role="alert">{problem}</p>{/if}
        </div>
      </li>
    {/each}
  </ul>
{/each}
