<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script>
  import ArrowDown from "phosphor-svelte/lib/ArrowDown";
  import ArrowUp from "phosphor-svelte/lib/ArrowUp";
  import CheckCircle from "phosphor-svelte/lib/CheckCircle";
  import FileVideo from "phosphor-svelte/lib/FileVideo";
  import GearSix from "phosphor-svelte/lib/GearSix";
  import Key from "phosphor-svelte/lib/Key";
  import MagnifyingGlass from "phosphor-svelte/lib/MagnifyingGlass";
  import Plug from "phosphor-svelte/lib/Plug";
  import Sparkle from "phosphor-svelte/lib/Sparkle";
  import { untrack } from "svelte";
  import { flip } from "svelte/animate";
  import { graphql } from "$houdini";
  import { fetchQuery, refetch } from "$lib/graphql.js";
  import { attempt, motionMs } from "$lib/ui.svelte.js";
  import ProviderLogo from "$components/ProviderLogo.svelte";
  import State from "$components/State.svelte";
  import Chip from "$components/ui/Chip.svelte";
  import PluginSettings from "$components/admin/PluginSettings.svelte";
  import Learn from "../Learn.svelte";
  import Step from "../Step.svelte";

  /**
   * The plugins that came with the server, by what each does for it, the
   * keys any of them still need, and which source wins for each kind of
   * title. `admin` is the page's Admin store.
   */
  let { admin, setNav: claimed } = $props();
  // Kept from mount: read later, the prop would hand out the next step's setter.
  const setNav = untrack(() => claimed);

  // A plugin shows once, under the first of its hooks listed here.
  const ROLES = [
    { title: "Details and artwork", body: "Identify each title and bring its synopsis, cast, posters and backdrops.", hooks: ["METADATA", "IMAGE", "RATINGS"] },
    { title: "Subtitles", body: "Find subtitles in the languages people ask for.", hooks: ["SUBTITLE"] },
    { title: "Skipping intros and credits", body: "Say where intros, recaps and credits are.", hooks: ["SEGMENTS"] },
    { title: "Discover and requests", body: "Show what’s outside your library, and hand requests to services that fetch it.", hooks: ["DISCOVERY", "ACQUISITION"] },
    { title: "Search and Photos", body: "Models and maps behind search, faces and places.", hooks: ["EMBEDDER", "ANALYSIS_PROVIDER", "MAP_TILES"] },
    { title: "Sign-in and accounts", body: "Sign in with another service, or link accounts to sync watch history.", hooks: ["AUTH", "USER_LINK", "EVENT_CONSUMER"] },
  ];

  let plugins = $derived($admin.data?.plugins ?? []);
  let credits = $derived(new Map(($admin.data?.providerAttributions ?? []).map((credit) => [credit.provider, credit])));
  let groups = $derived.by(() => {
    const placed = new Set();
    const out = ROLES.map((role) => {
      const members = plugins.filter((plugin) => !placed.has(plugin.id) && plugin.hooks.some((hook) => role.hooks.includes(hook)));
      for (const plugin of members) placed.add(plugin.id);
      return { ...role, plugins: members };
    });
    const rest = plugins.filter((plugin) => !placed.has(plugin.id));
    if (rest.length) out.push({ title: "Everything else", body: "Automation and other extras.", hooks: [], plugins: rest });
    return out.filter((group) => group.plugins.length);
  });

  // A required setting with nothing set and no default is a key it still needs.
  const missing = (plugin) => plugin.settings.filter((setting) => setting.required && !setting.isSet && setting.default == null);
  let needing = $derived(plugins.filter((plugin) => missing(plugin).length));

  let settingsId = $state(null);
  let settingsOpen = $state(false);
  let settingsPlugin = $derived(plugins.find((plugin) => plugin.id === settingsId) ?? null);
  function configure(plugin) { settingsId = plugin.id; settingsOpen = true; }

  // ---- Which source wins ---------------------------------------------------
  const KINDS = [
    { value: "MOVIE", label: "Films" },
    { value: "SERIES", label: "Shows" },
    { value: "ALBUM", label: "Music" },
    { value: "BOOK", label: "Books" },
    { value: "AUDIO_BOOK", label: "Audiobooks" },
  ];
  const setOverride = graphql(`
    mutation SetupMetadataOrder($plugin: String!, $hook: HookKind!, $kind: WorkKindFilter!, $priority: Int!) {
      setPluginOverride(pluginId: $plugin, hook: $hook, workKind: $kind, priority: $priority) { pluginId hook workKind priority adminSet }
    }
  `);
  // The order the server asks sources in, for each kind, as it resolves it.
  const ranking = graphql(`
    query SetupProviderRanking @cache(policy: NetworkOnly) {
      MOVIE: providerRanking(hook: METADATA, workKind: MOVIE) { pluginId priority }
      SERIES: providerRanking(hook: METADATA, workKind: SERIES) { pluginId priority }
      ALBUM: providerRanking(hook: METADATA, workKind: ALBUM) { pluginId priority }
      BOOK: providerRanking(hook: METADATA, workKind: BOOK) { pluginId priority }
      AUDIO_BOOK: providerRanking(hook: METADATA, workKind: AUDIO_BOOK) { pluginId priority }
    }
  `);
  $effect(() => { fetchQuery(ranking); });
  const name = (id) => plugins.find((plugin) => plugin.id === id)?.displayName ?? id;
  // Only kinds with a choice to make: two or more sources.
  let tables = $derived(KINDS.map((kind) => ({ ...kind, rows: $ranking.data?.[kind.value] ?? [] })).filter((table) => table.rows.length > 1));
  let orders = $state({});
  $effect(() => {
    const next = {};
    const kept = untrack(() => orders);
    for (const table of tables) next[table.value] = kept[table.value] ?? table.rows.map((row) => row.pluginId);
    orders = next;
  });
  let dirty = $derived(tables.some((table) => table.rows.map((row) => row.pluginId).join() !== (orders[table.value] ?? []).join()));

  function move(kind, index, by) {
    const list = [...orders[kind]];
    const [id] = list.splice(index, 1);
    list.splice(index + by, 0, id);
    orders = { ...orders, [kind]: list };
  }

  // Higher wins; spaced so a later hand edit can slot one in between.
  async function saveOrder() {
    for (const table of tables) {
      const order = orders[table.value];
      if (table.rows.map((row) => row.pluginId).join() === order.join()) continue;
      for (const [index, plugin] of order.entries()) {
        const done = await attempt(() => setOverride.mutate({ plugin, hook: "METADATA", kind: table.value, priority: (order.length - index) * 100 }));
        if (!done) return true;
      }
    }
    await refetch(ranking);
  }
  $effect(() => setNav({ label: dirty ? "Save order and continue" : "Continue", action: dirty ? saveOrder : null }));
</script>

<Step eyebrow="Before your media arrives" title="Where details come from" lead="NoFlex identifies a title from its file and folder names, then asks plugins for everything else: posters, synopses, cast, subtitles. These came with the server. Most work as they are; a few need a free key from the service they ask." wide>
  {#if !$admin.data}
    <div class="s-grid">{#each Array(4) as _}<div class="skeleton card"></div>{/each}</div>
  {:else if !plugins.length}
    <State compact icon={Plug} title="No plugins loaded" message="Without one, titles keep the names of their files. Put .wasm plugins in the server’s plugin folder and they load on their own." />
  {:else}
    {#if needing.length}
      <p class="s-note warn"><Key size={16} /><span>{needing.length === 1 ? `${needing[0].displayName} needs` : `${needing.length} plugins need`} a key before {needing.length === 1 ? "it does" : "they do"} anything. It’s free from the service, and stays on this server.</span></p>
    {/if}
    {#each groups as group, g (group.title)}
      <section class="s-section">
        <h2>{group.title}</h2>
        <p>{group.body}</p>
        <ul class="plugins">
          {#each group.plugins as plugin, index (plugin.id)}
            {@const credit = credits.get(plugin.id)}
            {@const needs = missing(plugin)}
            <li class="s-card" class:attention={needs.length} style:--i={g * 3 + index}>
              <div class="s-card-head">
                <span class="s-icon logo" class:mark={credit?.logoUrl}>{#if credit?.logoUrl}<ProviderLogo {credit} height={20} />{:else}<Plug size={18} />{/if}</span>
                <div><h3>{plugin.displayName}</h3><small>v{plugin.version}{#if plugin.author} · {plugin.author}{/if}</small></div>
              </div>
              <div class="foot">
                {#if needs.length}
                  <span class="s-status warn"><Key size={14} />Needs {needs.map((setting) => setting.label).join(", ")}</span>
                {:else if plugin.connectionSchema && !plugin.connections.length}
                  <span class="s-status">Connected on Discover and requests</span>
                {:else}
                  <span class="s-status ok"><CheckCircle size={14} weight="fill" />Ready</span>
                {/if}
                <span class="spacer"></span>
                {#if plugin.settings.length}<button class="btn sm {needs.length ? 'primary' : 'ghost'}" onclick={() => configure(plugin)}><GearSix size={14} />{needs.length ? "Add key" : "Settings"}</button>{/if}
              </div>
            </li>
          {/each}
        </ul>
      </section>
    {/each}

    {#if tables.length}
      <section class="s-section">
        <h2>Which source wins</h2>
        <p>When more than one plugin knows a title, the one on top supplies its details, and the next is asked only if it doesn’t know it. Libraries can still name their own order.</p>
        <div class="orders">
          {#each tables as table (table.value)}
            <div class="order">
              <p class="eyebrow">{table.label}</p>
              <ol>
                {#each orders[table.value] ?? [] as id, index (id)}
                  <li animate:flip={{ duration: motionMs(320) }}>
                    <span class="rank tabular">{index + 1}</span>
                    <span class="who">{name(id)}</span>
                    {#if index === 0}<span class="first"><Chip label="First" tone="progress" /></span>{/if}
                    <button class="icon-btn sm" aria-label="Move {name(id)} up" disabled={index === 0} onclick={() => move(table.value, index, -1)}><ArrowUp size={14} /></button>
                    <button class="icon-btn sm" aria-label="Move {name(id)} down" disabled={index === orders[table.value].length - 1} onclick={() => move(table.value, index, 1)}><ArrowDown size={14} /></button>
                  </li>
                {/each}
              </ol>
            </div>
          {/each}
        </div>
      </section>
    {/if}
  {/if}

  <Learn title="How a title gets its details">
    {#snippet figure()}
      <div class="flow">
        <div class="flow-node"><FileVideo size={18} /><strong>The file</strong>Dune (2021).mkv</div>
        <span class="flow-link"></span>
        <div class="flow-node lit"><MagnifyingGlass size={18} /><strong>Matched</strong>by name and year</div>
        <span class="flow-link" style:--d="0.7s"></span>
        <div class="flow-node"><Sparkle size={18} /><strong>Filled in</strong>poster, cast, story</div>
      </div>
    {/snippet}
    <p>A scan reads each file’s name, its folder and what’s inside it (length, tracks, any IDs it carries). From that it asks the first source for a match, and fills the title in from it.</p>
    <p><strong>Names help most.</strong> “Film Name (Year)” for films and “Show Name/Season 01/S01E01” for episodes match almost every time. A title that matches wrongly can be fixed from its page with Identify.</p>
    <p>Plugins run in a sandbox on this server and reach only the services they name. Nothing about your library is shared beyond what a match needs: a title and a year.</p>
  </Learn>
</Step>

<PluginSettings bind:open={settingsOpen} plugin={settingsPlugin} />

<style>
  .skeleton.card { height: 110px; border-radius: var(--r-l); }
  .plugins { display: grid; grid-template-columns: repeat(auto-fill, minmax(min(100%, 280px), 1fr)); gap: 10px; margin: 0; padding: 0; list-style: none; }
  .plugins li { animation: fade-up var(--t-slow) var(--ease-out) both; animation-delay: calc(min(var(--i), var(--stagger-cap)) * var(--stagger-step)); }
  .logo.mark { width: auto; min-width: 40px; padding: 0 8px; background: var(--logo-mid); }
  .foot { display: flex; align-items: center; gap: 8px; min-height: 32px; }
  .orders { display: grid; grid-template-columns: repeat(auto-fill, minmax(min(100%, 340px), 1fr)); gap: 12px; }
  .order { display: grid; grid-template-columns: minmax(0, 1fr); gap: 10px; padding: 14px; border-radius: var(--r-l); border: 1px solid var(--line); background: var(--surface); }
  .order ol { display: grid; grid-template-columns: minmax(0, 1fr); gap: 6px; margin: 0; padding: 0; list-style: none; }
  .order li { display: flex; align-items: center; gap: 10px; padding: 6px 6px 6px 10px; border-radius: var(--r-s); background: var(--surface-2); }
  .rank { width: 16px; color: var(--text-3); font-size: 0.8rem; font-weight: 650; }
  /* A long name gives way before the badge and the arrows do. */
  .who { flex: 1; min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; font-size: 0.9rem; font-weight: 600; }
  .first { display: inline-flex; flex: none; }
  .order li .icon-btn { flex: none; }
  @media (prefers-reduced-motion: reduce) { .plugins li { animation: none; } }
</style>
