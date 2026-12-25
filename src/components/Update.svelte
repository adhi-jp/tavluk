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
        {update.important ? ws.words.importantUpdate(update.version) : ws.words.availableUpdate(update.version)}
      </strong>
      {#if update.important && update.notes}
        <!-- svelte-ignore a11y_no_noninteractive_tabindex (Long notes need keyboard scrolling.) -->
        <p class="update-notes" tabindex="0">{update.notes}</p>
      {/if}
      <p class="update-status">{update.problem ? ws.words.updateProblem(update.problem) : ws.words.updateOnRestart}</p>
      <button onclick={() => ws.restartToUpdate()}>{ws.words.restartToUpdate}</button>
    </div>
  {/if}
</div>
