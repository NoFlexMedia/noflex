<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script module>
  /** A policy as the form edits it: quotas as text, blank for none. */
  export const formOf = (policy) => ({ ...policy, movieQuota: policy.movieQuota == null ? "" : String(policy.movieQuota), seriesQuota: policy.seriesQuota == null ? "" : String(policy.seriesQuota), quotaDays: String(policy.quotaDays) });
  export const quota = (text) => (String(text ?? "").trim() === "" ? null : Math.max(0, Math.round(Number(text))));
</script>

<script>
  import Compass from "phosphor-svelte/lib/Compass";
  import Users from "phosphor-svelte/lib/Users";
  import { AcquisitionConnectionsStore, RequestSettingsStore, SetRequestSettingsStore } from "$houdini";
  import { choices, regionName } from "$lib/discoverFilter.svelte.js";
  import { request } from "$lib/graphql.js";
  import { listed } from "$lib/format.js";
  import { loadDiscovery } from "$lib/requests.svelte.js";
  import { attempt } from "$lib/ui.svelte.js";
  import State from "$components/State.svelte";
  import Select from "$components/ui/Select.svelte";
  import PolicyFields, { SWITCHES } from "./PolicyFields.svelte";

  let form = $state(null);
  let error = $state("");
  let saving = $state(false);

  function load() {
    error = "";
    request(new RequestSettingsStore()).then((data) => {
      const settings = data.requestSettings;
      form = { discoveryEnabled: settings.discoveryEnabled, discoveryRegion: settings.discoveryRegion, requestsEnabled: settings.requestsEnabled, mirrorUpstream: settings.mirrorUpstream, defaults: formOf(settings.defaults) };
    }, (cause) => { error = cause.message; });
  }
  $effect(() => { load(); });

  // The services whose own requests can be brought in, by their plugins' names.
  let mirroring = $state.raw([]);
  $effect(() => {
    request(new AcquisitionConnectionsStore(), { fresh: false }).then((data) => {
      mirroring = [...new Set(data.acquisitionConnections.filter((c) => c.capabilities.includes("MIRROR")).map((c) => c.pluginName))];
    }, () => {});
  });

  // The provider lists its regions only once discovery is on: until then
  // nothing reaches it, this list included.
  let regions = $state.raw([]);
  let regionsOn = $state(false);
  function loadRegions() {
    choices("MOVIE", "REGION").then((list) => { regions = list; regionsOn = true; }, () => { regionsOn = false; });
  }
  $effect(() => { loadRegions(); });
  let regionItems = $derived(regions.length ? regions.map((region) => ({ value: region.id, label: region.name })) : form ? [{ value: form.discoveryRegion, label: regionName(form.discoveryRegion) }] : []);

  async function save(event) {
    event.preventDefault();
    const d = form.defaults;
    const defaults = { ...Object.fromEntries(SWITCHES.map((field) => [field.key, !!d[field.key]])), unlimited: !!d.unlimited, movieQuota: quota(d.movieQuota), seriesQuota: quota(d.seriesQuota), quotaDays: Math.max(1, quota(d.quotaDays) ?? 7) };
    saving = true;
    const result = await attempt(() => request(new SetRequestSettingsStore(), { input: { discoveryEnabled: form.discoveryEnabled, discoveryRegion: form.discoveryRegion, requestsEnabled: form.requestsEnabled, mirrorUpstream: form.mirrorUpstream, defaults } }), "Request settings saved");
    saving = false;
    if (result) { void loadDiscovery(); if (!regionsOn) loadRegions(); }
  }
</script>

{#if error}
  <State kind="error" title="Request settings didn’t load" message={error} action={load} />
{:else if !form}
  <div class="panel" aria-busy="true"><div class="skeleton head"></div>{#each Array(4) as _}<div class="skeleton line"></div>{/each}</div>
{:else}
  <form class="stack" onsubmit={save}>
    <section class="panel">
      <header class="panel-head">
        <span class="panel-icon"><Compass size={19} /></span>
        <div><h2>Discovery and requests</h2><p>Whether viewers see titles outside the library, and may ask for them.</p></div>
      </header>
      <div class="toggles">
        <label class="toggle"><input type="checkbox" class="switch" bind:checked={form.discoveryEnabled} /><span><strong>Discover</strong><small>Browsing it sends what viewers look at and search for to the discovery provider, so it’s off until you turn it on.</small></span></label>
        <div class="region">
          <span><strong>Region</strong><small>{regionsOn ? "Where Discover looks for what’s coming soon and in cinemas, and which streaming services it offers." : "Where Discover looks for what’s coming soon and in cinemas, and which streaming services it offers. The provider’s list of regions loads once Discover is on and saved."}</small></span>
          <Select label="Discovery region" bind:value={form.discoveryRegion} items={regionItems} disabled={!regionsOn} />
        </div>
        <label class="toggle"><input type="checkbox" class="switch" bind:checked={form.requestsEnabled} /><span><strong>Requests</strong><small>Let viewers ask for titles, which the routes hand to your services.</small></span></label>
        <label class="toggle"><input type="checkbox" class="switch" bind:checked={form.mirrorUpstream} /><span><strong>{mirroring.length ? `Bring in requests made in ${listed(mirroring, "or")}` : "Bring in requests made in the services"}</strong><small>{mirroring.length ? "Requests made in the service itself join the approval queue here." : "Requests made in a connected service with requests of its own join the approval queue here."}</small></span></label>
      </div>
    </section>

    <section class="panel">
      <header class="panel-head">
        <span class="panel-icon"><Users size={19} /></span>
        <div><h2>What everyone may do</h2><p>The default for every user. Change it for one person from their menu in Users.</p></div>
      </header>
      <PolicyFields bind:policy={form.defaults} />
    </section>

    <div class="form-actions"><button class="btn primary" disabled={saving}>{#if saving}<span class="spinner sm"></span>{/if}Save settings</button></div>
  </form>
{/if}

<style>
  .toggles { display: grid; gap: 16px; }
  .region { display: grid; grid-template-columns: 1fr minmax(180px, 240px); align-items: center; gap: 12px 20px; padding-left: 52px; }
  .region span { display: grid; gap: 3px; }
  .region strong { font-size: 0.92rem; font-weight: 600; }
  .region small { color: var(--text-3); font-size: 0.82rem; line-height: 1.4; }
  @media (max-width: 640px) { .region { grid-template-columns: 1fr; padding-left: 0; } }
  .skeleton.head { height: 38px; width: 50%; margin-bottom: 22px; border-radius: 11px; }
  .skeleton.line { height: 18px; margin-top: 14px; border-radius: 6px; }
</style>
