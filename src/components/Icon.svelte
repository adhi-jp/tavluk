<script lang="ts">
  const paths = {
    bell: "M6 10a6 6 0 0 1 12 0v3l2 4H4l2-4zM10 20a2.5 2.5 0 0 0 4 0M12 2v2",
    mail: "M2 5h20v14H2zM2 6l10 7 10-7",
    refresh: "M20 4v6h-6M20 10a8 8 0 1 0-1 7",
    update: "M12 3v12m-5-5 5 5 5-5M4 15v5h16v-5",
    image: "M3 4h18v16H3zM3 16l5-5 4 4 3-3 6 6M17 8a1 1 0 1 1-2 0 1 1 0 1 1 2 0",
    pin: "M15 3l6 6-3 1-4 5-1 4-8-8 4-1 5-4zM9 15l-6 6",
    external: "M13 4h7v7M20 4 9 15M10 5H4v15h15v-6",
    plus: "M12 5v14M5 12h14",
    down: "m6 9 6 6 6-6",
    up: "m6 15 6-6 6 6",
    right: "m9 6 6 6-6 6",
    close: "m6 6 12 12M18 6 6 18",
    group: "M3 19V5h7l2 3h9v11H3Zm9-8v5m-2.5-2.5h5",
    search: "M17 10a7 7 0 1 1-14 0 7 7 0 1 1 14 0M15 15l6 6",
    folder: "M3 19V5h7l2 3h9v11H3ZM3 11h18",
    settings: "M4 7h5m4 0h7M4 17h9m4 0h3M9 4v6h4V4zM13 14v6h4v-6z",
    attention: "M13 6H4m7 6H4m9 6H4M16 8l4 4-4 4",
    more: "M5 12h.2m6.8 0h.2m6.8 0h.2",
    terminal: "M4 6l6 6-6 6m9 0h7",
    start: "M6 4v16l13-8z",
    unknown: "M9 8a3 3 0 1 1 5 2c-1 1-2 1-2 4m0 4h.1",
    shell: "M5 6l6 6-6 6m8-1h6",
    idle: "M9 6v12m6-12v12",
    working: "M20 12a8 8 0 1 1-8-8",
    blocked: "M12 2 22 12 12 22 2 12zM12 8v5m0 3h.1",
    auth: "M5 10h14v11H5zM8 10V7a4 4 0 1 1 8 0v3m-4 4v3",
    question: "M20 11a8 8 0 0 1-8 8H9l-5 3 1-7a8 8 0 1 1 15-4zM10 9a2 2 0 1 1 3 2l-1 1m0 3h.1",
    done: "m4 12 5 5L20 6",
    error: "M8 3h8l5 5v8l-5 5H8l-5-5V8zM9 9l6 6m0-6-6 6",
    exited: "M6 6h12v12H6z",
    stopped: "M20 12a8 8 0 1 1-16 0 8 8 0 1 1 16 0",
  };
  let { name, size = 16 }: { name: keyof typeof paths; size?: number } = $props();
</script>

<svg width={size} height={size} viewBox="0 0 24 24" fill="none" stroke="currentColor"
  stroke-width={name === "more" ? 3.7 : 1.9} stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
  <path d={paths[name]} />
</svg>
