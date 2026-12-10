<!-- SPDX-License-Identifier: AGPL-3.0-only -->

<script lang="ts">
  import { onDestroy, tick } from "svelte";
  import { afterLayout } from "svelte-tv-native";
  import { useLocation, type Router } from "svelte-tv-native/primitives/router";
  import { closeWorkMenu, openedWorkMenu } from "$lib/workMenu.svelte.js";
  import TitleWorkMenu from "$components/TitleWorkMenu.svelte";
  import MusicWorkMenu from "$components/music/MusicWorkMenu.svelte";
  import { isMusic } from "$lib/music/types.js";
  import { music } from "$lib/music/engine.svelte.js";

  let { navigate }: { navigate: Router["navigate"] } = $props();
  const location = useLocation();
  const menu = $derived(openedWorkMenu());
  let previousKey: string | undefined;
  let mounted = true;

  $effect.pre(() => {
    const key = location().key;
    if (previousKey !== undefined && previousKey !== key) closeWorkMenu();
    previousKey = key;
  });

  onDestroy(() => {
    mounted = false;
    closeWorkMenu();
  });

  async function go(path: string) {
    const key = location().key;
    closeWorkMenu();
    await tick();
    // The router saves the focused card; the scene restores it after layout.
    await new Promise<void>((resolve) => afterLayout(resolve));
    if (!mounted || location().key !== key || openedWorkMenu()) return;
    navigate(path);
    // Go to album or artist from Now playing's menu shows that page: Now playing gives way to it.
    music.expanded = false;
  }
</script>

<!-- Dismissing clears the global menu, not the work of the instance handling the pick. -->
{#each menu ? [menu] : [] as entry (entry)}
  {#if isMusic(entry.work)}
    <MusicWorkMenu {entry} {go} />
  {:else}
    <TitleWorkMenu {entry} {go} />
  {/if}
{/each}
