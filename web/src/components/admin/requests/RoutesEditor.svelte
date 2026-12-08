<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script>
  import ArrowDown from "phosphor-svelte/lib/ArrowDown";
  import ArrowsClockwise from "phosphor-svelte/lib/ArrowsClockwise";
  import ArrowUp from "phosphor-svelte/lib/ArrowUp";
  import Path from "phosphor-svelte/lib/Path";
  import PlugsConnected from "phosphor-svelte/lib/PlugsConnected";
  import Plus from "phosphor-svelte/lib/Plus";
  import Trash from "phosphor-svelte/lib/Trash";
  import Warning from "phosphor-svelte/lib/Warning";
  import { AcquisitionConnectionsStore, AcquisitionRoutesStore, SetAcquisitionRoutesStore } from "$houdini";
  import { fromList, settle, toInputs } from "$lib/acquisitionOptions.js";
  import { splitList } from "$lib/format.js";
  import { request } from "$lib/graphql.js";
  import { serviceError } from "$lib/requests.svelte.js";
  import { attempt, confirmAction } from "$lib/ui.svelte.js";
  import State from "$components/State.svelte";
  import AcquisitionOptions from "$components/discover/AcquisitionOptions.svelte";
  import Chip from "$components/ui/Chip.svelte";
  import Select from "$components/ui/Select.svelte";

  /** Where requests go: routes tried in order, the first whose conditions all hold taking it. */
  let { users = [], libraries = [], navigate = null } = $props();

  let routes = $state(null);
  let saved = $state("");
  let connections = $state.raw([]);
  let error = $state("");
  let refreshing = $state(false);
  let saving = $state(false);
  let dirty = $derived(routes != null && JSON.stringify(routes) !== saved);

  const editable = (route) => ({ ...route, kinds: [...route.kinds], languages: route.languages.join(", "), users: [...new Set(route.users)], target: route.pluginId ? `${route.pluginId}/${route.connectionId}` : "", quality: route.quality ?? "", anime: route.anime == null ? "" : String(route.anime), searchNow: route.searchNow == null ? "" : String(route.searchNow), libraryId: route.libraryId ?? "", options: fromList(route.options) });

  async function load(fresh = false) {
    error = "";
    refreshing = fresh;
    try {
      const [routeData, connectionData] = await Promise.all([fresh ? null : request(new AcquisitionRoutesStore()), request(new AcquisitionConnectionsStore(), { fresh })]);
      connections = connectionData.acquisitionConnections;
      if (routeData) {
        routes = routeData.acquisitionRoutes.map(editable);
        saved = JSON.stringify(routes);
      }
    } catch (cause) {
      error = cause.message;
    } finally {
      refreshing = false;
    }
  }
  $effect(() => { void load(); });

  const connectionOf = (route) => connections.find((c) => `${c.pluginId}/${c.connectionId}` === route.target);
  // A route's options are for the kinds and quality it takes, any when it names none.
  const scopeOf = (route) => ({ kinds: route.kinds, quality: route.quality || null });
  /** After a change to what a route takes, drop the choices that no longer fit it. */
  function resettle(route) {
    const connection = connectionOf(route);
    if (connection) route.options = settle(connection.options, route.options, scopeOf(route));
  }

  function add() {
    const first = connections.find((c) => !c.error) ?? connections[0];
    routes = [...routes, editable({ name: `Route ${routes.length + 1}`, enabled: true, kinds: [], quality: null, anime: null, languages: [], libraryId: null, users: [], pluginId: first?.pluginId ?? "", connectionId: first?.connectionId ?? "", searchNow: null, options: [] })];
  }
  function move(index, by) {
    const next = [...routes];
    const [route] = next.splice(index, 1);
    next.splice(index + by, 0, route);
    routes = next;
  }
  async function remove(index) {
    if (!(await confirmAction({ title: `Delete “${routes[index].name}”?`, message: "Requests it would have taken go to the next route that fits. It’s gone once you save.", confirmLabel: "Delete", danger: true }))) return;
    routes = routes.filter((_, i) => i !== index);
  }
  function toggleKind(route, kind) {
    route.kinds = route.kinds.includes(kind) ? route.kinds.filter((k) => k !== kind) : [...route.kinds, kind];
    resettle(route);
  }
  // Another service names other things, so nothing chosen on the last one carries over.
  function setTarget(route, value) {
    route.target = value;
    route.options = {};
  }

  async function save() {
    const input = routes.map((route) => {
      const [pluginId, ...rest] = route.target.split("/");
      const tri = (text) => (text === "" ? null : text === "true");
      return {
        name: route.name.trim() || "Route",
        enabled: route.enabled,
        kinds: route.kinds,
        quality: route.quality || null,
        anime: tri(route.anime),
        languages: splitList(route.languages).map((code) => code.toLowerCase()),
        libraryId: route.libraryId || null,
        users: route.users,
        pluginId,
        connectionId: rest.join("/"),
        searchNow: tri(route.searchNow),
        options: toInputs(route.options, connectionOf(route)?.options, scopeOf(route)),
      };
    });
    saving = true;
    const result = await attempt(() => request(new SetAcquisitionRoutesStore(), { routes: input }), "Routes saved");
    saving = false;
    if (result) {
      routes = result.setAcquisitionRoutes.map(editable);
      saved = JSON.stringify(routes);
    }
  }

  const userName = (id) => users.find((user) => user.id === id)?.name ?? "Someone removed";
  const targetItems = $derived(connections.map((c) => ({ value: `${c.pluginId}/${c.connectionId}`, label: c.name, hint: c.error ? "Can’t be reached" : `${c.pluginName}${c.quality4K ? " · 4K" : ""}` })));
  let unreachable = $derived(connections.filter((c) => c.error));
</script>

{#if error && !routes}
  <State kind="error" title="Routes didn’t load" message={error} action={() => load()} />
{:else if !routes}
  <div class="routes" aria-busy="true">{#each Array(2) as _}<div class="panel"><div class="skeleton head"></div><div class="skeleton line"></div><div class="skeleton line short"></div></div>{/each}</div>
{:else}
  <div class="bar">
    <p class="faint">Tried from the top; the first route whose conditions all hold takes the request.</p>
    <span class="spacer"></span>
    <button class="btn ghost sm" onclick={() => load(true)} disabled={refreshing}>{#if refreshing}<span class="spinner sm"></span>{:else}<ArrowsClockwise size={14} />{/if}Ask the services again</button>
  </div>

  {#if !connections.length}
    <div class="panel empty-panel">
      <State compact icon={PlugsConnected} title="No services connected" message="Requests go to a service an acquisition plugin connects. Add a connection in that plugin’s settings first.">
        {#if navigate}<button class="btn sm" onclick={() => navigate("plugins")}>Open Plugins</button>{/if}
      </State>
    </div>
  {/if}

  {#each unreachable as c (`${c.pluginId}\0${c.connectionId}`)}
    <p class="warn" role="status"><Warning size={16} /><span><strong>{c.name}</strong> can’t be reached. {serviceError(c.error)}. What it offers can’t be listed until it answers.</span></p>
  {/each}

  <ol class="routes">
    {#each routes as route, index (index)}
      {@const connection = connectionOf(route)}
      <li class="panel route" class:off={!route.enabled}>
        <header class="route-head">
          <span class="order tabular">{index + 1}</span>
          <input class="input name" bind:value={route.name} aria-label="Route name" maxlength="80" />
          <label class="toggle"><input type="checkbox" class="switch" bind:checked={route.enabled} /><span class="sr-only">Enabled</span></label>
          <button class="icon-btn sm" aria-label="Move {route.name} up" disabled={index === 0} onclick={() => move(index, -1)}><ArrowUp size={15} /></button>
          <button class="icon-btn sm" aria-label="Move {route.name} down" disabled={index === routes.length - 1} onclick={() => move(index, 1)}><ArrowDown size={15} /></button>
          <button class="icon-btn sm" aria-label="Delete {route.name}" onclick={() => remove(index)}><Trash size={15} /></button>
        </header>

        <div class="cols">
          <fieldset>
            <legend>When</legend>
            <div class="kinds" role="group" aria-label="Kinds">
              {#each [["MOVIE", "Films"], ["SERIES", "Series"]] as [kind, label] (kind)}
                <Chip {label} size="regular" selected={route.kinds.includes(kind)} onclick={() => toggleKind(route, kind)} />
              {/each}
              {#if !route.kinds.length}<span class="faint any">any kind</span>{/if}
            </div>
            <div class="form-grid">
              <label class="field">Quality<Select value={route.quality} onchange={(value) => { route.quality = value; resettle(route); }} label="Quality" items={[{ value: "", label: "Either" }, { value: "STANDARD", label: "Standard" }, { value: "UHD", label: "4K" }]} /></label>
              <label class="field">Anime<Select bind:value={route.anime} label="Anime" items={[{ value: "", label: "Either" }, { value: "true", label: "Anime only" }, { value: "false", label: "Not anime" }]} /></label>
              <label class="field">Original language<input bind:value={route.languages} placeholder="Any, or ja, ko" spellcheck="false" /></label>
              <label class="field">Library<Select bind:value={route.libraryId} label="Library" items={[{ value: "", label: "Any library" }, ...libraries.filter((l) => ["MOVIES", "SHOWS", "MIXED"].includes(l.kind)).map((l) => ({ value: l.id, label: l.name }))]} /></label>
            </div>
            <div class="field">
              <span>Requested by</span>
              <div class="people">
                {#each route.users as id, userIndex (`${id}\0${userIndex}`)}<Chip label={userName(id)} size="regular" onremove={() => (route.users = route.users.filter((other) => other !== id))} />{/each}
                <div class="pick"><Select value="" placeholder={route.users.length ? "Add someone…" : "Anyone"} label="Add a person" items={users.filter((user) => !route.users.includes(user.id)).map((user) => ({ value: user.id, label: user.name, hint: user.username }))} onchange={(id) => { if (id) route.users = [...route.users, id]; }} /></div>
              </div>
            </div>
          </fieldset>

          <fieldset>
            <legend>Send to</legend>
            <label class="field">Service<Select value={route.target} label="Service" placeholder="Choose a connection" items={targetItems} onchange={(value) => setTarget(route, value)} /></label>
            {#if connection?.error}<p class="faint small">It can’t be reached right now, so there’s nothing to choose from. Requests sent here wait until it answers.</p>{/if}
            <div class="form-grid">
              {#if connection}<AcquisitionOptions fields={connection.options} bind:values={route.options} scope={scopeOf(route)} idPrefix="route-{index}-option" />{/if}
              <label class="field">Search at once<Select bind:value={route.searchNow} label="Search at once" items={[{ value: "", label: "Its default" }, { value: "true", label: "Yes" }, { value: "false", label: "No" }]} /></label>
            </div>
          </fieldset>
        </div>
      </li>
    {:else}
      {#if connections.length}<li class="panel empty-panel"><State compact icon={Path} title="No routes yet" message="Without one, approved requests have nowhere to go. Add a route for each service, most specific first." /></li>{/if}
    {/each}
  </ol>

  <div class="form-actions sticky">
    <button class="btn" onclick={add} disabled={!connections.length}><Plus size={15} />Add a route</button>
    <span class="spacer"></span>
    {#if dirty}<span class="faint">Unsaved changes</span>{/if}
    <button class="btn primary" onclick={save} disabled={!dirty || saving || routes.some((route) => !route.target)}>{#if saving}<span class="spinner sm"></span>{/if}Save routes</button>
  </div>
{/if}

<style>
  .bar { display: flex; align-items: center; gap: 12px; flex-wrap: wrap; margin-bottom: 14px; font-size: 0.88rem; }
  .warn { display: flex; gap: 10px; align-items: flex-start; padding: 12px 14px; margin-bottom: 12px; border-radius: var(--r); background: var(--danger-soft); color: var(--text-2); font-size: 0.88rem; }
  .warn :global(svg) { color: var(--danger); flex: none; margin-top: 2px; }
  .warn strong { color: var(--text); }
  .routes { display: grid; gap: 14px; }
  .route { display: grid; gap: 16px; transition: opacity var(--t); }
  .route.off { opacity: 0.6; }
  .route-head { display: flex; align-items: center; gap: 8px; }
  .order { display: grid; place-items: center; width: 28px; height: 28px; border-radius: 9px; background: var(--surface-2); color: var(--text-2); font-size: 0.82rem; font-weight: 650; flex: none; }
  .name { flex: 1; min-width: 0; max-width: 360px; font-weight: 600; }
  .route-head .toggle { margin: 0 6px; }
  .cols { display: grid; grid-template-columns: repeat(auto-fit, minmax(min(100%, 340px), 1fr)); gap: 22px; }
  fieldset { display: grid; gap: 12px; align-content: start; margin: 0; padding: 0; border: 0; min-width: 0; }
  legend { padding: 0; margin-bottom: 4px; font-size: 0.72rem; font-weight: 600; letter-spacing: 0.12em; text-transform: uppercase; color: var(--text-3); }
  .kinds, .people { display: flex; flex-wrap: wrap; align-items: center; gap: 6px; }
  .any { font-size: 0.82rem; }
  .pick { width: min(100%, 200px); }
  .small { font-size: 0.82rem; }
  .skeleton.head { height: 34px; width: 50%; margin-bottom: 18px; border-radius: 10px; }
  .skeleton.line { height: 16px; margin-top: 12px; border-radius: 6px; }
  .skeleton.short { width: 60%; }
  .sticky { position: sticky; bottom: 12px; margin-top: 18px; padding: 10px 12px; border-radius: 999px; background: rgb(17 19 24 / 0.9); backdrop-filter: blur(14px); border: 1px solid var(--line); }
  @media (max-width: 759px) { .sticky { bottom: 80px; } }
</style>
