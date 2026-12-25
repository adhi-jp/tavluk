<script lang="ts">
  import { onMount } from "svelte";
  import type { Tab } from "../lib/sessions.svelte";
  import type { Display } from "../lib/terminal";
  import type { Font } from "../lib/settings";
  let { tab, visible, font, collapsed }: { tab: Tab; visible: boolean; font: Font; collapsed: boolean } = $props();
  let host: HTMLDivElement;
  let screen = $state.raw<Display>();

  onMount(() => {
    const display = tab.mount(host, font);
    screen = display;
    return () => display.dispose();
  });

  $effect(() => { screen?.configure(font); });
  $effect(() => { tab.git.show(visible, collapsed); });

  $effect(() => {
    screen?.show(visible);
  });
</script>

<section class:hidden={!visible} inert={!visible} aria-label={tab.words.terminalScreen}>
  <div class="host" bind:this={host}></div>
</section>
