<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script>
  import Copy from "phosphor-svelte/lib/Copy";
  import Heart from "phosphor-svelte/lib/HeartStraight";
  import LinkSimple from "phosphor-svelte/lib/LinkSimple";
  import LockSimple from "phosphor-svelte/lib/LockSimple";
  import Trash from "phosphor-svelte/lib/Trash";
  import { DeletePhotoShareLinkStore, LeavePartnerShareStore, SetPartnerSharePeopleStore, SetPartnerShareInTimelineStore, SetPartnerShareLocationStore, SharePhotoLibraryStore, StopSharingPhotoLibraryStore } from "$houdini";
  import { failure, refetch, request } from "$lib/graphql.js";
  import { app } from "$lib/session.svelte.js";
  import { attempt, confirmAction, toast } from "$lib/ui.svelte.js";
  import State from "$components/State.svelte";
  import AlbumCard from "$components/photos/AlbumCard.svelte";
  import PeoplePicker from "$components/photos/PeoplePicker.svelte";
  import PhotosHeader from "$components/photos/PhotosHeader.svelte";

  let { data } = $props();
  let store = $derived(data.sharing);
  let result = $derived($store);
  let sharing = $derived(result.data ?? null);
  let error = $derived(failure(result));
  let outgoing = $derived(sharing?.photoPartners.outgoing ?? null);
  let incoming = $derived(sharing?.photoPartners.incoming ?? []);
  let sharedWithMe = $derived(sharing?.photoAlbums.filter((album) => album.access !== "OWNER") ?? []);
  let sharedByMe = $derived(sharing?.photoAlbums.filter((album) => album.access === "OWNER" && album.memberCount > 0) ?? []);
  let links = $derived(sharing?.photoShareLinks ?? []);
  const reload = () => refetch(store);

  // ---- Partner sharing, outgoing ----
  let partner = $state("");
  let fromDate = $state("");
  let onlyPeople = $state(false);
  let people = $state([]);
  let withLocation = $state(false);
  let busy = $state(false);
  async function share(event) {
    event.preventDefault();
    busy = true;
    const since = fromDate ? new Date(`${fromDate}T00:00:00`).toISOString() : null;
    const done = await attempt(() => request(new SharePhotoLibraryStore(), { username: partner.trim(), since, people: onlyPeople ? people : [], shareLocation: withLocation }), "Your library is shared");
    busy = false;
    if (done) { partner = ""; fromDate = ""; onlyPeople = false; people = []; withLocation = false; reload(); }
  }
  async function setLocation(share) {
    const done = await attempt(() => request(new SetPartnerShareLocationStore(), { shareLocation: share }), share ? "They see where your photos were taken" : "Location is left out for them");
    if (done) reload();
  }
  // Who an existing share is limited to, changed in place.
  let editingPeople = $state(false);
  let editPeople = $state([]);
  function startEditing() { editPeople = outgoing.people.map((p) => p.id); editingPeople = true; }
  async function savePeople() {
    busy = true;
    const done = await attempt(() => request(new SetPartnerSharePeopleStore(), { people: editPeople }), editPeople.length ? "They’ll see photos of those people" : "They’ll see your whole library");
    busy = false;
    if (done) { editingPeople = false; reload(); }
  }
  const namesOf = (share) => share.people.map((p) => p.name ?? (p.kind === "PET" ? "a pet" : "someone unnamed")).join(", ");
  async function stop() {
    const ok = await confirmAction({ title: `Stop sharing with ${outgoing.partner?.name ?? "your partner"}?`, message: "They stop seeing your photos at once, in their timeline too.", confirmLabel: "Stop sharing", danger: true });
    if (ok && (await attempt(() => request(new StopSharingPhotoLibraryStore()), "Sharing stopped"))) reload();
  }

  // ---- Partner sharing, incoming ----
  async function merge(share, inTimeline) {
    if (await attempt(() => request(new SetPartnerShareInTimelineStore(), { ownerId: share.ownerId, inTimeline }), inTimeline ? `${share.owner?.name ?? "Their"} photos are in your timeline` : "Out of your timeline")) reload();
  }
  async function leave(share) {
    const ok = await confirmAction({ title: `Stop seeing ${share.owner?.name ?? "their"} photos?`, message: "They’d have to share with you again for you to see them.", confirmLabel: "Stop seeing them", danger: true });
    if (ok && (await attempt(() => request(new LeavePartnerShareStore(), { ownerId: share.ownerId })))) reload();
  }

  // ---- Links ----
  const urlOf = (link) => `${location.origin}/s/${link.token}`;
  async function copy(link) {
    try { await navigator.clipboard.writeText(urlOf(link)); toast("Link copied", "success"); }
    catch { toast("Couldn’t copy; open the link and copy it from there.", "error"); }
  }
  async function removeLink(link) {
    const ok = await confirmAction({ title: "Delete this link?", message: "Anyone who has it can’t open it any more.", confirmLabel: "Delete link", danger: true });
    if (ok && (await attempt(() => request(new DeletePhotoShareLinkStore(), { id: link.id }), "Link deleted"))) reload();
  }
  const date = (value) => new Date(value).toLocaleDateString(undefined, { dateStyle: "medium" });
</script>

<svelte:head><title>Sharing · Photos · NoFlex</title></svelte:head>

<div class="page">
  <PhotosHeader title="Sharing" back="phone" subtitle="Your partner, albums shared with you, and your links" />
  {#if error && !sharing}
    <State kind="error" title="Sharing couldn’t load" message={error} action={reload} />
  {:else if !sharing}
    <div class="stack" aria-busy="true">{#each Array(3) as _}<div class="skeleton block"></div>{/each}</div>
  {:else}
    <section class="panel">
      <div class="head"><span class="panel-icon"><Heart size={20} /></span><div><h2>Partner sharing</h2><p>Share your library, or only photos of people you choose, with one person on this server. It stays yours, on your storage; they choose whether it joins their timeline.</p></div></div>
      {#if outgoing}
        <div class="row-line">
          <span class="avatar" aria-hidden="true">{(outgoing.partner?.name ?? "?").slice(0, 1).toUpperCase()}</span>
          <div class="grow"><strong>{outgoing.partner?.name ?? "Someone"}</strong><small>{outgoing.peopleOnly ? `Sees photos of ${namesOf(outgoing)}` : "Sees your photos"}{outgoing.since ? ` you took from ${date(outgoing.since)}` : ""}{outgoing.inTimeline ? " · in their timeline" : ""}{outgoing.shareLocation ? " · with location" : ""}</small></div>
          <label class="check" title="They see where photos were taken, on the map and in what they download"><input type="checkbox" class="switch" checked={outgoing.shareLocation} onchange={(event) => setLocation(event.currentTarget.checked)} />Include location</label>
          <button class="btn sm" type="button" onclick={startEditing} aria-expanded={editingPeople}>Choose people</button>
          <button class="btn sm danger" type="button" onclick={stop}>Stop sharing</button>
        </div>
        {#if editingPeople}
          <div class="people-edit">
            <p class="quiet">Only photos with someone you pick in are shared. Pick nobody to share all of it.</p>
            <PeoplePicker bind:selected={editPeople} />
            <div class="row"><button class="btn sm" type="button" onclick={() => (editingPeople = false)}>Cancel</button><button class="btn sm primary" type="button" disabled={busy} onclick={savePeople}>Save</button></div>
          </div>
        {/if}
      {:else if app.photos.libraryId}
        <form class="share" onsubmit={share}>
          <label class="field grow">Their username<input bind:value={partner} autocomplete="off" autocapitalize="none" spellcheck="false" required placeholder="On this server" /></label>
          <label class="field">From<input type="date" bind:value={fromDate} /><small>Empty shares all of it</small></label>
          <button class="btn primary" disabled={busy || !partner.trim() || (onlyPeople && !people.length)}>Share</button>
          <label class="check only"><input type="checkbox" class="switch" bind:checked={onlyPeople} />Only photos of certain people</label>
          <label class="check only"><input type="checkbox" class="switch" bind:checked={withLocation} />Include location<small>They see where photos were taken; off, it’s left out of everything they get</small></label>
          {#if onlyPeople}<div class="people-edit"><PeoplePicker bind:selected={people} /></div>{/if}
        </form>
      {:else}
        <p class="quiet">You need a Photos library of your own to share it.</p>
      {/if}
      {#each incoming as share (share.ownerId)}
        <div class="row-line">
          <span class="avatar" aria-hidden="true">{(share.owner?.name ?? "?").slice(0, 1).toUpperCase()}</span>
          <div class="grow"><a href={`/photos/partners/${share.ownerId}`}><strong>{share.owner?.name ?? "Someone"}</strong></a><small>Shares {share.since ? `what they took from ${date(share.since)}` : "their library"} with you{share.shareLocation ? "" : ", without where photos were taken"}</small></div>
          <label class="check"><input type="checkbox" class="switch" checked={share.inTimeline} onchange={(event) => merge(share, event.currentTarget.checked)} />In my timeline</label>
          <a class="btn sm" href={`/photos/partners/${share.ownerId}`}>View</a>
          <button class="btn sm ghost" type="button" onclick={() => leave(share)}>Remove</button>
        </div>
      {/each}
    </section>

    {#if sharedWithMe.length}
      <section><h2 class="title">Shared with you</h2><div class="grid">{#each sharedWithMe as album (album.id)}<AlbumCard {album} onchanged={reload} />{/each}</div></section>
    {/if}
    {#if sharedByMe.length}
      <section><h2 class="title">You share</h2><div class="grid">{#each sharedByMe as album (album.id)}<AlbumCard {album} onchanged={reload} />{/each}</div></section>
    {/if}

    <section>
      <h2 class="title">Your links</h2>
      {#if links.length}
        <ul class="links">
          {#each links as link (link.id)}
            <li>
              <span class="panel-icon"><LinkSimple size={18} /></span>
              <div class="grow">
                <strong>{link.album?.title ?? link.title ?? `${link.itemCount} ${link.itemCount === 1 ? "photo" : "photos"}`}</strong>
                <small>{link.itemCount} {link.itemCount === 1 ? "item" : "items"} · {link.expiresAt ? `until ${date(link.expiresAt)}` : "no expiry"}{link.allowDownload ? " · saving allowed" : ""}{#if link.hasPassword} · <LockSimple size={12} /> password{/if}</small>
              </div>
              <button class="icon-btn" type="button" aria-label="Copy the link" onclick={() => copy(link)}><Copy /></button>
              <button class="icon-btn" type="button" aria-label="Delete the link" onclick={() => removeLink(link)}><Trash /></button>
            </li>
          {/each}
        </ul>
      {:else}
        <p class="quiet">No links. Pick photos on the timeline, or open an album, to share by link.</p>
      {/if}
    </section>
  {/if}
</div>

<style>
  .stack .skeleton.block { height: 140px; border-radius: var(--r-l); }
  section + section { margin-top: 36px; }
  .head { display: flex; gap: 14px; margin-bottom: 16px; }
  .head h2 { font-size: 1.05rem; font-weight: 650; }
  .head p { color: var(--text-2); font-size: 0.9rem; margin-top: 4px; max-width: 70ch; }
  .title { font-size: 1.05rem; font-weight: 650; margin-bottom: 14px; }
  .share { display: flex; gap: 10px; align-items: flex-start; flex-wrap: wrap; }
  .share .btn { margin-top: 24px; }
  .grow { flex: 1; min-width: 160px; display: grid; gap: 2px; }
  .row-line { display: flex; align-items: center; gap: 12px; flex-wrap: wrap; padding: 12px 0; border-top: 1px solid var(--line); }
  .row-line:first-of-type { border-top: 0; }
  small { color: var(--text-3); font-size: 0.82rem; }
  .quiet { color: var(--text-3); font-size: 0.88rem; }
  .grid { display: grid; grid-template-columns: repeat(auto-fill, minmax(180px, 1fr)); gap: 22px 18px; }
  .links { list-style: none; margin: 0; padding: 0; display: grid; gap: 8px; }
  .links li { display: flex; align-items: center; gap: 12px; padding: 12px 14px; border-radius: var(--r); background: var(--surface); border: 1px solid var(--line); }
  .links small { display: inline-flex; align-items: center; gap: 4px; flex-wrap: wrap; }
  @media (max-width: 759px) { .grid { grid-template-columns: repeat(2, minmax(0, 1fr)); gap: 16px 12px; } }
  .only { flex-basis: 100%; }
  .people-edit { display: grid; gap: 10px; flex-basis: 100%; padding: 12px 0 4px; }
  .people-edit .row { display: flex; gap: 8px; justify-content: flex-end; }
</style>
