<script lang="ts">
  import { iconSize, readIcon } from "../lib/custom-icon";

  let { value, size = 16 }: { value?: string; size?: number } = $props();
  const art = $derived(readIcon(value));

  // A CSS percentage would follow the glyph's advance width instead of the 1em box.
  const shift = (percent: number) => percent / 100 + "em";
</script>

{#if art}
  <span class="custom-icon" aria-hidden="true" style:font-size={size + "px"}>
    {#if "pixels" in art}
      {@const pixels = art.pixels}
      <canvas width={iconSize} height={iconSize}
        {@attach node => node.getContext("2d")?.putImageData(new ImageData(pixels, iconSize), 0, 0)}></canvas>
    {:else}
      {@const adjust = art.adjustment}
      <bdi style:font-family={art.font ? JSON.stringify(art.font) : undefined}
        style:translate={adjust ? `${shift(adjust.x)} ${shift(adjust.y)}` : undefined}
        style:scale={adjust ? adjust.scale / 100 : undefined}>{art.symbol}</bdi>
    {/if}
  </span>
{/if}

<style>
  .custom-icon {
    display: inline-grid;
    place-items: center;
    width: 1em;
    height: 1em;
    vertical-align: middle;
    margin-inline-end: 0.32em;
    overflow: hidden;
    line-height: 1;
    font-weight: normal;
    pointer-events: none;
  }
  canvas { width: 100%; height: 100%; }
</style>
