<script lang="ts" module>
  export function described(id: string, note?: string, problem?: string) {
    const ids = [note && id + "-note", problem && id + "-problem"].filter(Boolean).join(" ");
    return { "aria-describedby": ids || undefined, "aria-invalid": problem ? true : undefined };
  }
</script>

<script lang="ts">
  let { id, note, problem }: { id: string; note?: string; problem?: string } = $props();
</script>

{#if note}<p class="hint" id={id + "-note"}>{note}</p>{/if}
{#if problem}<p class="problem" id={id + "-problem"}>{problem}</p>{/if}
