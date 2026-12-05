<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script>
  import Archive from "phosphor-svelte/lib/Archive";
  import ScopePage from "$components/photos/ScopePage.svelte";
</script>

<svelte:head><title>Archive · Photos · NoFlex</title></svelte:head>

<ScopePage kind="archive" scope={{ view: "ARCHIVE" }} title="Archive" subtitle="Kept, out of the timeline" empty={{ icon: Archive, title: "Nothing archived", message: "Archive screenshots, receipts and the like to keep them without seeing them in your timeline. They stay in albums and search." }} />
