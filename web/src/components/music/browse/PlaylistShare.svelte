<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script>
  import MagnifyingGlass from "phosphor-svelte/lib/MagnifyingGlass";
  import Plus from "phosphor-svelte/lib/Plus";
  import UserPlus from "phosphor-svelte/lib/UserPlus";
  import X from "phosphor-svelte/lib/X";
  import { PlaylistShareContactsStore, ShareDirectoryStore } from "$houdini";
  import { fetchQuery, request } from "$lib/graphql.js";
  import { sharePlaylist, unsharePlaylist } from "$lib/music/playlists.js";
  import { app } from "$lib/session.svelte.js";
  import { attempt, confirmAction } from "$lib/ui.svelte.js";
  import Avatar from "$components/Avatar.svelte";
  import Dialog from "$components/ui/Dialog.svelte";
  import Select from "$components/ui/Select.svelte";
  import VoiceButton from "$components/ui/VoiceButton.svelte";

  /**
   * Who a playlist of the viewer's is shared with, and how (DESIGN.md Music,
   * Playlists can be shared): each person with Can listen or Can edit and a
   * remove; a new one from the people the viewer shares with already, and
   * by the exact username they sign in with, or, for a viewer an administrator
   * lets see who's on the server (`canBrowsePeople`), by searching everyone's
   * names. `playlist` is `MusicPlaylist`'s; `onchanged()` follows a change.
   */
  let { open = $bindable(false), playlist, onchanged = null } = $props();

  const ACCESS = [
    { value: "listen", label: "Can listen", hint: "Play it and save a copy" },
    { value: "edit", label: "Can edit", hint: "Add, remove and reorder its tracks" },
  ];
  let shares = $derived(playlist?.shares ?? []);
  let username = $state("");
  let access = $state("listen");
  let busy = $state(false);

  const contactsStore = new PlaylistShareContactsStore();
  $effect(() => { if (open) fetchQuery(contactsStore); });
  const offered = (person) => person.id !== playlist?.owner?.id && !shares.some((share) => share.person.id === person.id);
  let contacts = $derived(($contactsStore.data?.playlistShareContacts ?? []).filter(offered));

  // Everyone on the server, as the viewer types, when they may see who's on it.
  let browses = $derived(app.viewer?.canBrowsePeople ?? false);
  let found = $state([]);
  let searching = $state(false);
  let timer;
  $effect(() => {
    if (!open || !browses) return;
    const text = username.trim();
    clearTimeout(timer);
    timer = setTimeout(async () => {
      searching = true;
      try {
        const data = await request(new ShareDirectoryStore(), { text });
        if (username.trim() === text) found = data.shareDirectory;
      } catch { found = []; } finally { searching = false; }
    }, text ? 180 : 0);
  });
  let people = $derived(found.filter(offered));

  async function add(who) {
    busy = true;
    const done = await attempt(() => sharePlaylist(playlist.id, who, access === "edit"), "Shared");
    busy = false;
    if (done === null) return false;
    onchanged?.();
    return true;
  }
  async function invite(event) {
    event.preventDefault();
    if (!username.trim()) return;
    // Enter on a search that found one person shares with them.
    const who = browses && people.length === 1 ? { userId: people[0].id } : { username: username.trim() };
    if (await add(who)) username = "";
  }
  async function pick(person) {
    if (await add({ userId: person.id })) username = "";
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
  {#if browses}
    <form class="invite" onsubmit={invite}>
      <label class="field grow">Find someone<span class="with-voice"><input bind:value={username} autocomplete="off" autocapitalize="none" spellcheck="false" placeholder="Name or username" aria-controls="share-people" /><VoiceButton bind:value={username} label="Find someone" /></span></label>
      <div class="field">Access<Select bind:value={access} items={ACCESS} label="Access" /></div>
    </form>
    <ul class="people" id="share-people" aria-label="People on this server" aria-busy={searching}>
      {#each people as person (person.id)}
        <li><button type="button" class="person" disabled={busy} onclick={() => pick(person)} aria-label="Share with {person.name} ({person.username})">
          <Avatar user={person} size={36} />
          <span class="who"><strong>{person.name}</strong>{#if person.username !== person.name}<small>{person.username}</small>{/if}</span>
          <span class="add" aria-hidden="true"><Plus size={16} weight="bold" /></span>
        </button></li>
      {:else}
        {#if !searching}<li class="none">{username.trim() ? "Nobody here goes by that name." : "Nobody else to share with."}</li>{/if}
      {/each}
    </ul>
  {:else}
    <form class="invite" onsubmit={invite}>
      <label class="field grow">Username<span class="with-voice"><input bind:value={username} autocomplete="off" autocapitalize="none" spellcheck="false" placeholder="Their exact username" required /><VoiceButton bind:value={username} label="Username" /></span></label>
      <div class="field">Access<Select bind:value={access} items={ACCESS} label="Access" /></div>
      <button class="btn primary" disabled={busy || !username.trim()}><UserPlus size={18} />Share</button>
    </form>
  {/if}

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
  .invite { display: flex; gap: 10px; align-items: flex-end; flex-wrap: wrap; margin-bottom: 18px; }
  .grow { flex: 1; min-width: 180px; }
  .grow input { width: 100%; }
  .label { margin: 4px 0 8px; color: var(--text-3); font-size: 0.76rem; font-weight: 650; letter-spacing: 0.06em; text-transform: uppercase; }
  .contacts { display: flex; flex-wrap: wrap; gap: 6px; margin: 0 0 16px; padding: 0; list-style: none; }
  .contact { display: grid; justify-items: center; gap: 4px; width: 76px; padding: 6px 2px; border-radius: var(--r); color: var(--text-2); transition: background var(--t) var(--ease-out); }
  .contact:hover { background: var(--surface-2); color: var(--text); }
  .contact small { font-size: 0.76rem; max-width: 100%; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .people { display: grid; gap: 2px; max-height: 264px; overflow-y: auto; margin: -8px 0 16px; padding: 0; list-style: none; }
  .person { display: flex; align-items: center; gap: 12px; width: 100%; padding: 6px 8px; border-radius: var(--r-s); text-align: left; transition: background var(--t), transform var(--t-release) var(--ease-spring); }
  .person:hover:not(:disabled), .person:focus-visible { background: var(--surface-2); outline: none; }
  .person:active:not(:disabled) { transform: scale(var(--press)); transition-duration: var(--t), var(--t-press); }
  .person small { color: var(--text-3); font-size: 0.8rem; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .add { display: grid; place-items: center; flex: none; width: 32px; height: 32px; border-radius: 50%; color: var(--text-2); background: var(--surface-2); }
  .people .none { padding: 10px 8px; }
  .members { list-style: none; margin: 0; padding: 0; display: grid; gap: 6px; }
  .members li { display: flex; align-items: center; gap: 12px; padding: 6px 0; }
  .who { display: grid; flex: 1; min-width: 0; }
  .who strong { font-weight: 600; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .role { flex: none; width: 140px; }
  .none { color: var(--text-3); font-size: 0.88rem; }
</style>
