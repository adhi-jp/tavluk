<script lang="ts">
  import type { Workspace } from "../lib/workspace.svelte";
  import Icon from "./Icon.svelte";

  let { ws }: { ws: Workspace } = $props();
  const update = $derived(ws.update);
</script>

<div aria-live="polite">
  {#if update}
    <div class="update" class:important={update.important}>
      <strong>
        <Icon name="update"/>
        {update.important ? "重要な更新 " + update.version : update.version + " に更新できます"}
      </strong>
      {#if update.important && update.notes}
        <!-- svelte-ignore a11y_no_noninteractive_tabindex (Long notes need keyboard scrolling.) -->
        <p class="update-notes" tabindex="0">{update.notes}</p>
      {/if}
      <p class="update-status">{update.problem ?? "次の起動時に適用します"}</p>
      <button onclick={() => ws.restartToUpdate()}>再起動して更新</button>
    </div>
  {/if}
</div>
