<script lang="ts">
  import { onMount } from "svelte";
  import type { Workspace } from "../lib/workspace.svelte";

  let { ws }: { ws: Workspace } = $props();
  let dialog: HTMLDialogElement;
  let cancelButton: HTMLButtonElement;
  onMount(() => {
    dialog.showModal();
    // A scrollable preview can take the initial focus in WebView2.
    cancelButton.focus();
  });

  function cancel() {
    const refuse = ws.confirm?.cancel;
    dialog.close();
    ws.confirm = undefined;
    refuse?.();
    ws.focusAfterCancel();
  }
</script>

<dialog bind:this={dialog} aria-labelledby="confirm-text"
  aria-describedby={ws.confirm?.place || ws.confirm?.shortened ? "confirm-note" : undefined} oncancel={cancel}>
  <p id="confirm-text">{ws.confirm?.message}</p>
  {#if ws.confirm?.detail !== undefined}
    <pre>{ws.confirm.detail}</pre>
    {#if ws.confirm.shortened}<p id="confirm-note">{ws.words.pasteShortened}</p>{/if}
  {/if}
  {#if ws.confirm?.place}
    <div id="confirm-note">
      <p class="place"><bdi>{ws.confirm.place}</bdi></p>
      <p><bdi>{ws.confirm.environment}</bdi></p>
      <p>{ws.confirm.note}</p>
    </div>
  {/if}
  <div class="buttons">
    <button bind:this={cancelButton} onclick={cancel}>{ws.words.cancel}</button>
    <button class="primary" onclick={() => {
      const action = ws.confirm?.accept;
      dialog.close();
      ws.confirm = undefined;
      action?.();
    }}>{ws.confirm?.action}</button>
  </div>
</dialog>
