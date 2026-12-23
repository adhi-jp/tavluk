<script lang="ts">
  import { onMount } from "svelte";
  import type { Tab } from "../lib/sessions.svelte";
  import type { Display } from "../lib/terminal";
  import type { Font } from "../lib/settings";
  let { tab, visible, font }: { tab: Tab; visible: boolean; font: Font } = $props();
  let host: HTMLDivElement;
  let screen = $state.raw<Display>();

  onMount(() => {
    const display = tab.mount(host, font);
    screen = display;
    return () => display.dispose();
  });

  $effect(() => { screen?.configure(font); });

  $effect(() => {
    screen?.show(visible);
  });
</script>

<section class:hidden={!visible} inert={!visible} aria-label="端末画面">
  <div class="host" bind:this={host}></div>
</section>
