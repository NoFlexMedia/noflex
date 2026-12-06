<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script>
  import ArrowLeft from "phosphor-svelte/lib/ArrowLeft";
  import Eye from "phosphor-svelte/lib/Eye";
  import EyeSlash from "phosphor-svelte/lib/EyeSlash";
  import UserMinus from "phosphor-svelte/lib/UserMinus";
  import UserCircle from "phosphor-svelte/lib/UserCircle";
  import { pushState, replaceState } from "$app/navigation";
  import { page } from "$app/state";
  import { PhotoClusterMoreStore, PhotoDetectionsOfStore, graphql } from "$houdini";
  import { failure, refetch, request } from "$lib/graphql.js";
  import { attempt } from "$lib/ui.svelte.js";
  import State from "$components/State.svelte";
  import AssetGrid from "$components/photos/AssetGrid.svelte";
  import FaceCover from "$components/photos/FaceCover.svelte";
  import PhotosHeader from "$components/photos/PhotosHeader.svelte";
  import Viewer from "$components/photos/Viewer.svelte";

  let { data } = $props();
  let store = $derived(data.cluster);
  let result = $derived($store);
  let error = $derived(failure(result));
  let cluster = $derived(result.data?.photoCluster ?? null);
  // The first page comes with the page; the rest a page at a time.
  const PAGE = 300;
  let later = $state([]);
  let ended = $state(false);
  $effect(() => { void result.data; later = []; ended = false; });
  let assets = $derived([...(result.data?.photoClusterAssets ?? []), ...later]);
  let total = $derived(cluster?.assetCount ?? 0);
  let loadingMore = $state(false);
  async function loadMore() {
    loadingMore = true;
    const page = await attempt(async () => (await request(new PhotoClusterMoreStore(), { id: cluster.id, offset: assets.length })).photoClusterAssets);
    loadingMore = false;
    if (!page) return;
    later = [...later, ...page];
    ended = page.length < PAGE;
  }
  let pet = $derived(cluster?.kind === "PET");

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

  // ---- "Not this person": pick photos, and their faces leave ----
  const reject = graphql(`
    mutation NotThisPerson($id: ID!) { rejectPhotoDetection(id: $id) { id clusterId } }
  `);
  let selecting = $state(false);
  let selected = $state(new Set());
  function toggle(asset) {
    const next = new Set(selected);
    if (next.has(asset.workId)) next.delete(asset.workId);
    else next.add(asset.workId);
    selected = next;
  }
  let removing = $state(false);
  async function removePicked() {
    removing = true;
    const done = await attempt(async () => {
      for (const workId of selected) {
        const found = await request(new PhotoDetectionsOfStore(), { workId });
        for (const detection of found.photoDetections.filter((d) => d.clusterId === cluster.id)) {
          await reject.mutate({ id: detection.id });
        }
      }
      return true;
    }, `Removed from ${cluster.name ?? (pet ? "this pet" : "this person")}`);
    removing = false;
    if (!done) return;
    selected = new Set();
    selecting = false;
    await refetch(store);
  }

  let viewing = $derived(page.state.photo ?? null);
  const open = (asset) => pushState("", { photo: asset.workId });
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
    <AssetGrid {assets} onopen={open} selected={selecting ? selected : null} ontoggle={toggle} />
    {#if assets.length < total && !ended}
      <div class="more">
        <span>{assets.length.toLocaleString()} of {total.toLocaleString()} shown</span>
        <button class="btn" type="button" onclick={loadMore} disabled={loadingMore}>{#if loadingMore}<span class="spinner sm"></span>{/if}Show more</button>
      </div>
    {/if}
  {/if}
</div>

{#if viewing}
  <Viewer {assets} id={viewing} onclose={() => history.back()} onstep={(id) => replaceState("", { photo: id })} />
{/if}

<style>
  .name { width: 100%; max-width: 420px; padding: 2px 6px; margin-left: -6px; border: 1px solid transparent; border-radius: var(--r); background: none; color: var(--text); font: inherit; font-size: clamp(1.9rem, 3.2vw, 2.7rem); font-weight: 650; letter-spacing: -0.022em; line-height: 1.15; transition: border-color var(--t) var(--ease-out), background var(--t) var(--ease-out); }
  .name:hover { border-color: var(--line); }
  .name:focus { outline: none; border-color: rgb(165 220 255 / 0.6); background: rgb(255 255 255 / 0.04); }
  .name::placeholder { color: var(--text-3); }
  .hint { color: var(--text-2); margin: -8px 0 14px; }
  .skeleton.head { height: 88px; width: 320px; border-radius: 44px; }
  .more { display: grid; justify-items: center; gap: 10px; margin-top: 20px; color: var(--text-3); font-size: 0.88rem; }
</style>
