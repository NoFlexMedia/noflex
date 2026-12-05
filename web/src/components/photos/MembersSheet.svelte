<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script>
  import UserPlus from "phosphor-svelte/lib/UserPlus";
  import X from "phosphor-svelte/lib/X";
  import { AddPhotoAlbumMemberStore, RemovePhotoAlbumMemberStore, SetPhotoAlbumMemberRoleStore } from "$houdini";
  import { request } from "$lib/graphql.js";
  import { attempt, confirmAction } from "$lib/ui.svelte.js";
  import Dialog from "$components/ui/Dialog.svelte";
  import Select from "$components/ui/Select.svelte";

  /**
   * Who an album (`album`, a `PhotoAlbumPage` album) is shared with. Its
   * owner invites people on this server by their username, which they have
   * to know: nobody's account is listed. `onchanged()` follows any change.
   */
  let { open = $bindable(false), album, onchanged = null } = $props();

  const ROLES = [
    { value: "VIEWER", label: "Can view" },
    { value: "CONTRIBUTOR", label: "Can add" },
  ];
  let owner = $derived(album?.access === "OWNER");
  let username = $state("");
  let role = $state("VIEWER");
  let busy = $state(false);

  async function invite(event) {
    event.preventDefault();
    busy = true;
    const added = await attempt(() => request(new AddPhotoAlbumMemberStore(), { id: album.id, username: username.trim(), role }));
    busy = false;
    if (!added) return;
    username = "";
    onchanged?.();
  }

  async function setRole(member, next) {
    if (await attempt(() => request(new SetPhotoAlbumMemberRoleStore(), { id: album.id, userId: member.userId, role: next }))) onchanged?.();
  }

  async function remove(member) {
    const ok = await confirmAction({
      title: `Take ${member.name ?? "them"} off this album?`,
      message: "They stop seeing it, and the photos they added leave it. Their photos stay in their own library.",
      confirmLabel: "Take off",
      danger: true,
    });
    if (ok && (await attempt(() => request(new RemovePhotoAlbumMemberStore(), { id: album.id, userId: member.userId })))) onchanged?.();
  }
</script>

<Dialog bind:open title="Shared with" description={owner ? "People on this server see this album once you add them. Anyone you let add can put their own photos in, which stay on their storage." : null} variant="sheet" width={460}>
  {#if owner}
    <form class="invite" onsubmit={invite}>
      <label class="field grow">Username<input bind:value={username} autocomplete="off" autocapitalize="none" spellcheck="false" placeholder="Their username on this server" required /></label>
      <div class="field">Role<Select bind:value={role} items={ROLES} label="Role" /></div>
      <button class="btn primary" disabled={busy || !username.trim()}><UserPlus size={18} />Add</button>
    </form>
  {/if}
  <ul class="members">
    <li>
      <span class="avatar" aria-hidden="true">{(album?.owner?.name ?? "?").slice(0, 1).toUpperCase()}</span>
      <span class="who"><strong>{album?.owner?.name ?? "Someone"}</strong><small>Owner</small></span>
    </li>
    {#each album?.members ?? [] as member (member.userId)}
      <li>
        <span class="avatar" aria-hidden="true">{(member.name ?? "?").slice(0, 1).toUpperCase()}</span>
        <span class="who"><strong>{member.name ?? "Someone who left"}</strong>{#if !owner}<small>{member.role === "CONTRIBUTOR" ? "Can add" : "Can view"}</small>{/if}</span>
        {#if owner}
          <span class="role"><Select value={member.role} items={ROLES} label={`${member.name}’s role`} onchange={(next) => setRole(member, next)} /></span>
          <button class="icon-btn sm" type="button" aria-label={`Take ${member.name} off`} onclick={() => remove(member)}><X size={17} /></button>
        {/if}
      </li>
    {/each}
  </ul>
  {#if !album?.members?.length}<p class="none">{owner ? "Nobody else yet." : "Only you and its owner."}</p>{/if}
</Dialog>

<style>
  .invite { display: flex; gap: 10px; align-items: flex-end; flex-wrap: wrap; margin-bottom: 20px; }
  .grow { flex: 1; min-width: 180px; }
  .members { list-style: none; margin: 0; padding: 0; display: grid; gap: 6px; }
  .members li { display: flex; align-items: center; gap: 12px; padding: 8px 0; }
  .who { display: grid; gap: 2px; flex: 1; min-width: 0; }
  .who strong { font-weight: 600; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .who small { color: var(--text-3); font-size: 0.8rem; }
  .role { flex: none; width: 128px; }
  .none { color: var(--text-3); font-size: 0.88rem; margin-top: 8px; }
</style>
