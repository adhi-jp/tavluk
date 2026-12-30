<script lang="ts">
  import CustomIcon from "./CustomIcon.svelte";
  import { onMount } from "svelte";
  import type { Menu } from "../lib/drag";
  let { menu, dismiss, cancel }: { menu: Menu; dismiss: () => void; cancel: () => void } = $props();
  let dialog: HTMLDialogElement;

  function position() {
    dialog.style.left = Math.max(6, Math.min(menu.x, innerWidth - dialog.offsetWidth - 6)) + "px";
    dialog.style.top = Math.max(6, Math.min(menu.y, innerHeight - dialog.offsetHeight - 6)) + "px";
  }

  onMount(() => {
    dialog.showModal();
    position();
    const observer = new ResizeObserver(position);
    observer.observe(dialog);
    return () => observer.disconnect();
  });

  function navigate(e: KeyboardEvent) {
    if (!["ArrowUp", "ArrowDown", "End", "Home"].includes(e.key)) return;
    e.preventDefault();
    const buttons = Array.from(dialog.querySelectorAll("button:enabled")) as HTMLButtonElement[];
    const i = buttons.indexOf(document.activeElement as HTMLButtonElement);
    const j = e.key === "Home" ? 0 : e.key === "End" ? buttons.length - 1 :
      (i + (e.key === "ArrowUp" ? -1 : 1) + buttons.length) % buttons.length;
    buttons[j]?.focus();
  }
</script>

<svelte:window onresize={position}/>

<dialog bind:this={dialog} class="menu" aria-label={menu.name} onclose={dismiss}
  oncancel={() => { dialog.close(); cancel(); }}
  onpointerdown={e => { if (e.target === dialog) dialog.close(); }}>
  <div role="menu" aria-label={menu.name} onkeydown={navigate} tabindex="-1">
    {#each menu.actions as item, i (item.id ?? i)}
      {#if item.line}<hr/>{/if}
      <button role="menuitem" disabled={item.disabled} onclick={() => {
        dialog.close();
        dismiss();
        item.run();
      }}><CustomIcon value={item.icon}/>{item.label}
        {#if item.detail}<small title={item.detail}><bdi>{item.detail}</bdi></small>{/if}
      </button>
    {/each}
  </div>
</dialog>
