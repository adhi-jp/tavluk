<script lang="ts">
  import { onMount } from "svelte";
  import type { Tab } from "../lib/sessions.svelte";
  import type { Display } from "../lib/terminal";
  let { tab, visible }: { tab: Tab; visible: boolean } = $props();
  let host: HTMLDivElement;
  let screen = $state.raw<Display>();

  onMount(() => {
    const display = tab.mount(host);
    screen = display;
    return () => display.dispose();
  });

  $effect(() => {
    screen?.show(visible);
  });
</script>

<section class:hidden={!visible} inert={!visible} aria-label="端末画面">
  <div class="host" bind:this={host}></div>
  {#if tab.error}
    <p role="alert">{tab.error}</p>
  {/if}
</section>
