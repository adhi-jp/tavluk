<script lang="ts">
  import CustomIcon from "./CustomIcon.svelte";
  import { tick } from "svelte";
  import type { Shell } from "../lib/ipc";
  import { shellName } from "../lib/model";
  import { keepFocus } from "../lib/rows";
  import type { ProfileField, Row, SettingsForm } from "../lib/settings-form.svelte";
  import type { Workspace } from "../lib/workspace.svelte";
  import Hint, { described } from "./Hint.svelte";
  import ShellOptions from "./ShellOptions.svelte";

  let { ws, form }: { ws: Workspace; form: SettingsForm } = $props();
  let list: HTMLUListElement;
  const summary = ({ command, shell, directory }: Row) =>
    [command, shell && (shell === "wsl" ? ws.words.wslDefault : shellName(shell as Shell)), directory].filter(Boolean).join(" · ");

  async function add() {
    form.addProfile();
    await tick();
    list.querySelector<HTMLInputElement>("li:last-child input")?.focus();
  }
</script>

{#snippet field(row: Row, name: ProfileField, label: string, placeholder?: string)}
  {@const id = `profiles.${row.id}.${name}`}
  <div class="field">
    <label for={id}>{label}</label>
    <input {id} value={row[name]} {placeholder} readonly={name === "name" && !!row.builtIn} spellcheck="false" autocomplete="off"
      {...described(id, undefined, form.wrong[id])} oninput={e => form.setProfile(row, name, e.currentTarget.value)}/>
    <Hint {id} problem={form.wrong[id]}/>
  </div>
{/snippet}

<ul class="profiles" bind:this={list}>
  {#each form.profiles as row (row.id)}
    {@const open = form.editing === row.id}
    {@const shell = `profiles.${row.id}.shell`}
    <li aria-label={row.name || undefined}>
      <div class="profile">
        <span class="name" title={row.name}><CustomIcon value={row.icon}/>{row.name}</span>
        {#if !form.isOwn(row)}<span class="built-in">{ws.words.builtIn}</span>{/if}
        <span class="tools">
          <button type="button" aria-expanded={open} onclick={() => form.editing = open ? undefined : row.id}>{ws.words.edit}</button>
          {#if !row.builtIn}
            <button type="button" disabled={!form.neighbour(row, -1)}
              onclick={e => keepFocus(e.currentTarget, () => form.moveProfile(row, -1))}>{ws.words.up}</button>
            <button type="button" disabled={!form.neighbour(row, 1)}
              onclick={e => keepFocus(e.currentTarget, () => form.moveProfile(row, 1))}>{ws.words.down}</button>
            <button type="button" onclick={e => keepFocus(e.currentTarget, () => form.removeProfile(row))}>{ws.words.delete}</button>
          {:else if form.isOwn(row)}
            <button type="button" onclick={e => keepFocus(e.currentTarget, () => form.restoreProfile(row))}>{ws.words.restoreDefault}</button>
          {/if}
        </span>
        <span class="summary" title={summary(row)}>{summary(row)}</span>
      </div>
      {#if open}
        <div class="editor">
          {@render field(row, "name", ws.words.name)}
          <div><button type="button" onclick={() => ws.iconEditor = {
            value: row.icon, apply: icon => form.setProfile(row, "icon", icon ?? ""),
          }}><CustomIcon value={row.icon}/>{ws.words.changeIcon}</button></div>
          {@render field(row, "command", ws.words.startupCommand, ws.words.noCommand)}
          <div class="field">
            <label for={shell}>{ws.words.state.shell}</label>
            <select id={shell} value={row.shell} {...described(shell, ws.words.noShellNote, form.wrong[shell])}
              onchange={e => form.setProfile(row, "shell", e.currentTarget.value)}>
              <option value="">{ws.words.noShell}</option>
              <ShellOptions {ws} shell={row.shell as Shell | ""}/>
            </select>
            <Hint id={shell} note={ws.words.noShellNote} problem={form.wrong[shell]}/>
          </div>
          {@render field(row, "directory", ws.words.startDirectory, ws.words.noDirectory)}
        </div>
      {/if}
    </li>
  {/each}
</ul>
<div><button type="button" onclick={add}>{ws.words.add}</button></div>
