<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script>
  import Check from "phosphor-svelte/lib/Check";
  import Copy from "phosphor-svelte/lib/Copy";
  import Devices from "phosphor-svelte/lib/Devices";
  import FolderOpen from "phosphor-svelte/lib/FolderOpen";
  import Gear from "phosphor-svelte/lib/Gear";
  import HardDrives from "phosphor-svelte/lib/HardDrives";
  import Lock from "phosphor-svelte/lib/Lock";
  import ShareNetwork from "phosphor-svelte/lib/ShareNetwork";
  import Stack from "phosphor-svelte/lib/Stack";
  import WarningCircle from "phosphor-svelte/lib/WarningCircle";
  import DownloadSimple from "phosphor-svelte/lib/DownloadSimple";
  import { graphql } from "$houdini";
  import { app } from "$lib/session.svelte.js";
  import { attempt } from "$lib/ui.svelte.js";
  import { fetchQuery, refetch } from "$lib/graphql.js";
  import { ago } from "$components/account/relative.js";
  import Chip from "$components/ui/Chip.svelte";
  import { size, stamp, uptime } from "./status/fmt.js";
  import { liveStatus, useLiveStatus } from "./status/live.svelte.js";
  import DatabaseEncryption from "./DatabaseEncryption.svelte";
  import StorageFolders from "./StorageFolders.svelte";

  $effect(() => useLiveStatus());

  const setDownloads = graphql(`
    mutation SetDownloadsAllowed($allowed: Boolean!) { setDownloadsAllowed(allowed: $allowed) }
  `);
  async function changeDownloads(event) {
    const allowed = event.currentTarget.checked;
    const result = await attempt(() => setDownloads.mutate({ allowed }), allowed ? "Downloads allowed" : "Downloads turned off");
    // A failure leaves the switch showing what the server still says.
    if (result) app.server = { ...app.server, downloadsAllowed: allowed };
    else event.target.checked = !allowed;
  }

  const localUrls = graphql(`
    query AdminLocalUrls { localUrlSettings { urls overridden defaultUrls } }
  `);
  const saveLocal = graphql(`
    mutation SetLocalUrls($urls: [String!]) { setLocalUrls(urls: $urls) { urls overridden defaultUrls } }
  `);
  $effect(() => { fetchQuery(localUrls); });
  let local = $derived($localUrls.data?.localUrlSettings);
  // One URL a line; blank falls back to the server's configuration.
  let localDraft = $state("");
  let savingLocal = $state(false);
  $effect(() => { if (local) localDraft = local.overridden ? local.urls.join("\n") : ""; });
  async function saveLocalUrls(event, urls) {
    event.preventDefault();
    savingLocal = true;
    urls ??= localDraft.split(/[\s,]+/).filter(Boolean);
    if (await attempt(() => saveLocal.mutate({ urls: urls.length ? urls : null }), urls.length ? "Local URLs saved" : "Local URLs left to the configuration")) refetch(localUrls);
    savingLocal = false;
  }

  let s = $derived(liveStatus.status);
  let filter = $state("");
  let config = $derived.by(() => {
    const needle = filter.trim().toLowerCase();
    const rows = s?.server.config ?? [];
    return needle ? rows.filter((row) => row.key.toLowerCase().includes(needle) || (row.value ?? "").toLowerCase().includes(needle)) : rows;
  });
  let redacted = $derived((s?.server.config ?? []).filter((row) => row.redacted).length);
  let copied = $state(false);

  async function copyConfig() {
    const text = (s?.server.config ?? []).map((row) => `${row.key} = ${row.value ?? "(unset)"}`).join("\n");
    try { await navigator.clipboard.writeText(text); copied = true; setTimeout(() => (copied = false), 1600); } catch { /* clipboard denied */ }
  }
</script>

{#if !s}
  <div class="diag"><div class="diag-cols">{#each Array(2) as _}<div class="panel skeleton tall"></div>{/each}</div><div class="panel skeleton tall"></div></div>
{:else}
  {@const db = s.server.database}
  <div class="diag">
    <section class="panel dense">
      <header class="panel-head">
        <span class="panel-icon"><DownloadSimple size={18} /></span>
        <div><h2>Downloads</h2><p>Whether people signed in here, or linked from another server, can keep copies on their devices. Streaming isn’t affected, and copies already on a device stay there.</p></div>
        <span class="spacer"></span>
        <label class="toggle"><input type="checkbox" class="switch" aria-label="Allow downloads" checked={app.server?.downloadsAllowed ?? true} onchange={changeDownloads} /><span><strong>Allow downloads</strong></span></label>
      </header>
    </section>

    {#if local}
      <section class="panel dense">
        <header class="panel-head">
          <span class="panel-icon"><ShareNetwork size={18} /></span>
          <div class="grow"><h2>Local network</h2><p>Where apps on the server’s own network play from, rather than going out through the router to the public address and back. Each is tried in order, and used only if it answers as this server.</p></div>
        </header>
        <form class="local-form" onsubmit={saveLocalUrls}>
          <label class="field">Local URLs<textarea class="mono" bind:value={localDraft} rows="3" placeholder={local.defaultUrls.join("\n") || "http://192.168.1.10:28793"} spellcheck="false" autocomplete="off"></textarea>
            <small>One a line: a scheme, host and port alone. Left blank, {local.defaultUrls.length ? "apps use the configuration’s, shown faded" : "apps get none: the configuration lists none, and the server listens where they can’t reach it, as behind a reverse proxy"}. Saved here, they replace the configuration’s <code>local_urls</code> at once.</small>
          </label>
          <div class="local-actions">
            <button class="btn sm primary" disabled={savingLocal}>{#if savingLocal}<span class="spinner sm"></span>{/if}Save</button>
            {#if local.overridden}<button type="button" class="btn sm ghost" disabled={savingLocal} onclick={(event) => saveLocalUrls(event, [])}>Use the configuration’s</button>{/if}
          </div>
        </form>
      </section>
    {/if}

    <section class="panel dense">
      <header class="panel-head">
        <span class="panel-icon"><FolderOpen size={18} /></span>
        <div class="grow"><h2>Storage</h2><p>Where NoFlex keeps its data and caches. A folder set by the server’s environment or a read-only config file, as on NixOS, is changed where the server is deployed.</p></div>
      </header>
      <StorageFolders />
    </section>

    <section class="panel dense">
      <header class="panel-head">
        <span class="panel-icon"><Lock size={18} /></span>
        <div class="grow"><h2>Encryption</h2><p>Whether the database is encrypted on disk under <code>database.key</code>. Media is never touched; encrypted photos keep their own key, backed up in Photos.</p></div>
      </header>
      <DatabaseEncryption />
    </section>

    <div class="diag-cols">
      <section class="panel dense">
        <header class="panel-head">
          <span class="panel-icon"><HardDrives size={18} /></span>
          <div><h2>NoFlex {s.server.version}</h2><p>Up {uptime(s.server.uptimeSeconds)} · started {stamp(s.server.startedAt)}</p></div>
        </header>
        <dl class="kv wide">
          <div><dt>Listening on</dt><dd class="mono">{s.server.bind}</dd></div>
          <div><dt>Public URL</dt><dd class="mono">{s.server.publicUrl ?? "not set"}</dd></div>
          <div class="full"><dt>Data folder</dt><dd class="mono">{s.server.dataDir}</dd></div>
          <div class="full"><dt>Cache folder</dt><dd class="mono">{s.server.cacheDir}</dd></div>
          {#if app.server}<div><dt>Server name</dt><dd>{app.server.name}</dd></div>{/if}
        </dl>
      </section>

      <section class="panel dense">
        <header class="panel-head">
          <span class="panel-icon"><Stack size={18} /></span>
          <div><h2>Database</h2><p>{db.backend || "Storage"} engine {db.engineVersion}</p></div>
          <span class="spacer"></span>
          <Chip label={db.error ? "Unreachable" : db.healthy ? "Healthy" : "Unhealthy"} tone={db.healthy && !db.error ? "success" : "danger"} />
        </header>
        {#if db.error}<p class="error"><WarningCircle size={14} />{db.error}</p>{/if}
        <dl class="kv">
          <div><dt>Schema version</dt><dd>{db.schemaVersion}</dd></div>
          <div><dt>Database file</dt><dd>{size(db.sizeBytes)}</dd></div>
          <div><dt>Write-ahead log</dt><dd>{size(db.walSizeBytes)}</dd></div>
          <div class="full"><dt>Path</dt><dd class="mono">{db.path ?? "—"}</dd></div>
          {#if db.notes.length}<div class="full"><dt>Notes</dt><dd>{db.notes.join(" · ")}</dd></div>{/if}
        </dl>
      </section>

      <section class="panel dense">
        <header class="panel-head">
          <span class="panel-icon"><Devices size={18} /></span>
          <div><h2>Host</h2><p>{s.host.hostname ?? "Unknown host"}</p></div>
        </header>
        <dl class="kv">
          <div><dt>OS</dt><dd>{s.host.osVersion ?? s.host.osName ?? "—"}</dd></div>
          <div><dt>Kernel</dt><dd class="mono">{s.host.kernelVersion ?? "—"}</dd></div>
          <div><dt>Architecture</dt><dd class="mono">{s.host.arch}</dd></div>
          <div><dt>Booted</dt><dd title={stamp(s.host.bootedAt)}>{ago(s.host.bootedAt)}</dd></div>
        </dl>
      </section>
    </div>

    <section class="panel dense">
      <header class="panel-head">
        <span class="panel-icon"><Gear size={18} /></span>
        <div><h2>Configuration</h2><p>The resolved config — files plus <code>NOFLEX_*</code> overrides. {redacted ? `${redacted} secret-looking ${redacted === 1 ? "value is" : "values are"} hidden.` : "Secret-looking values are hidden."}</p></div>
        <span class="spacer"></span>
        <input class="input search-input" type="search" placeholder="Filter keys or values" bind:value={filter} aria-label="Filter configuration" />
        <button class="btn ghost sm" onclick={copyConfig}>{#if copied}<Check size={14} />{:else}<Copy size={14} />{/if}{copied ? "Copied" : "Copy"}</button>
      </header>
      <div class="dtable-wrap">
        <table class="dtable config cards">
          <thead><tr><th scope="col">Key</th><th scope="col">Value</th></tr></thead>
          <tbody>
            {#each config as row (row.key)}
              <tr>
                <td class="mono key span-all">{row.key}</td>
                <td class="mono wrap span-all">{#if row.redacted}<Chip label="hidden" tone="warning" icon={Lock} />{:else if row.value == null}<span class="faint">unset</span>{:else if row.value === ""}<span class="faint">empty</span>{:else}{row.value}{/if}</td>
              </tr>
            {:else}
              <tr><td colspan="2" class="faint span-all">No keys match.</td></tr>
            {/each}
          </tbody>
        </table>
      </div>
    </section>
  </div>
{/if}

<style>
  .tall { height: 220px; }
  .grow { flex: 1; min-width: 0; }
  .error { display: flex; align-items: center; gap: 8px; color: var(--danger); font-size: 0.86rem; margin-bottom: 12px; }
  .local-form { display: grid; gap: 12px; }
  .local-actions { display: flex; gap: 8px; }
  .config .key { color: var(--text); white-space: nowrap; width: 1%; padding-right: 24px; }
  .config td { padding-block: 6px; }
  @media (max-width: 560px) {
    .config.cards tr { gap: 2px; padding-block: 8px; }
    .config .key { width: auto; padding-right: 0; white-space: normal; }
    .panel-head .search-input { flex: 1 1 0; width: auto !important; min-width: 0; }
  }
</style>
