<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script>
  import Images from "phosphor-svelte/lib/Images";
  import LockSimple from "phosphor-svelte/lib/LockSimple";
  import LockSimpleOpen from "phosphor-svelte/lib/LockSimpleOpen";
  import { AdminPhotoUsageStore } from "$houdini";
  import { failure, fetchQuery, refetch } from "$lib/graphql.js";
  import Avatar from "$components/Avatar.svelte";
  import State from "$components/State.svelte";
  import Chip from "$components/ui/Chip.svelte";
  import Dialog from "$components/ui/Dialog.svelte";
  import PhotoFolderAttach from "./PhotoFolderAttach.svelte";
  import PhotoKeyBackup from "./PhotoKeyBackup.svelte";
  import PhotoModels from "./PhotoModels.svelte";
  import PhotoVideoPolicy from "./PhotoVideoPolicy.svelte";
  import RestrictionsSheet from "./RestrictionsSheet.svelte";
  import Meter from "./status/Meter.svelte";
  import { ratio, size } from "./status/fmt.js";

  /**
   * What each user's Photos library takes up, against their quota, and
   * the policy behind it. Bytes only: what's in a library is its owner's.
   */
  const usage = new AdminPhotoUsageStore();
  $effect(() => { fetchQuery(usage); });

  let rows = $derived($usage.data?.photoUsageByUser ?? []);
  let total = $derived(rows.reduce((sum, row) => sum + row.usage.storedBytes + row.usage.reservedBytes, 0));
  let libraries = $derived(rows.filter((row) => row.hasLibrary).length);
  let allowed = $derived(rows.filter((row) => row.canCreateLibrary).length);

  let editing = $state({ open: false, user: null });
  let folders = $state({ open: false, user: null, encrypted: null });
  let wasOpen = false;
  $effect(() => {
    // Policy edits change the quota column.
    if (wasOpen && !editing.open) refetch(usage);
    wasOpen = editing.open;
  });

  const used = (row) => row.usage.storedBytes + row.usage.reservedBytes;
</script>

<div class="diag">
  <div class="diag-bar">
    <Chip label="{size(total)} stored" />
    <Chip label="{libraries} {libraries === 1 ? 'library' : 'libraries'}" tone="success" />
    <Chip label="{allowed} may keep photos" />
  </div>

  {#if !$usage.data && failure($usage)}
    <State kind="error" title="Couldn’t read Photos usage" message={failure($usage)} action={() => refetch(usage)} />
  {:else if !$usage.data}
    <div class="panel skeleton usage-skel"></div>
  {:else if !allowed}
    <State icon={Images} title="Nobody keeps photos here yet" message="Let someone create their own Photos library from Users → Restrictions. Their photos stay private to them, administrators included." />
  {:else}
    <section class="panel dense">
      <header class="panel-head">
        <span class="panel-icon"><Images size={18} /></span>
        <div><h2>Usage by user</h2><p>Bytes each library takes up, uploads in flight included. What’s in a library is private to its owner.</p></div>
      </header>
      <div class="dtable-wrap">
        <table class="dtable cards">
          <thead><tr><th>User</th><th>Used</th><th class="quota">Quota</th><th>Originals</th><th>On disk</th><th></th></tr></thead>
          <tbody>
            {#each rows as row (row.user.id)}
              <tr>
                <td class="span-all"><span class="who"><Avatar user={row.user} size={28} /><span>{row.user.name}<small class="faint">@{row.user.username}</small></span></span></td>
                <td class="num">
                  {#if row.hasLibrary}{size(used(row))}{:else if row.canCreateLibrary}<span class="faint">No library yet</span>{:else}<span class="faint">Not allowed</span>{/if}
                </td>
                <td class="quota">
                  {#if row.quotaBytes != null}
                    <span class="bar"><Meter pct={ratio(used(row), row.quotaBytes)} thin label="Share of quota used" /><span class="tabular faint">{size(row.quotaBytes)}</span></span>
                  {:else}<span class="faint">No limit</span>{/if}
                </td>
                <td>{row.allowOriginal ? "Allowed" : "Storage saver only"}</td>
                <td>{#if row.encrypted == null}<span class="faint">{row.requireEncryption ? "Must encrypt" : "—"}</span>{:else if row.encrypted}<span class="mode"><LockSimple size={14} />Encrypted</span>{:else}<span class="mode faint"><LockSimpleOpen size={14} />Unencrypted</span>{/if}</td>
                <td class="num actions">
                  {#if row.hasLibrary}<button class="btn ghost sm" onclick={() => (folders = { open: true, user: row.user, encrypted: row.encrypted })}>Folders…</button>{/if}
                  <button class="btn ghost sm" onclick={() => (editing = { open: true, user: row.user })}>Policy…</button>
                </td>
              </tr>
            {/each}
          </tbody>
        </table>
      </div>
    </section>
  {/if}
</div>

<div class="keys"><PhotoVideoPolicy /></div>
<div class="keys"><PhotoModels /></div>
<div class="keys"><PhotoKeyBackup /></div>

<RestrictionsSheet bind:open={editing.open} user={editing.user} />
<Dialog bind:open={folders.open} title="Server folders for {folders.user?.name ?? ''}" description="Photos and videos already on the server, copied into this person’s library." variant="sheet" width={560}>
  {#if folders.user}<PhotoFolderAttach user={folders.user} encrypted={folders.encrypted} />{/if}
</Dialog>

<style>
  .usage-skel { height: 220px; }
  .keys { margin-top: 24px; }
  .actions { white-space: nowrap; }
  .mode { display: inline-flex; align-items: center; gap: 6px; white-space: nowrap; }
  .who { display: inline-flex; align-items: center; gap: 10px; }
  .who small { display: block; font-size: 0.78rem; }
  .bar { display: inline-flex; align-items: center; gap: 10px; min-width: 180px; }
  .bar :global(.meter) { flex: 1; }
</style>
