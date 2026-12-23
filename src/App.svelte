<script lang="ts">
  import { onMount } from "svelte";
  import { Sessions } from "./lib/sessions.svelte";
  import TabStrip from "./components/TabStrip.svelte";
  import TerminalView from "./components/TerminalView.svelte";

  const sessions = new Sessions();
  onMount(() => {
    if (import.meta.env.MODE === "e2e") {
      void import("./lib/e2e").then(({ expose }) => expose(sessions));
    }
    void sessions.attach();
    return () => sessions.stop();
  });
</script>

<TabStrip {sessions} />
<main>
  {#each sessions.tabs as tab (tab.key.id)}
    <TerminalView {tab} visible={sessions.active === tab} />
  {:else}
    <p class="empty">{sessions.ready ? "左のボタンから端末を開いてください" : "接続中…"}</p>
  {/each}
  {#if sessions.error || sessions.streamError}
    <p role="alert">{sessions.error || sessions.streamError}</p>
  {/if}
</main>
