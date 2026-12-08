<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script>
  import Check from "phosphor-svelte/lib/Check";
  import Copy from "phosphor-svelte/lib/Copy";
  import DownloadSimple from "phosphor-svelte/lib/DownloadSimple";
  import Globe from "phosphor-svelte/lib/Globe";
  import HouseLine from "phosphor-svelte/lib/HouseLine";
  import LinkSimple from "phosphor-svelte/lib/LinkSimple";
  import UserPlus from "phosphor-svelte/lib/UserPlus";
  import { graphql } from "$houdini";
  import { app } from "$lib/session.svelte.js";
  import { attempt } from "$lib/ui.svelte.js";
  import Chip from "$components/ui/Chip.svelte";
  import Learn from "../Learn.svelte";
  import Step from "../Step.svelte";

  // Who else uses this server, and what they may take away with them.

  const setDownloads = graphql(`
    mutation SetupDownloadsAllowed($allowed: Boolean!) { setDownloadsAllowed(allowed: $allowed) }
  `);
  async function changeDownloads(event) {
    const allowed = event.currentTarget.checked;
    if (await attempt(() => setDownloads.mutate({ allowed }), allowed ? "Downloads allowed" : "Downloads turned off")) app.server = { ...app.server, downloadsAllowed: allowed };
    else event.currentTarget.checked = !allowed;
  }

  const createInvite = graphql(`
    mutation SetupInvite($libraries: [ID!]!, $days: Int!, $uses: Int!) { createInvite(libraryIds: $libraries, expiresInDays: $days, maxUses: $uses) { token } }
  `);
  let libraries = $derived(app.libraries.filter((library) => library.kind !== "PHOTOS"));
  // Everything to start with; an invite for one library is a deliberate narrowing.
  let picked = $state(null);
  let chosen = $derived(picked ?? libraries.map((library) => library.id));
  const toggle = (id) => { picked = chosen.includes(id) ? chosen.filter((each) => each !== id) : [...chosen, id]; };
  let link = $state("");
  let making = $state(false);
  let copied = $state(false);

  async function invite() {
    making = true;
    const result = await attempt(() => createInvite.mutate({ libraries: chosen, days: 7, uses: 1 }));
    making = false;
    if (result) link = `${location.origin}/invite#${result.data.createInvite.token}`;
  }
  async function copy() {
    try { await navigator.clipboard.writeText(link); copied = true; setTimeout(() => (copied = false), 1600); } catch { /* the field stays selectable */ }
  }
</script>

<Step eyebrow="Who it’s for" title="Sharing" lead="Everyone who watches gets their own account: their own history, Watchlist and recommendations, and, if you allow it, their own photos. You decide which libraries each person sees." wide>
  <section class="s-card invite">
    <div class="s-card-head"><span class="s-icon on"><UserPlus size={20} /></span><div><h3>Invite someone</h3><small>A link that makes one account, good for a week</small></div></div>
    {#if libraries.length}
      <div class="libs" role="group" aria-label="Libraries they’ll see">
        {#each libraries as library (library.id)}
          <Chip label={library.name} size="regular" selected={chosen.includes(library.id)} onclick={() => toggle(library.id)} />
        {/each}
      </div>
    {:else}
      <p>Add a library first, and the invite can share it.</p>
    {/if}
    {#if link}
      <div class="link">
        <input class="input mono" readonly value={link} onfocus={(event) => event.currentTarget.select()} aria-label="Invite link" />
        <button class="btn primary" onclick={copy}>{#if copied}<Check size={15} />Copied{:else}<Copy size={15} />Copy{/if}</button>
      </div>
      <p>Shown once. Send it however you like; whoever opens it first picks their own name and password.</p>
    {:else}
      <div class="s-actions"><button class="btn" disabled={making || !chosen.length} onclick={invite}>{#if making}<span class="spinner sm"></span>{:else}<LinkSimple size={15} />{/if}Make an invite link</button></div>
    {/if}
  </section>

  <label class="s-toggle">
    <input type="checkbox" class="switch" checked={app.server?.downloadsAllowed ?? true} onchange={changeDownloads} />
    <span><strong><DownloadSimple size={15} /> Allow downloads</strong><small>People can keep copies on their phones and tablets to watch offline, as the apps make room for. Streaming isn’t affected either way.</small></span>
  </label>

  <p class="s-sub">Accounts can also be made by hand, and limited by ratings, bitrate and more, in Administration → Users.</p>

  <Learn title="Watching away from home">
    {#snippet figure()}
      <div class="flow">
        <div class="flow-node"><HouseLine size={18} /><strong>At home</strong>straight to the server</div>
        <span class="flow-link"></span>
        <div class="flow-node lit"><strong>NoFlex</strong></div>
        <span class="flow-link" style:--d="0.7s"></span>
        <div class="flow-node"><Globe size={18} /><strong>Away</strong>through your public address</div>
      </div>
    {/snippet}
    <p>At home, the apps find the server on your network and play from it directly, at full speed.</p>
    <p>Away, they reach it at its public address: usually a domain name pointed at your home, behind a reverse proxy that adds HTTPS. Set the address as <code>public_url</code> in the server’s configuration, and invite links and the apps use it.</p>
    <p>Where the connection is slow, the server converts video to fit it, so watching from a hotel works the same, just a little softer.</p>
  </Learn>
</Step>

<style>
  .invite { max-width: 720px; }
  .libs { display: flex; flex-wrap: wrap; gap: 6px; }
  .link { display: flex; gap: 8px; animation: fade-up var(--t-slow) var(--ease-out); }
  .link input { flex: 1; min-width: 0; }
  .mono { font-family: ui-monospace, "SF Mono", Menlo, monospace; font-size: 0.84rem; }
  .s-toggle { max-width: 720px; }
  strong :global(svg) { vertical-align: -2px; margin-right: 2px; }
  code { font-size: 0.82em; color: var(--text); }
</style>
