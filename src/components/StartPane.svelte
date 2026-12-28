<script lang="ts">
  import { enterKey } from "../lib/keys";
  import type { Workspace } from "../lib/workspace.svelte";
  import { shellName, type Entry } from "../lib/model";
  import Icon from "./Icon.svelte";
  let { ws, entry }: { ws: Workspace; entry: Entry } = $props();
</script>

<div class="start">
  <h2><Icon name="terminal" size={20}/>{entry.name}</h2>
  <dl>
    <dt>{ws.words.state.shell}</dt><dd>{shellName(entry.shell)}</dd>
    <dt>{ws.words.startDirectory}</dt><dd>{entry.directory}</dd>
    {#if entry.command}<dt>{ws.words.command}</dt><dd><code>{entry.command}</code></dd>{/if}
  </dl>
  <button id="start" class="primary" onclick={() => ws.start(entry)}>
    <Icon name="start" size={14}/>{ws.words.start} <kbd>{enterKey}</kbd>
  </button>
</div>
