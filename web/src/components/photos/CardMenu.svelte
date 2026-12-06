<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script>
  import { DropdownMenu } from "bits-ui";
  import ArrowSquareOut from "phosphor-svelte/lib/ArrowSquareOut";
  import ArrowsMerge from "phosphor-svelte/lib/ArrowsMerge";
  import DownloadSimple from "phosphor-svelte/lib/DownloadSimple";
  import Eye from "phosphor-svelte/lib/Eye";
  import EyeSlash from "phosphor-svelte/lib/EyeSlash";
  import HardDrives from "phosphor-svelte/lib/HardDrives";
  import LinkSimple from "phosphor-svelte/lib/LinkSimple";
  import PencilSimple from "phosphor-svelte/lib/PencilSimple";
  import Plus from "phosphor-svelte/lib/Plus";
  import SignOut from "phosphor-svelte/lib/SignOut";
  import Trash from "phosphor-svelte/lib/Trash";
  import UsersThree from "phosphor-svelte/lib/UsersThree";
  import { goto } from "$app/navigation";
  import { DeletePhotoAlbumStore, PhotoAlbumPageStore, PhotoPeopleStore, RemovePhotoAlbumMemberStore, UpdatePhotoAlbumStore, graphql } from "$houdini";
  import { request } from "$lib/graphql.js";
  import { cardMenu } from "$lib/photos/cardMenu.svelte.js";
  import { Timeline } from "$lib/photos/timeline.svelte.js";
  import { app } from "$lib/session.svelte.js";
  import { attempt, confirmAction } from "$lib/ui.svelte.js";
  import Dialog from "$components/ui/Dialog.svelte";
  import AlbumFidelity from "./AlbumFidelity.svelte";
  import FaceCover from "./FaceCover.svelte";
  import LinkSheet from "./LinkSheet.svelte";
  import MembersSheet from "./MembersSheet.svelte";
  import { downloadPhotos } from "./download.js";

  /**
   * The menu every Photos card opens (`cardMenu`), as a menu beside its
   * kebab or the pointer, or a bottom sheet for a long press, and the sheets
   * its rows open: an album's sharing, links, storage and name, a person's
   * name and who to merge them into. Mounted once, by the Photos layout.
   * An album's rows are what the viewer's role there allows.
   */

  // Kept while the menu animates out, after the request that opened it is done with.
  let asked = $state(null);
  $effect(() => { if (cardMenu.open && cardMenu.request) asked = cardMenu.request; });
  let sheet = $derived(!!asked?.sheet);
  const menuOpen = () => cardMenu.open && !sheet;
  const sheetOpen = () => cardMenu.open && sheet;
  function setOpen(open) { if (!open) cardMenu.open = false; }

  let album = $derived(asked?.album ?? null);
  let cluster = $derived(asked?.cluster ?? null);
  const changed = (from) => from?.onchanged?.();

  // ---- An album ----
  // The card carries what a list shows; its sheets need the whole album, read when one opens.
  let full = $state(null);
  let albumFrom = $state(null);
  let membersOpen = $state(false);
  let linksOpen = $state(false);
  let fidelityOpen = $state(false);
  let renameOpen = $state(false);
  let form = $state({ title: "", description: "" });
  async function readAlbum(id) {
    const data = await attempt(() => request(new PhotoAlbumPageStore(), { id }));
    full = data?.photoAlbum ?? null;
    if (data && !full) changed(albumFrom);
    return full;
  }
  async function albumSheet(target, open) {
    albumFrom = asked;
    if (!(await readAlbum(target.id))) return;
    if (open === "rename") form = { title: full.title, description: full.description ?? "" };
    ({ members: () => (membersOpen = true), links: () => (linksOpen = true), fidelity: () => (fidelityOpen = true), rename: () => (renameOpen = true) })[open]();
  }
  async function albumChanged() {
    if (full) await readAlbum(full.id);
    changed(albumFrom);
  }
  async function saveAlbum(event) {
    event.preventDefault();
    const saved = await attempt(() => request(new UpdatePhotoAlbumStore(), { id: full.id, input: { title: form.title, description: form.description || null, coverWorkId: full.coverWorkId } }), "Album saved");
    if (saved) { renameOpen = false; changed(albumFrom); }
  }
  async function removeAlbum(target, from) {
    const ok = await confirmAction({ title: `Delete “${target.title}”?`, message: "The album goes for everyone it’s shared with, with its links. The photos stay in their owners’ libraries.", confirmLabel: "Delete album", danger: true });
    if (ok && (await attempt(() => request(new DeletePhotoAlbumStore(), { id: target.id }), "Album deleted"))) changed(from);
  }
  async function leaveAlbum(target, from) {
    const ok = await confirmAction({ title: `Leave “${target.title}”?`, message: "You stop seeing it, and any photos you added leave it. They stay in your library.", confirmLabel: "Leave", danger: true });
    if (ok && (await attempt(() => request(new RemovePhotoAlbumMemberStore(), { id: target.id, userId: app.viewer.id }), "You left the album"))) changed(from);
  }
  /** The whole album as one zip, after the same step every download takes. */
  async function downloadAlbum(target) {
    await attempt(async () => {
      const timeline = new Timeline({ album: target.id });
      await timeline.refresh();
      await Promise.all(timeline.months.map((month) => timeline.load(month.month)));
      const assets = timeline.assets;
      if (assets.length) await downloadPhotos({ workIds: assets.map((asset) => asset.workId) }, { others: assets.some((asset) => asset.ownerId !== app.viewer?.id) });
    });
  }

  function albumRows(target) {
    const owner = target.access === "OWNER";
    const rows = [{ icon: ArrowSquareOut, label: "Open", run: () => goto(`/photos/albums/${target.id}`) }];
    if (owner) {
      rows.push({ icon: UsersThree, label: "Share…", detail: target.memberCount ? `Shared with ${target.memberCount}` : null, run: () => albumSheet(target, "members") });
      rows.push({ icon: LinkSimple, label: "Get link…", run: () => albumSheet(target, "links") });
    }
    if (target.access !== "VIEWER") rows.push({ icon: Plus, label: "Add photos", run: () => goto(`/photos?addTo=${target.id}`) });
    if (owner) rows.push({ icon: PencilSimple, label: "Rename…", run: () => albumSheet(target, "rename") });
    if (target.itemCount) rows.push({ icon: DownloadSimple, label: "Download", run: () => downloadAlbum(target) });
    if (owner) rows.push({ icon: HardDrives, label: "Storage…", detail: "Keep its photos as originals or saver copies", run: () => albumSheet(target, "fidelity") });
    rows.push({ sep: true });
    const from = asked;
    if (owner) rows.push({ icon: Trash, label: "Delete album", danger: true, run: () => removeAlbum(target, from) });
    else rows.push({ icon: SignOut, label: "Leave album", danger: true, run: () => leaveAlbum(target, from) });
    return rows;
  }

  // ---- A person or pet ----
  const rename = graphql(`
    mutation RenameCluster($id: ID!, $name: String) { renamePhotoCluster(id: $id, name: $name) { ...PhotoClusterCard } }
  `);
  const hide = graphql(`
    mutation HideCluster($id: ID!, $hidden: Boolean!) { setPhotoClusterHidden(id: $id, hidden: $hidden) { ...PhotoClusterCard } }
  `);
  const merge = graphql(`
    mutation MergeCluster($into: ID!, $ids: [ID!]!) { mergePhotoClusters(into: $into, ids: $ids) { cluster { ...PhotoClusterCard } removedIds } }
  `);
  let subject = $state(null);
  let subjectFrom = $state(null);
  let nameOpen = $state(false);
  let name = $state("");
  let mergeOpen = $state(false);
  let others = $state(null);
  const nameOf = (target) => target.name ?? (target.kind === "PET" ? "this pet" : "this person");
  function startRename(target) {
    subject = target;
    subjectFrom = asked;
    name = target.name ?? "";
    nameOpen = true;
  }
  async function saveName(event) {
    event.preventDefault();
    const next = name.trim();
    const done = await attempt(() => rename.mutate({ id: subject.id, name: next || null }), next ? `Named ${next}` : "Name removed");
    if (done) nameOpen = false;
  }
  async function startMerge(target) {
    subject = target;
    subjectFrom = asked;
    others = null;
    mergeOpen = true;
    const data = await attempt(() => request(new PhotoPeopleStore()));
    const all = target.kind === "PET" ? data?.pets : data?.people;
    others = (all ?? []).filter((each) => each.id !== target.id && !each.hidden);
  }
  async function mergeInto(into) {
    const ok = await confirmAction({ title: `Merge ${nameOf(subject)} into ${nameOf(into)}?`, message: "Their faces move over, and they’re one from then on. It can’t be undone.", confirmLabel: "Merge" });
    if (!ok) return;
    const done = await attempt(() => merge.mutate({ into: into.id, ids: [subject.id] }), `Merged into ${into.name ?? (into.kind === "PET" ? "one pet" : "one person")}`);
    if (!done) return;
    mergeOpen = false;
    changed(subjectFrom);
  }

  function clusterRows(target) {
    const pet = target.kind === "PET";
    return [
      { icon: ArrowSquareOut, label: "Open", run: () => goto(`/photos/people/${target.id}`) },
      { icon: PencilSimple, label: target.name ? "Rename…" : "Add a name…", run: () => startRename(target) },
      target.hidden
        ? { icon: Eye, label: pet ? "Show in Pets" : "Show in People", run: () => attempt(() => hide.mutate({ id: target.id, hidden: false }), "Shown again") }
        : { icon: EyeSlash, label: pet ? "Hide from Pets" : "Hide from People", run: () => attempt(() => hide.mutate({ id: target.id, hidden: true }), "Hidden") },
      { icon: ArrowsMerge, label: "Merge into…", detail: pet ? "The same pet, found twice" : "The same person, found twice", run: () => startMerge(target) },
    ];
  }

  let heading = $derived(album ? album.title : cluster ? cluster.name ?? (cluster.kind === "PET" ? "Unnamed pet" : "Unnamed person") : "");
  let line = $derived(album
    ? `${album.itemCount} ${album.itemCount === 1 ? "item" : "items"}${album.access === "OWNER" ? "" : ` · ${album.owner?.name ?? "Shared"}’s`}`
    : cluster ? `${cluster.assetCount} ${cluster.assetCount === 1 ? "photo" : "photos"}` : "");
  let rows = $derived(album ? albumRows(album) : cluster ? clusterRows(cluster) : []);

  function choose(row) {
    cardMenu.open = false;
    row.run();
  }
</script>

{#snippet label(row)}
  {#if row.icon}<row.icon size={17} />{/if}
  <span>{row.label}{#if row.detail}<small class="detail">{row.detail}</small>{/if}</span>
{/snippet}

<DropdownMenu.Root bind:open={menuOpen, setOpen}>
  <DropdownMenu.Portal>
    <DropdownMenu.Content
      class="nf-menu card-menu"
      customAnchor={asked?.anchor}
      align={asked?.anchor instanceof Element ? "end" : "start"}
      sideOffset={6}
      collisionPadding={12}
      style="--menu-w: 260px"
      onCloseAutoFocus={(event) => { event.preventDefault(); asked?.returnTo?.focus({ preventScroll: true }); }}
    >
      {#if heading}
        <div class="head"><strong>{heading}</strong>{#if line}<small>{line}</small>{/if}</div>
        <div class="nf-menu-sep"></div>
      {/if}
      {#each rows as row, index (index)}
        {#if row.sep}<div class="nf-menu-sep"></div>
        {:else}<DropdownMenu.Item class="nf-menu-item {row.danger ? 'danger' : ''}" onSelect={() => choose(row)}>{@render label(row)}</DropdownMenu.Item>
        {/if}
      {/each}
    </DropdownMenu.Content>
  </DropdownMenu.Portal>
</DropdownMenu.Root>

<Dialog bind:open={sheetOpen, setOpen} variant="bottom" title={heading} description={line || null} width={560}>
  <div class="sheet-rows">
    {#each rows as row, index (index)}
      {#if row.sep}<div class="nf-menu-sep"></div>
      {:else}<button class="nf-menu-item" class:danger={row.danger} type="button" onclick={() => choose(row)}>{@render label(row)}</button>
      {/if}
    {/each}
  </div>
</Dialog>

{#if full}
  <MembersSheet bind:open={membersOpen} album={full} onchanged={albumChanged} />
  <LinkSheet bind:open={linksOpen} albumId={full.id} links={full.links} onchanged={albumChanged} />
  {#if full.access === "OWNER"}<AlbumFidelity bind:open={fidelityOpen} album={full} onsaved={albumChanged} />{/if}
{/if}

<Dialog bind:open={renameOpen} title="Album" width={460}>
  <form id="card-album-edit" class="form" onsubmit={saveAlbum}>
    <label class="field">Name<input bind:value={form.title} maxlength="200" required /></label>
    <label class="field">Description<textarea bind:value={form.description} maxlength="2000"></textarea></label>
  </form>
  {#snippet footer()}
    <button class="btn ghost" type="button" onclick={() => (renameOpen = false)}>Cancel</button>
    <button class="btn primary" form="card-album-edit" disabled={!form.title.trim()}>Save</button>
  {/snippet}
</Dialog>

<Dialog bind:open={nameOpen} title={subject?.kind === "PET" ? "Name this pet" : "Name this person"} description="Named, they can be found by name in search." width={420}>
  <form id="card-cluster-name" onsubmit={saveName}>
    <label class="field">Name<input bind:value={name} maxlength="100" placeholder={subject?.kind === "PET" ? "Their name" : "Their name"} /></label>
  </form>
  {#snippet footer()}
    <button class="btn ghost" type="button" onclick={() => (nameOpen = false)}>Cancel</button>
    <button class="btn primary" form="card-cluster-name">Save</button>
  {/snippet}
</Dialog>

<Dialog bind:open={mergeOpen} title={subject ? `Merge ${nameOf(subject)} into…` : "Merge into…"} description={subject?.kind === "PET" ? "Pick the pet they really are." : "Pick the person they really are."} width={520}>
  {#if !others}
    <div class="choices" aria-busy="true">{#each Array(4) as _}<div class="skeleton choice"></div>{/each}</div>
  {:else if !others.length}
    <p class="quiet">There’s no one else to merge {subject ? nameOf(subject) : "them"} into.</p>
  {:else}
    <div class="choices">
      {#each others as other (other.id)}
        <button class="choice" type="button" onclick={() => mergeInto(other)}>
          <FaceCover cover={other.cover} kind={other.kind} size={64} />
          <strong class:unnamed={!other.name}>{other.name ?? (other.kind === "PET" ? "Unnamed pet" : "Unnamed")}</strong>
          <small>{other.assetCount} {other.assetCount === 1 ? "photo" : "photos"}</small>
        </button>
      {/each}
    </div>
  {/if}
</Dialog>

<style>
  .head { display: grid; gap: 1px; padding: 8px 11px 7px; min-width: 0; }
  .head strong { font-size: 0.92rem; font-weight: 650; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
  .head small { color: var(--text-3); font-size: 0.78rem; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
  .sheet-rows { display: grid; }
  .sheet-rows .nf-menu-item { width: 100%; min-height: 48px; font-size: 0.96rem; text-align: left; }
  .sheet-rows .nf-menu-item:active { background: var(--surface-3); color: var(--text); }
  .form { display: grid; gap: 16px; }
  .choices { display: grid; grid-template-columns: repeat(auto-fill, minmax(104px, 1fr)); gap: 4px; max-height: min(60vh, 520px); overflow-y: auto; }
  .choice { display: grid; justify-items: center; gap: 4px; padding: 10px 4px; border-radius: var(--r); color: inherit; text-align: center; transition: background var(--t) var(--ease-out); }
  .choice:hover, .choice:focus-visible { background: var(--surface-2); }
  .choice strong { font-size: 0.86rem; max-width: 100%; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .choice strong.unnamed { color: var(--text-3); font-weight: 550; }
  .choice small { color: var(--text-3); font-size: 0.76rem; }
  .skeleton.choice { height: 116px; border-radius: var(--r); }
  .quiet { color: var(--text-3); }
</style>
