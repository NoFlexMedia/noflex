<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script>
  import ArrowLeft from "phosphor-svelte/lib/ArrowLeft";
  import Eye from "phosphor-svelte/lib/Eye";
  import EyeSlash from "phosphor-svelte/lib/EyeSlash";
  import UserMinus from "phosphor-svelte/lib/UserMinus";
  import UserCircle from "phosphor-svelte/lib/UserCircle";
  import { untrack } from "svelte";
  import { PhotoClusterMoreStore, PhotoDetectionsOfStore, graphql } from "$houdini";
  import { failure, refetch, request } from "$lib/graphql.js";
  import { ListTimeline } from "$lib/photos/list.svelte.js";
  import { Selection } from "$lib/photos/selection.svelte.js";
  import { attempt } from "$lib/ui.svelte.js";
  import State from "$components/State.svelte";
  import FaceCover from "$components/photos/FaceCover.svelte";
  import PhotosHeader from "$components/photos/PhotosHeader.svelte";
  import ScopeView from "$components/photos/ScopeView.svelte";

  let { data } = $props();
  let store = $derived(data.cluster);
  let result = $derived($store);
  let error = $derived(failure(result));
  let cluster = $derived(result.data?.photoCluster ?? null);
  let total = $derived(cluster?.assetCount ?? 0);
  let pet = $derived(cluster?.kind === "PET");

  // Their photos as the timeline draws them, a page at a time; a new list for each person.
  let timeline = $state(null);
  let listError = $state("");
  $effect(() => {
    const id = data.id;
    const next = new ListTimeline(async (offset, first) => (await request(new PhotoClusterMoreStore(), { id, offset, first })).photoClusterAssets);
    untrack(() => {
      timeline = next;
      listError = "";
      next.refresh().catch((cause) => { listError = cause.message; });
    });
    return () => next.dispose();
  });
  const reload = () => Promise.all([refetch(store), timeline?.refresh()]);

  // ---- Naming, on Enter or leaving the field ----
  const rename = graphql(`
    mutation RenamePerson($id: ID!, $name: String) { renamePhotoCluster(id: $id, name: $name) { ...PhotoClusterCard } }
  `);
  let name = $state("");
  $effect(() => { name = cluster?.name ?? ""; });
  async function saveName(event) {
    event?.preventDefault();
    const next = name.trim();
    if (!cluster || next === (cluster.name ?? "")) return;
    await attempt(() => rename.mutate({ id: cluster.id, name: next || null }), next ? `Named ${next}` : "Name removed");
  }

  const hide = graphql(`
    mutation HidePerson($id: ID!, $hidden: Boolean!) { setPhotoClusterHidden(id: $id, hidden: $hidden) { ...PhotoClusterCard } }
  `);
  const toggleHidden = () => attempt(() => hide.mutate({ id: cluster.id, hidden: !cluster.hidden }), cluster.hidden ? "Shown in People again" : "Hidden from People");

  // ---- "Not this person": the photos picked, on the timeline's own selection ----
  // Picked from its bar, or with Remove photos, where a tap picks and the heading acts.
  const reject = graphql(`
    mutation NotThisPerson($id: ID!) { rejectPhotoDetection(id: $id) { id clusterId } }
  `);
  const selection = new Selection();
  let selecting = $state(false);
  let selected = $derived(selection.ids);
  $effect(() => { if (!selecting) selection.clear(); });
  let removing = $state(false);
  let notThem = $derived(`Not ${cluster?.name ?? (pet ? "this pet" : "this person")}`);
  async function removePicked() {
    const ids = [...selection.ids];
    if (!ids.length) return;
    removing = true;
    const done = await attempt(async () => {
      for (const workId of ids) {
        const found = await request(new PhotoDetectionsOfStore(), { workId });
        for (const detection of found.photoDetections.filter((d) => d.clusterId === cluster.id)) {
          await reject.mutate({ id: detection.id });
        }
      }
      return true;
    }, `Removed from ${cluster.name ?? (pet ? "this pet" : "this person")}`);
    removing = false;
    if (!done) return;
    selection.clear();
    selecting = false;
    timeline?.drop(ids);
    await reload();
  }
  let more = $derived([{ key: "not-them", label: notThem, icon: UserMinus, run: removePicked }]);
</script>

<svelte:head><title>{cluster?.name ?? (pet ? "Pet" : "Person")} · Photos · NoFlex</title></svelte:head>

<div class="page">
  {#if error && !result.data}
    <State kind="error" title="This couldn’t load" message={error} action={() => refetch(store)} />
  {:else if !result.data}
    <div class="skeleton head" aria-busy="true"></div>
  {:else if !cluster}
    <State icon={UserCircle} title="Nobody here" message="They may have been merged into someone else.">
      <a class="btn sm" href="/photos/people"><ArrowLeft size={16} />People & pets</a>
    </State>
  {:else}
    <PhotosHeader back subtitle={`${cluster.assetCount} ${cluster.assetCount === 1 ? "photo" : "photos"}${cluster.hidden ? " · hidden from People" : ""}`}>
      {#snippet cover()}<FaceCover cover={cluster.cover} kind={cluster.kind} size={72} />{/snippet}
      {#snippet heading()}
        <form onsubmit={saveName}>
          <h1 class="sr-only">{cluster.name ?? (pet ? "Pet" : "Person")}</h1>
          <input class="name" bind:value={name} onblur={saveName} maxlength="100" placeholder={pet ? "Name this pet" : "Add a name"} aria-label="Name" />
        </form>
      {/snippet}
      {#snippet actions()}
        {#if selecting}
          <button class="btn sm" type="button" onclick={() => { selecting = false; selected = new Set(); }}>Cancel</button>
          <button class="btn sm primary" type="button" disabled={!selected.size || removing} onclick={removePicked}>
            <UserMinus size={16} />Not {cluster.name ?? (pet ? "this pet" : "this person")}
          </button>
        {:else}
          <button class="btn sm" type="button" onclick={() => (selecting = true)}><UserMinus size={16} />Remove photos</button>
          <button class="btn sm ghost" type="button" onclick={toggleHidden}>
            {#if cluster.hidden}<Eye size={16} />Show{:else}<EyeSlash size={16} />Hide{/if}
          </button>
        {/if}
      {/snippet}
    </PhotosHeader>
    {#if selecting}<p class="hint">Pick the photos {cluster.name ?? (pet ? "this pet" : "this person")} isn’t in. They won’t be put back.</p>{/if}
    {#if listError && !timeline?.loaded}
      <State kind="error" title="Their photos couldn’t load" message={listError} action={() => { listError = ""; timeline.refresh().catch((cause) => (listError = cause.message)); }} />
    {:else if !timeline?.loaded}
      <div class="skeleton grid" aria-busy="true"></div>
    {:else if !timeline.months.length}
      <State icon={UserCircle} title="No photos left" message={`None of your photos are of ${cluster.name ?? (pet ? "this pet" : "this person")} any more.`} />
    {:else}
      {#key timeline}<ScopeView {timeline} kind="person" {selection} choosing={selecting} {more} onchanged={() => refetch(store)} />{/key}
      {#if timeline.more}
        <div class="more">
          <span>{timeline.assets.length.toLocaleString()} of {total.toLocaleString()} shown</span>
          <button class="btn" type="button" onclick={() => attempt(() => timeline.loadMore())} disabled={timeline.loadingMore}>{#if timeline.loadingMore}<span class="spinner sm"></span>{/if}Show more</button>
        </div>
      {/if}
    {/if}
  {/if}
</div>

<style>
  .name { width: 100%; max-width: 420px; padding: 2px 6px; margin-left: -6px; border: 1px solid transparent; border-radius: var(--r); background: none; color: var(--text); font: inherit; font-size: clamp(1.9rem, 3.2vw, 2.7rem); font-weight: 650; letter-spacing: -0.022em; line-height: 1.15; transition: border-color var(--t) var(--ease-out), background var(--t) var(--ease-out); }
  .name:hover { border-color: var(--line); }
  .name:focus { outline: none; border-color: rgb(165 220 255 / 0.6); background: rgb(255 255 255 / 0.04); }
  .name::placeholder { color: var(--text-3); }
  .hint { color: var(--text-2); margin: -8px 0 14px; }
  .skeleton.head { height: 88px; width: 320px; border-radius: 44px; }
  .skeleton.grid { height: 60vh; border-radius: 12px; }
  .more { display: grid; justify-items: center; gap: 10px; margin-top: 20px; color: var(--text-3); font-size: 0.88rem; }
</style>
