<script lang="ts">
  import { onMount } from "svelte";
  import type { Workspace } from "../lib/workspace.svelte";

  let { ws, url, stored, close }: { ws: Workspace; url: string; stored: boolean; close: () => void } = $props();
  let dialog: HTMLDialogElement;
  let input: HTMLInputElement;
  let error = $state("");
  let working = $state(false);

  onMount(() => dialog.showModal());

  function dismiss() {
    input.value = "";
    dialog.close();
    close();
  }

  async function save(key: string | null) {
    if (working) return;
    working = true;
    try {
      await ws.saveAiKey(url, key);
      if (dialog?.open) dismiss();
    } catch (e) {
      error = e instanceof Error ? e.message : String(e);
    } finally { working = false; }
  }
</script>

<dialog bind:this={dialog} aria-labelledby="ai-key-title" oncancel={dismiss}>
  <form onsubmit={event => { event.preventDefault(); void save(input.value); }}>
    <h2 id="ai-key-title">{ws.words.aiKey}</h2>
    <fieldset disabled={working}>
      <p>{ws.words.endpoint} <bdi>{url}</bdi></p>
      <label>{ws.words.key}<input type="password" autocomplete="off" bind:this={input} required/></label>
    </fieldset>
    {#if error}<p class="problem" role="alert">{error}</p>{/if}
    <div class="buttons">
      {#if stored}<button type="button" disabled={working} onclick={() => save(null)}>{ws.words.delete}</button>{/if}
      <button type="button" onclick={dismiss}>{ws.words.cancel}</button>
      <button class="primary" disabled={working}>{ws.words.save}</button>
    </div>
  </form>
</dialog>
