<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script>
  import Copy from "phosphor-svelte/lib/Copy";
  import Trash from "phosphor-svelte/lib/Trash";
  import { graphql } from "$houdini";
  import { failure, refetch } from "$lib/graphql.js";
  import { attempt } from "$lib/ui.svelte.js";
  import State from "$components/State.svelte";
  import AssetGrid from "$components/photos/AssetGrid.svelte";
  import PhotosHeader from "$components/photos/PhotosHeader.svelte";

  let { data } = $props();
  let store = $derived(data.duplicates);
  let result = $derived($store);
  let error = $derived(failure(result));
  let groups = $derived(result.data?.photoDuplicates ?? []);

  // What to keep in each group, by its first photo's id. The largest is kept
  // unless the viewer picks otherwise.
  let keeping = $state({});
  const pixels = (asset) => (asset.width ?? 0) * (asset.height ?? 0);
  const keyOf = (group) => group.assets[0].workId;
  function kept(group) {
    return keeping[keyOf(group)] ?? new Set([group.assets.reduce((best, asset) => (pixels(asset) > pixels(best) ? asset : best)).workId]);
  }
  function toggle(group, asset) {
    const next = new Set(kept(group));
    if (next.has(asset.workId)) next.delete(asset.workId);
    else next.add(asset.workId);
    keeping = { ...keeping, [keyOf(group)]: next };
  }

  const resolve = graphql(`
    mutation ResolveDuplicates($keep: [ID!]!, $trash: [ID!]!) { resolvePhotoDuplicates(keep: $keep, trash: $trash) { workId trashedAt } }
  `);
  let busy = $state(null);
  async function settle(group, keepAll = false) {
    const keep = keepAll ? group.assets.map((a) => a.workId) : [...kept(group)];
    const trash = group.assets.map((a) => a.workId).filter((id) => !keep.includes(id));
    if (!keep.length) return;
    busy = keyOf(group);
    const done = await attempt(
      () => resolve.mutate({ keep, trash }),
      trash.length ? `Moved ${trash.length} to the trash` : "They won’t be offered again",
    );
    busy = null;
    if (done) await refetch(store);
  }
</script>

<svelte:head><title>Duplicates · Photos · NoFlex</title></svelte:head>

<div class="page">
  <PhotosHeader title="Duplicates" back subtitle={groups.length ? "Pick what to keep in each group; the rest go to the trash." : null} />
  {#if error && !result.data}
    <State kind="error" title="Duplicates couldn’t load" message={error} action={() => refetch(store)} />
  {:else if !result.data}
    <div aria-busy="true">{#each Array(3) as _}<div class="skeleton group-block"></div>{/each}</div>
  {:else if !groups.length}
    <State icon={Copy} title="No duplicates" message="Photos uploaded twice, or one moment shot several times, show up here to tidy away." />
  {:else}
    {#each groups as group (keyOf(group))}
      {@const keep = kept(group)}
      <section class="group">
        <header>
          <strong>{group.exact ? "The same photo" : "Nearly the same"}</strong>
          <span>{group.assets.length} photos · keeping {keep.size}</span>
          <div class="actions">
            <button class="btn sm ghost" type="button" disabled={busy === keyOf(group)} onclick={() => settle(group, true)}>Not duplicates</button>
            <button class="btn sm primary" type="button" disabled={!keep.size || keep.size === group.assets.length || busy === keyOf(group)} onclick={() => settle(group)}>
              <Trash size={16} />Trash {group.assets.length - keep.size}
            </button>
          </div>
        </header>
        <AssetGrid assets={group.assets} selected={keep} ontoggle={(asset) => toggle(group, asset)} label={(asset) => `${asset.fileName}, ${asset.width}×${asset.height}`} />
      </section>
    {/each}
  {/if}
</div>

<style>
  .group { margin-bottom: 26px; padding: 14px; border-radius: var(--r-l); background: var(--surface); border: 1px solid var(--line); }
  .group header { display: flex; align-items: center; gap: 12px; flex-wrap: wrap; margin-bottom: 12px; }
  .group header span { color: var(--text-3); font-size: 0.86rem; }
  .actions { display: flex; gap: 8px; margin-left: auto; }
  .skeleton.group-block { height: 230px; margin-bottom: 26px; border-radius: var(--r-l); }
</style>
