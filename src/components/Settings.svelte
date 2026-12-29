<script lang="ts">
  import { onMount, tick, untrack } from "svelte";
  import { ipc } from "../lib/ipc";
  import { sections, SettingsForm } from "../lib/settings-form.svelte";
  import type { Workspace } from "../lib/workspace.svelte";
  import Icon from "./Icon.svelte";
  import SettingsFields from "./SettingsFields.svelte";

  let { ws, request }: { ws: Workspace; request: NonNullable<Workspace["configuring"]> } = $props();
  let dialog: HTMLDialogElement;
  const form = untrack(() => new SettingsForm(ws, request.section, close));
  untrack(() => { request.unsaved = () => form.unsaved; });
  const words = $derived(ws.words);
  // Where the focus was before a question or a save took it away.
  let before: HTMLElement | undefined;

  onMount(() => {
    dialog.showModal();
    dialog.querySelector<HTMLElement>('nav [aria-current="true"]')?.focus();
    void ws.loadDistributions();
    void form.readFonts();
    void form.read().then(async () => {
      await tick();
      if (request.field) document.getElementById("ai-key")?.focus();
    });
  });

  function close() {
    if (!dialog?.open) return;
    dialog.close();
    ws.configuring = undefined;
    // Closing gives the focus back to the button that opened the dialog, if it is still there.
    if (!document.activeElement || document.activeElement === document.body) ws.focusAfterCancel();
  }

  $effect.pre(() => {
    if (form.question || form.saving) before ??= document.activeElement as HTMLElement;
  });
  $effect(() => {
    if (form.question || form.saving || !before) return;
    (before.isConnected ? before : dialog.querySelector<HTMLElement>(".buttons .primary"))?.focus();
    before = undefined;
  });

  async function save(confirmed = false) {
    await form.save(confirmed);
    await tick();
    if (dialog?.open && !form.question) {
      dialog.querySelector<HTMLElement>('.fields [aria-invalid="true"], .fields .wrong button')?.focus();
    }
  }
</script>

<svelte:window onkeydowncapture={form.keydown} onfocus={() => { if (form.error) void form.read(); }}/>

<dialog class="settings" bind:this={dialog} aria-labelledby="settings-title" oncancel={e => e.preventDefault()}>
  <form novalidate onsubmit={e => {
    e.preventDefault();
    void save();
  }}>
    <h2 id="settings-title"><Icon name="settings" size={18}/>{words.settings}</h2>
    <div class="panes" inert={!!form.question}>
      <nav aria-label={words.settings}>
        {#each sections as section (section)}
          <button type="button" aria-current={form.section === section ? "true" : undefined}
            onclick={() => form.section = section}>{words.settingSections[section]}</button>
        {/each}
      </nav>
      {#key form.section}
        <div class="fields" role="group" aria-label={words.settingSections[form.section]}>
          {#if form.error}<p class="problem" role="alert">{form.error}</p>{/if}
          <SettingsFields {ws} {form}/>
        </div>
      {/key}
    </div>
    {#if form.message}<p class="problem message" role="alert">{form.message}</p>{/if}
    {#if form.question}
      {@const discard = form.question === "discard"}
      <div class="buttons">
        <p id="settings-question">{discard ? words.confirmDiscard
          : (form.question === "keyTarget" ? words.confirmKeyTarget : words.confirmTypedKey)(form.address ?? "")}</p>
        <button type="button" aria-describedby="settings-question" onclick={() => form.question = undefined}
          {@attach node => node.focus()}>{words.back}</button>
        <button type="button" class="primary" onclick={() => { if (discard) close(); else void save(true); }}>{discard ? words.discard : words.save}</button>
      </div>
    {:else}
      <div class="buttons">
        <button type="button" class="file" onclick={() => ipc.edit().catch(e => form.message = String(e))}>{words.openSettingsFile}</button>
        <button type="button" disabled={form.saving} onclick={() => form.dismiss()}>{words.cancel}</button>
        <button type="submit" class="primary" disabled={form.saving}>{words.save}</button>
      </div>
    {/if}
  </form>
</dialog>
