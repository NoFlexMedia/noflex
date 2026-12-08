<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script>
  import Reader from "$components/reader/Reader.svelte";

  let { data } = $props();
</script>

{#key `${data.workId}:${data.fileId}`}<Reader workId={data.workId} fileId={data.fileId} restart={data.restart} />{/key}
