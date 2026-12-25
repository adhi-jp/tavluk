<script lang="ts">
  let { target, hint }: { target: string; hint: string } = $props();
</script>

<div class="link-target" role="status">
  {hint}　<bdi>{target.replace(/[\u202a-\u202e\u2066-\u2069]/g, "�")}</bdi>
</div>
