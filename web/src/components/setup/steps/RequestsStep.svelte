<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script>
  import { untrack } from "svelte";
  import Books from "phosphor-svelte/lib/Books";
  import CheckCircle from "phosphor-svelte/lib/CheckCircle";
  import Compass from "phosphor-svelte/lib/Compass";
  import DownloadSimple from "phosphor-svelte/lib/DownloadSimple";
  import HandPointing from "phosphor-svelte/lib/HandPointing";
  import Lightning from "phosphor-svelte/lib/Lightning";
  import PlugsConnected from "phosphor-svelte/lib/PlugsConnected";
  import Stamp from "phosphor-svelte/lib/Stamp";
  import { RequestSettingsStore, SetRequestSettingsStore } from "$houdini";
  import { request } from "$lib/graphql.js";
  import { loadDiscovery } from "$lib/requests.svelte.js";
  import { attempt } from "$lib/ui.svelte.js";
  import ProviderLogo from "$components/ProviderLogo.svelte";
  import { formOf, quota } from "$components/admin/requests/RequestSettings.svelte";
  import { SWITCHES } from "$components/admin/requests/PolicyFields.svelte";
  import PluginConnections from "$components/admin/PluginConnections.svelte";
  import Choices from "$components/ui/Choices.svelte";
  import Learn from "../Learn.svelte";
  import Step from "../Step.svelte";

  /**
   * Whether people see titles outside the library and may ask for them, and
   * the services that fetch what's asked for. `admin` is the page's Admin store.
   */
  let { admin, setNav: claimed } = $props();
  // Kept from mount: read later, the prop would hand out the next step's setter.
  const setNav = untrack(() => claimed);

  let loaded = $state(null);
  let error = $state("");
  let reach = $state("library");
  let approval = $state("review");
  $effect(() => {
    request(new RequestSettingsStore()).then((data) => {
      const settings = data.requestSettings;
      loaded = { ...settings, defaults: formOf(settings.defaults) };
      reach = settings.requestsEnabled ? "request" : settings.discoveryEnabled ? "browse" : "library";
      approval = settings.defaults.autoApproveMovies && settings.defaults.autoApproveSeries ? "auto" : "review";
    }, (cause) => { error = cause.message; });
  });

  async function save() {
    const d = { ...loaded.defaults, autoApproveMovies: approval === "auto", autoApproveSeries: approval === "auto" };
    const defaults = { ...Object.fromEntries(SWITCHES.map((field) => [field.key, !!d[field.key]])), unlimited: !!d.unlimited, movieQuota: quota(d.movieQuota), seriesQuota: quota(d.seriesQuota), quotaDays: Math.max(1, quota(d.quotaDays) ?? 7) };
    const input = { discoveryEnabled: reach !== "library", discoveryRegion: loaded.discoveryRegion, requestsEnabled: reach === "request", mirrorUpstream: loaded.mirrorUpstream, defaults };
    if (!(await attempt(() => request(new SetRequestSettingsStore(), { input }), "Discover and requests saved"))) return true;
    void loadDiscovery();
  }
  let changed = $derived(!!loaded && (reach !== (loaded.requestsEnabled ? "request" : loaded.discoveryEnabled ? "browse" : "library") || (reach === "request" && (approval === "auto") !== (loaded.defaults.autoApproveMovies && loaded.defaults.autoApproveSeries))));
  $effect(() => setNav({ label: changed ? "Save and continue" : "Continue", action: changed ? save : null }));

  // Services that take requests and are set up by connecting to them.
  let services = $derived(($admin.data?.plugins ?? []).filter((plugin) => plugin.hooks.includes("ACQUISITION") && plugin.connectionSchema));
  let credits = $derived(new Map(($admin.data?.providerAttributions ?? []).map((credit) => [credit.provider, credit])));
  let connectingId = $state(null);
  let connectingOpen = $state(false);
  let connecting = $derived(services.find((plugin) => plugin.id === connectingId) ?? null);
</script>

<Step eyebrow="Beyond your library" title="Discover and requests" lead="NoFlex can show what’s out there (new releases, what’s in cinemas, what a cast member did next) and let people ask for it. With a download service connected, an approved request arrives in the library on its own." wide>
  {#if error}
    <p class="s-note warn">{error}</p>
  {:else if !loaded}
    <div class="skeleton block"></div>
  {:else}
    <Choices bind:value={reach} label="What people see outside the library" items={[
      { value: "library", title: "Just the library", body: "Nothing outside what you have. Nothing is asked of any outside service.", icon: Books },
      { value: "browse", title: "Browse what’s out there", body: "A Discover page of titles you don’t have, without asking for them.", icon: Compass },
      { value: "request", title: "Browse and request", body: "People can ask for what they find, and you decide what’s fetched.", icon: HandPointing, note: services.length ? "Recommended" : undefined },
    ]} />

    {#if reach === "request"}
      <section class="s-section">
        <h2>Approving requests</h2>
        <Choices bind:value={approval} label="Approving requests" columns={2} items={[
          { value: "review", title: "I approve each one", body: "Requests wait in Administration → Requests, and people see where theirs stands.", icon: Stamp },
          { value: "auto", title: "Straight through", body: "Films and series go to the service as soon as they’re asked for. 4K still waits for you.", icon: Lightning },
        ]} />
        <p class="s-sub">This is the default for everyone; you can give one person more or less from their menu in Users, with limits per week.</p>
      </section>
    {/if}

    {#if reach !== "library"}
      <section class="s-section">
        <h2>Services that fetch</h2>
        {#if services.length}
          <p>Connect the services that find and download what’s asked for, such as Radarr for films and Sonarr for series. Each needs its address and API key, from its Settings → General.</p>
          <ul class="services">
            {#each services as plugin, index (plugin.id)}
              {@const credit = credits.get(plugin.id)}
              <li class="s-card" class:good={plugin.connections.length} style:--i={index}>
                <div class="s-card-head">
                  <span class="s-icon logo" class:mark={credit?.logoUrl}>{#if credit?.logoUrl}<ProviderLogo {credit} height={20} />{:else}<DownloadSimple size={18} />{/if}</span>
                  <div><h3>{plugin.displayName}</h3><small>{plugin.connectionSchema.description ?? `Connect a ${plugin.connectionSchema.label.toLowerCase()}`}</small></div>
                </div>
                <div class="foot">
                  {#if plugin.connections.length}
                    <span class="s-status ok"><CheckCircle size={14} weight="fill" />{plugin.connections.map((connection) => connection.name).join(", ")}</span>
                  {:else}
                    <span class="s-status">Not connected</span>
                  {/if}
                  <span class="spacer"></span>
                  <button class="btn sm {plugin.connections.length ? 'ghost' : 'primary'}" onclick={() => { connectingId = plugin.id; connectingOpen = true; }}><PlugsConnected size={14} />{plugin.connections.length ? "Manage" : "Connect"}</button>
                </div>
              </li>
            {/each}
          </ul>
        {:else}
          <p class="s-note">No plugin here fetches media. Discover still works, and requests wait in Administration → Requests for you to act on by hand.</p>
        {/if}
      </section>
    {/if}
  {/if}

  <Learn title="What happens to a request">
    {#snippet figure()}
      <div class="flow">
        <div class="flow-node"><HandPointing size={18} /><strong>Asked for</strong>from Discover</div>
        <span class="flow-link"></span>
        <div class="flow-node"><Stamp size={18} /><strong>Approved</strong>by you, or at once</div>
        <span class="flow-link" style:--d="0.5s"></span>
        <div class="flow-node lit"><DownloadSimple size={18} /><strong>Fetched</strong>by the service</div>
        <span class="flow-link" style:--d="1s"></span>
        <div class="flow-node"><Books size={18} /><strong>In the library</strong>found by the scan</div>
      </div>
    {/snippet}
    <p>Each request is followed from start to end, and the person who asked sees where it stands: approved, searching, downloading, then <strong>available</strong>, with a notification when it lands.</p>
    <p>With several services (a 4K Radarr beside the usual one, say), <strong>routes</strong> in Administration → Requests decide which takes what. With one per kind, there’s nothing to set.</p>
    <p><strong>Discover asks an outside service</strong> what’s out there, which means what people browse reaches it. That’s why it’s off until you turn it on.</p>
  </Learn>
</Step>

<PluginConnections bind:open={connectingOpen} plugin={connecting} />

<style>
  .skeleton.block { height: 160px; }
  .services { display: grid; grid-template-columns: repeat(auto-fill, minmax(min(100%, 300px), 1fr)); gap: 10px; margin: 0; padding: 0; list-style: none; }
  .services li { animation: fade-up var(--t-slow) var(--ease-out) both; animation-delay: calc(var(--i) * var(--stagger-step)); }
  .logo.mark { width: auto; min-width: 40px; padding: 0 8px; background: var(--logo-mid); }
  .foot { display: flex; align-items: center; gap: 8px; min-height: 32px; }
</style>
