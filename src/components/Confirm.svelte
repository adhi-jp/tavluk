<script lang="ts">
  import { onMount } from "svelte";
  import type { Workspace } from "../lib/workspace.svelte";

  let { ws }: { ws: Workspace } = $props();
  let dialog: HTMLDialogElement;
  onMount(() => dialog.showModal());

  function cancel() {
    dialog.close();
    ws.confirm = undefined;
    ws.focusAfterCancel();
  }
</script>

<dialog bind:this={dialog} aria-labelledby="confirm-text" oncancel={cancel}>
  <p id="confirm-text">{ws.confirm?.message}</p>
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
