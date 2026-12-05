<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script>
  import Trash from "phosphor-svelte/lib/Trash";
  import { emptyTrash } from "$lib/photos/actions.js";
  import { attempt, confirmAction } from "$lib/ui.svelte.js";
  import ScopePage from "$components/photos/ScopePage.svelte";

  let timeline = $state(null);
  let emptying = $state(false);

  async function empty(total) {
    const ok = await confirmAction({
      title: `Delete all ${total} for good?`,
      message: "Everything in the trash leaves your library and your storage at once, and can’t be brought back.",
      confirmLabel: "Empty trash",
      danger: true,
    });
    if (!ok) return;
    emptying = true;
    const gone = await attempt(() => emptyTrash());
    emptying = false;
    if (gone) timeline?.drop(gone);
  }
</script>

<svelte:head><title>Trash · Photos · NoFlex</title></svelte:head>

<ScopePage kind="trash" scope={{ view: "TRASH" }} title="Trash" subtitle="Deleted for good 30 days after they go in; still counted in your storage until then" bind:timeline empty={{ icon: Trash, title: "The trash is empty", message: "Photos you move to the trash stay here for 30 days, so you can bring them back." }}>
  {#snippet actions(total)}
    {#if total}<button class="btn danger" type="button" disabled={emptying} onclick={() => empty(total)}>{#if emptying}<span class="spinner sm"></span>{/if}Empty trash</button>{/if}
  {/snippet}
</ScopePage>
