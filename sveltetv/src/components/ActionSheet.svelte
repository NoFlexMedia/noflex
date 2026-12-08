<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script lang="ts">
  import { useLocation } from "svelte-tv-native/primitives/router";
  import { closeActions, shownActions } from "$lib/actionSheet.svelte.js";
  import Sheet from "$components/Sheet.svelte";

  const location = useLocation();
  const actions = $derived(shownActions());
  let previousKey: string | undefined;
  $effect.pre(() => {
    const key = location().key;
    if (previousKey !== undefined && previousKey !== key) closeActions();
    previousKey = key;
  });
</script>

{#each actions ? [actions] : [] as open (open)}
  <Sheet title={open.title} subtitle={open.subtitle} page={open.title} choices={open.choices.map((choice) => ({ ...choice, on: choice.on ?? false }))}
    value={open.value ?? open.choices[0]?.value ?? ""}
    onPick={(value) => { if (shownActions() !== open) return; closeActions(); open.pick(value); }}
    onDismiss={() => { if (shownActions() === open) closeActions(); }} />
{/each}
