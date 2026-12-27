<script lang="ts">
  import { onMount } from "svelte";
  import type { Workspace } from "../lib/workspace.svelte";

  let { ws }: { ws: Workspace } = $props();
  let dialog: HTMLDialogElement;
  onMount(() => dialog.showModal());

  function cancel() {
    const refuse = ws.confirm?.cancel;
    dialog.close();
    ws.confirm = undefined;
    refuse?.();
    ws.focusAfterCancel();
  }
</script>

<dialog bind:this={dialog} aria-labelledby="confirm-text" aria-describedby="confirm-note" oncancel={cancel}>
  <p id="confirm-text">{ws.confirm?.message}</p>
  {#if ws.confirm?.detail}<pre>{ws.confirm.detail}</pre>{/if}
  {#if ws.confirm?.place}
    <div id="confirm-note">
      <p class="place"><bdi>{ws.confirm.place}</bdi></p>
      <p>{ws.confirm.note}</p>
    </div>
  {/if}
  <div class="buttons">
    <button onclick={cancel}>{ws.words.cancel}</button>
    <button class="primary" onclick={() => {
      const action = ws.confirm?.accept;
      dialog.close();
      ws.confirm = undefined;
      action?.();
    }}>{ws.confirm?.action}</button>
  </div>
</dialog>
