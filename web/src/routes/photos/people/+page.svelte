<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script>
  import ArrowsMerge from "phosphor-svelte/lib/ArrowsMerge";
  import UsersThree from "phosphor-svelte/lib/UsersThree";
  import { graphql } from "$houdini";
  import { failure, refetch } from "$lib/graphql.js";
  import { attempt } from "$lib/ui.svelte.js";
  import State from "$components/State.svelte";
  import ActionBar from "$components/photos/ActionBar.svelte";
  import AnalysisNote from "$components/photos/AnalysisNote.svelte";
  import ClusterCard from "$components/photos/ClusterCard.svelte";
  import PhotosHeader from "$components/photos/PhotosHeader.svelte";

  let { data } = $props();
  let store = $derived(data.people);
  let result = $derived($store);
  let error = $derived(failure(result));
  let people = $derived(result.data?.people ?? []);
  let pets = $derived(result.data?.pets ?? []);
  let showHidden = $state(false);
  let unavailable = $state(false);

  // Merging: pick two or more of one kind; they become the first named one.
  let selecting = $state(false);
  let picked = $state([]);
  let pickedKind = $derived(picked[0]?.kind ?? null);
  function toggle(cluster) {
    if (picked.some((c) => c.id === cluster.id)) picked = picked.filter((c) => c.id !== cluster.id);
    else if (!pickedKind || cluster.kind === pickedKind) picked = [...picked, cluster];
  }
  const merge = graphql(`
    mutation MergePeople($into: ID!, $ids: [ID!]!) {
      mergePhotoClusters(into: $into, ids: $ids) { cluster { ...PhotoClusterCard } removedIds }
    }
  `);
  let merging = $state(false);
  async function mergePicked() {
    const into = picked.find((c) => c.name) ?? picked[0];
    merging = true;
    const done = await attempt(
      () => merge.mutate({ into: into.id, ids: picked.filter((c) => c.id !== into.id).map((c) => c.id) }),
      `Merged into ${into.name ?? (into.kind === "PET" ? "one pet" : "one person")}`,
    );
    merging = false;
    if (!done) return;
    picked = [];
    selecting = false;
    await refetch(store);
  }
  function cancel() { selecting = false; picked = []; }

  const count = (n, one, many) => `${n} ${n === 1 ? one : many}`;
  let summary = $derived(result.data ? [count(people.filter((c) => !c.hidden).length, "person", "people"), count(pets.filter((c) => !c.hidden).length, "pet", "pets")].join(" · ") : null);
  function keydown(event) {
    if (event.key === "Escape" && selecting && !event.defaultPrevented) { cancel(); event.preventDefault(); }
  }
</script>

<svelte:window onkeydown={keydown} />

<svelte:head><title>People & pets · Photos · NoFlex</title></svelte:head>

<div class="page">
  <PhotosHeader title="People & pets" back="phone" subtitle={people.length || pets.length ? summary : null}>
    {#snippet actions()}
      {#if (people.length || pets.length) && !selecting}
        <button class="btn sm" type="button" onclick={() => (selecting = true)}><ArrowsMerge size={16} />Merge</button>
      {/if}
    {/snippet}
  </PhotosHeader>
  {#if error && !result.data}
    <State kind="error" title="People couldn’t load" message={error} action={() => refetch(store)} />
  {:else if !result.data}
    <div class="cards" aria-busy="true">{#each Array(12) as _}<div class="face-skeleton"><span class="skeleton round"></span><span class="skeleton line"></span></div>{/each}</div>
  {:else if !people.length && !pets.length}
    {#if unavailable}
      <State icon={UsersThree} title="People & pets aren’t set up here" message="This server doesn’t have the models that find faces and pets in photos yet. An administrator can see what’s missing under Administration → Photos." />
    {:else}
      <State icon={UsersThree} title="No one yet" message="Faces and pets appear here once the server has read your photos, grouped by who they are. Name someone to find them by name in search." />
    {/if}
    <div class="note"><AnalysisNote kinds={["FACES", "PETS"]} bind:unavailable quiet /></div>
  {:else}
    <AnalysisNote kinds={["FACES", "PETS"]} />
    {#if selecting}<p class="hint">Pick everyone who’s the same person or pet, then merge them. They become the first one with a name.</p>{/if}
    {#each [["People", people], ["Pets", pets]] as [heading, clusters] (heading)}
      {@const shown = clusters.filter((c) => !c.hidden)}
      {#if shown.length}
        <section>
          <div class="section-head">
            <h2>{heading}</h2>
          </div>
          <div class="cards">
            {#each shown as cluster (cluster.id)}
              <ClusterCard {cluster} {selecting} selected={picked.some((c) => c.id === cluster.id)} ontoggle={toggle} onchanged={() => refetch(store)} />
            {/each}
          </div>
        </section>
      {/if}
    {/each}
    {@const hidden = [...people, ...pets].filter((c) => c.hidden)}
    {#if hidden.length}
      <section>
        <button class="btn sm ghost" type="button" aria-expanded={showHidden} onclick={() => (showHidden = !showHidden)}>
          {showHidden ? "Hide" : "Show"} {hidden.length} hidden
        </button>
        {#if showHidden}
          <div class="cards hidden">
            {#each hidden as cluster (cluster.id)}<ClusterCard {cluster} onchanged={() => refetch(store)} />{/each}
          </div>
        {/if}
      </section>
    {/if}
  {/if}
</div>

{#if selecting}
  <ActionBar count={picked.length} label={picked.length ? `${picked.length} picked` : "Pick who’s the same"} busy={merging} onclear={cancel} actions={[{ key: "merge", label: picked.length < 2 ? "Merge: pick two or more" : `Merge ${picked.length}`, icon: ArrowsMerge, run: mergePicked, disabled: picked.length < 2 }]} />
{/if}

<style>
  .hint { color: var(--text-2); font-size: 0.92rem; margin: -6px 0 18px; }
  section + section { margin-top: 36px; }
  .section-head { display: flex; align-items: center; justify-content: space-between; gap: 12px; margin-bottom: 10px; min-height: 36px; }
  h2 { font-size: 1.05rem; font-weight: 650; }
  .cards { display: grid; grid-template-columns: repeat(auto-fill, minmax(136px, 1fr)); gap: 6px; }
  .cards.hidden { margin-top: 12px; opacity: 0.75; }
  .face-skeleton { display: grid; justify-items: center; gap: 10px; padding: 12px 6px; }
  .skeleton.round { width: 112px; height: 112px; border-radius: 50%; }
  .skeleton.line { width: 70%; height: 14px; border-radius: 7px; }
  .note { display: flex; justify-content: center; }
  @media (max-width: 640px) { .cards { grid-template-columns: repeat(auto-fill, minmax(112px, 1fr)); } }
</style>
