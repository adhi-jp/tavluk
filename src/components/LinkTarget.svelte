<script lang="ts">
  let { target }: { target: string } = $props();
</script>

<div class="link-target" role="status">
  Ctrl + クリック　<bdi>{target.replace(/[\u202a-\u202e\u2066-\u2069]/g, "�")}</bdi>
</div>
