<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script>
  import Heart from "phosphor-svelte/lib/Heart";
  import ScopePage from "$components/photos/ScopePage.svelte";
</script>

<svelte:head><title>Favorites · Photos · NoFlex</title></svelte:head>

<ScopePage kind="favorites" scope={{ view: "FAVORITES" }} title="Favorites" empty={{ icon: Heart, title: "No favorites yet", message: "Tap the heart on a photo, or pick a few on the timeline and favorite them together." }} />
