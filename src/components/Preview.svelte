<script lang="ts">
  import { on } from "svelte/events";
  import { ipc } from "../lib/ipc";
  import { folder } from "../lib/model";
  import { modified, type Picture } from "../lib/preview.svelte";
  import type { Workspace } from "../lib/workspace.svelte";
  import Icon from "./Icon.svelte";

  let { ws, picture }: { ws: Workspace; picture: Picture } = $props();
  let info = $derived(picture.info);
  let name = $derived(folder(picture.path));
  let areaWidth = $state(0);
  let areaHeight = $state(0);
  let zoom = $state<number>();
  let fit = $derived(Math.min(1, areaWidth / info.width, areaHeight / info.height));
  let scale = $derived(zoom ?? fit);
  let imageWidth = $derived(info.width * scale);
  let imageHeight = $derived(info.height * scale);
  let x = $state(0);
  let y = $state(0);
  let dx = $derived(constrain(x, imageWidth - areaWidth));
  let dy = $derived(constrain(y, imageHeight - areaHeight));
  let panning = $state<{ x: number; y: number }>();
  let enlarged = $derived(imageWidth > areaWidth || imageHeight > areaHeight);

  function constrain(value: number, overflow: number) {
    const max = Math.max(0, overflow / 2);
    return Math.max(-max, Math.min(max, value));
  }

  function reset(value?: number) {
    zoom = value;
    x = y = 0;
  }

  function togglePin() {
    const id = info.id;
    ws.previews.pin(picture);
    if (ws.picture?.info.id !== id) ws.focus();
  }

  function pan(event: KeyboardEvent) {
    if (!enlarged || panning || event.altKey || event.ctrlKey || event.metaKey || event.shiftKey) return;
    const step = 40;
    switch (event.key) {
      case "ArrowLeft": x = constrain(dx + step, imageWidth - areaWidth); break;
      case "ArrowRight": x = constrain(dx - step, imageWidth - areaWidth); break;
      case "ArrowUp": y = constrain(dy + step, imageHeight - areaHeight); break;
      case "ArrowDown": y = constrain(dy - step, imageHeight - areaHeight); break;
      default: return;
    }
    event.preventDefault();
  }

  function wheel(node: HTMLElement) {
    const destroy = on(node, "wheel", e => {
      if (!e.ctrlKey || !scale) return;
      e.preventDefault();
      const rect = node.getBoundingClientRect();
      const px = e.clientX - rect.left - areaWidth / 2;
      const py = e.clientY - rect.top - areaHeight / 2;
      const next = Math.min(32, Math.max(Math.min(0.05, fit), scale * Math.exp(-e.deltaY * 0.002)));
      const ratio = next / scale;
      x = constrain(px - (px - dx) * ratio, info.width * next - areaWidth);
      y = constrain(py - (py - dy) * ratio, info.height * next - areaHeight);
      zoom = next;
      if (document.activeElement !== node) ws.focus("pane");
    }, { passive: false });
    return { destroy };
  }
</script>

<header>
  <strong class="name" title={name}>{name}</strong>
  <button aria-pressed={ws.previews.fixed} title={ws.previews.fixed ? ws.words.unpinImage : ws.words.pinImage}
    aria-label={ws.previews.fixed ? ws.words.unpinImage : ws.words.pinImage} onclick={togglePin}><Icon name="pin"/></button>
  <button title={ws.words.openDefaultApp} aria-label={ws.words.openDefaultApp}
    onclick={() => ipc.viewImage(info.id).catch(ws.report)}><Icon name="external"/></button>
</header>
<div class="preview-path" title={picture.path}>{picture.path}</div>
<div class="zoom">
  <button aria-pressed={zoom === undefined} onclick={() => reset()}>{ws.words.fitImage}</button>
  <button aria-pressed={zoom === 1} onclick={() => reset(1)}>{ws.words.actualSize}</button>
  <span title={ws.words.zoomHint}>{ws.words.imageZoom(Math.round(scale * 100))}</span>
</div>
<!-- svelte-ignore a11y_no_noninteractive_tabindex, a11y_no_noninteractive_element_interactions (Arrow keys pan the enlarged image.) -->
<div class="canvas" role="group" aria-label={ws.words.imageArea} class:enlarged class:moving={!!panning} use:wheel
  tabindex={enlarged ? 0 : -1} aria-keyshortcuts="ArrowLeft ArrowRight ArrowUp ArrowDown" onkeydown={pan}
  bind:clientWidth={areaWidth} bind:clientHeight={areaHeight}
  onpointerdown={e => {
    if (e.button) return;
    ws.focus("pane");
    if (!enlarged) return;
    panning = { x: e.clientX - dx, y: e.clientY - dy };
    e.currentTarget.setPointerCapture(e.pointerId);
  }}
  onpointermove={e => {
    if (!panning || !e.currentTarget.hasPointerCapture(e.pointerId)) return;
    x = constrain(e.clientX - panning.x, imageWidth - areaWidth);
    y = constrain(e.clientY - panning.y, imageHeight - areaHeight);
  }}
  onlostpointercapture={() => panning = undefined}>
  <img alt={name} draggable="false" style:width={imageWidth + "px"} style:height={imageHeight + "px"}
    style:transform={"translate(calc(-50% + " + dx + "px), calc(-50% + " + dy + "px))"}
    src={"http://tavluk-image.localhost/" + info.id + "?v=" + picture.version}
    onerror={() => ws.reportOperation({ key: "imageDisplayFailed" })}/>
  {#if picture.note}
    <span role="status">{picture.note === "gone" ? ws.words.imageRemoved : ws.words.imageWaiting}</span>
  {/if}
</div>
<footer>
  <span>{ws.words.imageSize(info.width, info.height, info.size)}</span>
  <span>{ws.words.modified(modified(info.modified, ws.locale))}</span>
</footer>
