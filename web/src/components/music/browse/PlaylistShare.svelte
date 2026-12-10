<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script>
  import X from "phosphor-svelte/lib/X";
  import { PlaylistShareContactsStore } from "$houdini";
  import { fetchQuery } from "$lib/graphql.js";
  import { sharePlaylist, unsharePlaylist } from "$lib/music/playlists.js";
  import { attempt, confirmAction } from "$lib/ui.svelte.js";
  import Avatar from "$components/Avatar.svelte";
  import PeoplePicker from "$components/PeoplePicker.svelte";
  import Dialog from "$components/ui/Dialog.svelte";
  import Select from "$components/ui/Select.svelte";

  /**
   * Who a playlist of the viewer's is shared with, and how (DESIGN.md Music,
   * Playlists can be shared): each person with Can listen or Can edit and a
   * remove; a new one from the people the viewer shares with already, or
   * through `PeoplePicker`. `playlist` is `MusicPlaylist`'s; `onchanged()`
   * follows a change.
   */
  let { open = $bindable(false), playlist, onchanged = null } = $props();

  const ACCESS = [
    { value: "listen", label: "Can listen", hint: "Play it and save a copy" },
    { value: "edit", label: "Can edit", hint: "Add, remove and reorder its tracks" },
  ];
  let shares = $derived(playlist?.shares ?? []);
  let access = $state("listen");
  let busy = $state(false);

  const contactsStore = new PlaylistShareContactsStore();
  $effect(() => { if (open) fetchQuery(contactsStore); });
  // Who has it already, its owner among them.
  let have = $derived([playlist?.owner?.id, ...shares.map((share) => share.person.id)].filter(Boolean));
  let contacts = $derived(($contactsStore.data?.playlistShareContacts ?? []).filter((person) => !have.includes(person.id)));

  async function add(who) {
    busy = true;
    const done = await attempt(() => sharePlaylist(playlist.id, who, access === "edit"), "Shared");
    busy = false;
    if (done === null) return false;
    onchanged?.();
    return true;
  }
  async function setAccess(share, next) {
    if (await attempt(() => sharePlaylist(playlist.id, { userId: share.person.id }, next === "edit")) !== null) onchanged?.();
  }
  async function remove(share) {
    const ok = await confirmAction({ title: `Stop sharing with ${share.person.name}?`, message: "It leaves their playlists. Anything they saved a copy of stays theirs.", confirmLabel: "Stop sharing", danger: true });
    if (ok && (await attempt(() => unsharePlaylist(playlist.id, share.person.id))) !== null) onchanged?.();
  }
</script>

<Dialog bind:open title="Share “{playlist?.title ?? ''}”" description="People on this server you share with can listen, or edit its tracks too. Only you rename, delete or share it." variant="sheet" width={480}>
  <PeoplePicker {open} exclude={have} {busy} onpick={add}>
    {#snippet beside()}<div class="field">Access<Select bind:value={access} items={ACCESS} label="Access" /></div>{/snippet}
  </PeoplePicker>

  {#if contacts.length}
    <p class="label">People you share with</p>
    <ul class="contacts" aria-label="People you share with">
      {#each contacts as person (person.id)}
        <li><button type="button" class="contact" disabled={busy} onclick={() => add({ userId: person.id })} aria-label="Share with {person.name}"><Avatar user={person} size={44} /><small>{person.name}</small></button></li>
      {/each}
    </ul>
  {/if}

  <p class="label">Shared with</p>
  {#if shares.length}
    <ul class="members">
      {#each shares as share (share.person.id)}
        <li>
          <Avatar user={share.person} size={34} />
          <span class="who"><strong>{share.person.name}</strong></span>
          <span class="role"><Select value={share.canEdit ? "edit" : "listen"} items={ACCESS} label="{share.person.name}’s access" onchange={(next) => setAccess(share, next)} /></span>
          <button class="icon-btn sm" type="button" aria-label="Stop sharing with {share.person.name}" onclick={() => remove(share)}><X size={17} /></button>
        </li>
      {/each}
    </ul>
  {:else}
    <p class="none">Nobody yet.</p>
  {/if}
</Dialog>

<style>
  .label { margin: 4px 0 8px; color: var(--text-3); font-size: 0.76rem; font-weight: 650; letter-spacing: 0.06em; text-transform: uppercase; }
  .contacts { display: flex; flex-wrap: wrap; gap: 6px; margin: 0 0 16px; padding: 0; list-style: none; }
  .contact { display: grid; justify-items: center; gap: 4px; width: 76px; padding: 6px 2px; border-radius: var(--r); color: var(--text-2); transition: background var(--t) var(--ease-out); }
  .contact:hover { background: var(--surface-2); color: var(--text); }
  .contact small { font-size: 0.76rem; max-width: 100%; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .members { list-style: none; margin: 0; padding: 0; display: grid; gap: 6px; }
  .members li { display: flex; align-items: center; gap: 12px; padding: 6px 0; }
  .who { display: grid; flex: 1; min-width: 0; }
  .who strong { font-weight: 600; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .role { flex: none; width: 140px; }
  .none { color: var(--text-3); font-size: 0.88rem; }
</style>
