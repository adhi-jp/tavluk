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
  let viewport = $state(window.innerWidth);
  let limit = $derived(Math.max(220, Math.min(8192, viewport - Math.min(ws.layout.sidebarWidth, viewport - 400) - 180)));
  let width = $derived(Math.min(limit, ws.layout.previewWidth));
  let dragWidth = $state<number>();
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
      ws.focus("preview");
    }, { passive: false });
    return { destroy };
  }

  function resize(value: number) {
    return Math.round(Math.max(220, Math.min(limit, value)));
  }
</script>

<svelte:window bind:innerWidth={viewport}/>
<aside class="preview" id="preview" aria-label={ws.words.imagePreview} tabindex="-1"
  style:width={width + "px"} inert={ws.quitting}>
  <div class="grip" role="slider" tabindex="0" aria-label={ws.words.previewWidth}
    aria-valuemin="220" aria-valuemax={limit} aria-valuenow={width}
    onpointerdown={e => {
      if (e.button) return;
      e.currentTarget.setPointerCapture(e.pointerId);
      dragWidth = width;
    }}
    onpointermove={e => {
      if (e.currentTarget.hasPointerCapture(e.pointerId)) dragWidth = resize(viewport - e.clientX);
    }}
    onpointerup={() => {
      if (dragWidth !== undefined) ws.layout.previewWidth = dragWidth;
      dragWidth = undefined;
    }}
    onlostpointercapture={() => dragWidth = undefined}
    onkeydown={e => {
      if (e.key !== "ArrowLeft" && e.key !== "ArrowRight") return;
      e.preventDefault();
      ws.layout.previewWidth = resize(width + (e.key === "ArrowLeft" ? 12 : -12));
    }}></div>
  {#if dragWidth !== undefined}
    <div class="resize-line" style:right={dragWidth + "px"}></div>
  {/if}
  <header>
    <strong class="name" title={name}>{name}</strong>
    <button aria-pressed={ws.previews.fixed} title={ws.previews.fixed ? ws.words.unpinImage : ws.words.pinImage}
      aria-label={ws.previews.fixed ? ws.words.unpinImage : ws.words.pinImage} onclick={togglePin}><Icon name="pin"/></button>
    <button title={ws.words.openDefaultApp} aria-label={ws.words.openDefaultApp}
      onclick={() => ipc.viewImage(info.id).catch(ws.report)}><Icon name="external"/></button>
    <button title={ws.words.closePreview + " (Esc)"} aria-label={ws.words.closePreview}
      onclick={() => ws.closePreview()}><Icon name="close"/></button>
  </header>
  <div class="preview-path" title={picture.path}>{picture.path}</div>
  <div class="zoom">
    <button aria-pressed={zoom === undefined} onclick={() => reset()}>{ws.words.fitImage}</button>
    <button aria-pressed={zoom === 1} onclick={() => reset(1)}>{ws.words.actualSize}</button>
    <span title={ws.words.zoomHint}>{Math.round(scale * 100)}%</span>
  </div>
  <div class="canvas" role="group" aria-label={ws.words.imageArea} class:enlarged class:moving={!!panning} use:wheel
    bind:clientWidth={areaWidth} bind:clientHeight={areaHeight}
    onpointerdown={e => {
      if (e.button) return;
      ws.focus("preview");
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
      onerror={() => ws.report(ws.words.imageDisplayFailed)}/>
    {#if picture.note}
      <span role="status">{picture.note === "gone" ? ws.words.imageRemoved : ws.words.imageWaiting}</span>
    {/if}
  </div>
  <footer>
    <span>{info.width} × {info.height} px · {info.size.toLocaleString(ws.locale)} B</span>
    <span>{ws.words.modified(modified(info.modified, ws.locale))}</span>
  </footer>
</aside>
