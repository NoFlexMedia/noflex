<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script>
  import PhotosNav from "$components/photos/PhotosNav.svelte";

  let { children } = $props();
</script>

<PhotosNav />
{@render children()}
