<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script module>
  /** Whether the plugin's manifest declares anything an admin can grant. */
  export function offersAccess(access) {
    return Boolean(access && (access.userEvents.length || access.mediaRead || access.photoPreviews || access.analysis || access.providerRoutes.length || access.publicRoutes.length || access.apiMount || access.durableEvents.length));
  }
</script>

<script>
  import Chip from "$components/ui/Chip.svelte";
  import ArrowDown from "phosphor-svelte/lib/ArrowDown";
  import ArrowUp from "phosphor-svelte/lib/ArrowUp";
  import Plus from "phosphor-svelte/lib/Plus";
  import X from "phosphor-svelte/lib/X";
  import { untrack } from "svelte";
  import { graphql } from "$houdini";
  import { attempt, toast } from "$lib/ui.svelte.js";
  import Dialog from "$components/ui/Dialog.svelte";
  import Segmented from "$components/ui/Segmented.svelte";

  /** `plugin` is one of the Admin query's plugins; `users`, `libraries` and `plugins` are the same query's. */
  let { open = $bindable(false), plugin, users = [], libraries = [], plugins = [] } = $props();

  // Each returns the plugin by id, so the Admin query repaints its access.
  const setEventUsers = graphql(`
    mutation SetPluginEventUsers($plugin: String!, $topic: String!, $everyone: Boolean!, $users: [ID!]!) {
      setPluginEventUsers(pluginId: $plugin, topic: $topic, everyone: $everyone, users: $users) { id access { ...PluginAccessFields } }
    }
  `);
  const setMediaLibraries = graphql(`
    mutation SetPluginMediaLibraries($plugin: String!, $libraries: [ID!]!) {
      setPluginMediaLibraries(pluginId: $plugin, libraries: $libraries) { id access { ...PluginAccessFields } }
    }
  `);
  const setAnalysisLibraries = graphql(`
    mutation SetPluginAnalysisLibraries($plugin: String!, $libraries: [ID!]!) {
      setPluginAnalysisLibraries(pluginId: $plugin, libraries: $libraries) { id access { ...PluginAccessFields } }
    }
  `);
  const setPreviewOwners = graphql(`
    mutation SetPluginPhotoPreviewOwners($plugin: String!, $owners: [ID!]!) {
      setPluginPhotoPreviewOwners(pluginId: $plugin, owners: $owners) { id access { ...PluginAccessFields } }
    }
  `);
  const setProviderRoute = graphql(`
    mutation SetPluginProviderRoute($plugin: String!, $contract: String!, $providers: [String!]!) {
      setPluginProviderRoute(pluginId: $plugin, contract: $contract, providers: $providers) { id access { ...PluginAccessFields } }
    }
  `);
  const setPublicRoutes = graphql(`
    mutation SetPluginPublicRoutes($plugin: String!, $routes: [String!]!) {
      setPluginPublicRoutes(pluginId: $plugin, routes: $routes) { id access { ...PluginAccessFields } }
    }
  `);
  const setApiMount = graphql(`
    mutation SetPluginApiMount($plugin: String!, $granted: Boolean!) {
      setPluginApiMount(pluginId: $plugin, granted: $granted) { id access { ...PluginAccessFields } }
    }
  `);
  const setDurableEvents = graphql(`
    mutation SetPluginDurableEvents($plugin: String!, $topics: [String!]!) {
      setPluginDurableEvents(pluginId: $plugin, topics: $topics) { id access { ...PluginAccessFields } }
    }
  `);

  const WHO = [
    { value: "none", label: "Nobody" },
    { value: "all", label: "Everyone" },
    { value: "some", label: "Chosen people" },
  ];

  let access = $derived(plugin?.access ?? null);
  let people = $derived([...users].sort((a, b) => a.name.localeCompare(b.name)));
  // The server refuses Photos libraries for these grants.
  let media = $derived(libraries.filter((library) => library.kind !== "PHOTOS"));
  let pluginName = $derived(new Map(plugins.map((item) => [item.id, item.displayName])));

  const known = (ids, list) => ids.filter((id) => list.some((item) => item.id === id));
  const sameSet = (a, b) => a.length === b.length && a.every((item) => b.includes(item));
  const sameList = (a, b) => a.length === b.length && a.every((item, index) => item === b[index]);
  const toggle = (list, id) => (list.includes(id) ? list.filter((item) => item !== id) : [...list, id]);
  const topicLabel = (topic) => { const words = topic.replace(/[-_.]+/g, " ").trim(); return words.charAt(0).toUpperCase() + words.slice(1); };

  /** The grants as the server has them, in the draft's shape. */
  function seed(access) {
    return {
      events: Object.fromEntries(access.userEvents.map((grant) => {
        const chosen = known(grant.users, people);
        return [grant.topic, { who: grant.everyone ? "all" : chosen.length ? "some" : "none", users: chosen }];
      })),
      media: known(access.mediaRead?.libraries ?? [], media),
      analysis: known(access.analysis?.libraries ?? [], media),
      previews: known(access.photoPreviews?.owners ?? [], people),
      routes: Object.fromEntries(access.providerRoutes.map((route) => [route.contract, [...new Set(route.providers)]])),
      publicRoutes: access.publicRoutes.filter((route) => route.granted).map((route) => route.key),
      apiMount: Boolean(access.apiMount?.granted),
      durable: access.durableEvents.filter((topic) => topic.granted).map((topic) => topic.topic),
    };
  }

  let draft = $state(null);
  // A plugin reloaded while this is open can bring topics or contracts the draft never saw.
  let topics = $derived(access && draft ? access.userEvents.filter((grant) => draft.events[grant.topic]) : []);
  let routes = $derived(access && draft ? access.providerRoutes.filter((route) => draft.routes[route.contract]) : []);
  let saving = $state(false);

  $effect(() => {
    if (!open) return;
    // Seed once per open; a background refresh mustn't clobber edits.
    draft = untrack(() => (access ? seed(access) : null));
  });

  /** One mutation per kind (or topic, or contract) the admin changed. */
  let changes = $derived.by(() => {
    if (!draft || !access || !plugin) return [];
    const was = seed(access);
    const id = plugin.id;
    const jobs = [];
    for (const [topic, next] of Object.entries(draft.events)) {
      const before = was.events[topic];
      if (!before) continue;
      const users = next.who === "some" ? next.users : [];
      if (next.who !== before.who || (next.who === "some" && !sameSet(users, before.users))) {
        jobs.push(() => setEventUsers.mutate({ plugin: id, topic, everyone: next.who === "all", users }));
      }
    }
    if (access.mediaRead && !sameSet(draft.media, was.media)) jobs.push(() => setMediaLibraries.mutate({ plugin: id, libraries: draft.media }));
    if (access.analysis && !sameSet(draft.analysis, was.analysis)) jobs.push(() => setAnalysisLibraries.mutate({ plugin: id, libraries: draft.analysis }));
    if (access.photoPreviews && !sameSet(draft.previews, was.previews)) jobs.push(() => setPreviewOwners.mutate({ plugin: id, owners: draft.previews }));
    for (const [contract, providers] of Object.entries(draft.routes)) {
      if (was.routes[contract] && !sameList(providers, was.routes[contract])) jobs.push(() => setProviderRoute.mutate({ plugin: id, contract, providers }));
    }
    if (!sameSet(draft.publicRoutes, was.publicRoutes)) jobs.push(() => setPublicRoutes.mutate({ plugin: id, routes: draft.publicRoutes }));
    if (access.apiMount && draft.apiMount !== was.apiMount) jobs.push(() => setApiMount.mutate({ plugin: id, granted: draft.apiMount }));
    if (!sameSet(draft.durable, was.durable)) jobs.push(() => setDurableEvents.mutate({ plugin: id, topics: draft.durable }));
    return jobs;
  });

  function move(contract, index, by) {
    const next = [...draft.routes[contract]];
    [next[index], next[index + by]] = [next[index + by], next[index]];
    draft.routes[contract] = next;
  }

  async function submit(event) {
    event.preventDefault();
    saving = true;
    // In order, stopping at the first refusal; what saved before it stays saved.
    for (const job of changes) {
      const result = await attempt(job);
      if (!result) { saving = false; return; }
      // The plugin comes back null once it's unloaded.
      if (Object.values(result.data ?? {})[0] === null) {
        saving = false;
        toast(`${plugin.displayName} isn’t loaded any more`, "error");
        return;
      }
    }
    saving = false;
    toast(`${plugin.displayName} access saved`, "success");
    open = false;
  }
</script>

<Dialog bind:open title="{plugin?.displayName ?? 'Plugin'} access" description="What it may reach beyond its own data. Changes apply as soon as they’re saved, without a reload." variant="sheet" width={520}>
  {#if draft && access}
    <form id="plugin-access" class="form" onsubmit={submit}>
      {#if topics.length}
        <fieldset>
          <legend>Activity</legend>
          <p class="hint">Whose activity it hears about, for each kind of event it listens for. Everyone includes people added later.</p>
          {#each topics as grant (grant.topic)}
            {@const choice = draft.events[grant.topic]}
            <div class="group">
              <div class="row">
                <span class="name">{topicLabel(grant.topic)}</span>
                <Segmented bind:value={choice.who} items={WHO} label="Whose {topicLabel(grant.topic).toLowerCase()} events" size="sm" />
              </div>
              {#if choice.who === "some"}
                <div class="checks">
                  {#each people as user (user.id)}
                    <label class="check"><input type="checkbox" checked={choice.users.includes(user.id)} onchange={() => (choice.users = toggle(choice.users, user.id))} />{user.name}<small class="faint">{user.username}</small></label>
                  {/each}
                </div>
              {/if}
            </div>
          {/each}
        </fieldset>
      {/if}

      {#if access.mediaRead}
        <fieldset>
          <legend>Media files</legend>
          <p class="hint">Libraries whose files it can read, for people who can see them.</p>
          <div class="checks">
            {#each media as library (library.id)}
              <label class="check"><input type="checkbox" checked={draft.media.includes(library.id)} onchange={() => (draft.media = toggle(draft.media, library.id))} />{library.name}</label>
            {:else}
              <p class="hint">No libraries it could read yet.</p>
            {/each}
          </div>
        </fieldset>
      {/if}

      {#if access.analysis}
        <fieldset>
          <legend>Analysis</legend>
          <p class="hint">Libraries it analyses.{#if !draft.analysis.length}{" "}It analyses nothing until one is chosen.{/if}</p>
          <div class="checks">
            {#each media as library (library.id)}
              <label class="check"><input type="checkbox" checked={draft.analysis.includes(library.id)} onchange={() => (draft.analysis = toggle(draft.analysis, library.id))} />{library.name}</label>
            {:else}
              <p class="hint">No libraries it could analyse yet.</p>
            {/each}
          </div>
        </fieldset>
      {/if}

      {#if access.photoPreviews}
        <fieldset>
          <legend>Photo previews</legend>
          <p class="hint">People whose photo previews it can read, acting for them.</p>
          <div class="checks">
            {#each people as user (user.id)}
              <label class="check"><input type="checkbox" checked={draft.previews.includes(user.id)} onchange={() => (draft.previews = toggle(draft.previews, user.id))} />{user.name}<small class="faint">{user.username}</small></label>
            {/each}
          </div>
        </fieldset>
      {/if}

      {#if routes.length}
        <fieldset>
          <legend>Providers</legend>
          <p class="hint">Which plugins its calls may reach for each service, preferred first.</p>
          {#each routes as route (route.contract)}
            {@const chosen = draft.routes[route.contract]}
            {@const available = route.candidates.filter((id) => !chosen.includes(id))}
            <div class="group">
              <div class="row">
                <code class="contract">{route.contract}</code>
                {#if route.required}<Chip label="Required" />{/if}
              </div>
              {#if chosen.length}
                <ol class="providers" aria-label="Providers for {route.contract}">
                  {#each chosen as id, index (`${id}\0${index}`)}
                    {@const missing = !route.candidates.includes(id)}
                    <li>
                      <span class="rank tabular">{index + 1}</span>
                      <span class="id" class:missing title={missing ? "Not loaded" : undefined}>{pluginName.get(id) ?? id}</span>
                      <button type="button" class="icon-btn sm" disabled={index === 0} onclick={() => move(route.contract, index, -1)} aria-label="Move {pluginName.get(id) ?? id} up"><ArrowUp size={15} /></button>
                      <button type="button" class="icon-btn sm" disabled={index === chosen.length - 1} onclick={() => move(route.contract, index, 1)} aria-label="Move {pluginName.get(id) ?? id} down"><ArrowDown size={15} /></button>
                      <button type="button" class="icon-btn sm" onclick={() => (draft.routes[route.contract] = chosen.filter((item) => item !== id))} aria-label="Remove {pluginName.get(id) ?? id}"><X size={15} /></button>
                    </li>
                  {/each}
                </ol>
              {:else}
                <p class="hint">{route.required ? "None chosen: it makes no calls for this until one is." : "None chosen."}</p>
              {/if}
              {#if available.length}
                <div class="suggest" role="group" aria-label="Add a provider for {route.contract}">
                  {#each available as id (id)}<Chip label={pluginName.get(id) ?? id} icon={Plus} look="outline" onclick={() => (draft.routes[route.contract] = [...chosen, id])} />{/each}
                </div>
              {:else if !route.candidates.length}
                <p class="hint">No loaded plugin provides this.</p>
              {/if}
            </div>
          {/each}
        </fieldset>
      {/if}

      {#if access.publicRoutes.length}
        <fieldset>
          <legend>Public pages</legend>
          <p class="hint">Served to anyone who has the address, without signing in.</p>
          {#each access.publicRoutes as route (route.key)}
            <label class="toggle">
              <span class="what">
                <strong>{route.key}</strong>
                {#if route.perUser}
                  <small>Each signed-in user gets their own secret address, which acts for them</small>
                {:else}
                  <small class="mono">{route.method} /api/plugins/{plugin.id}/{route.path.replace(/^\/+/, "")}</small>
                {/if}
              </span>
              <input type="checkbox" class="switch" checked={draft.publicRoutes.includes(route.key)} onchange={() => (draft.publicRoutes = toggle(draft.publicRoutes, route.key))} />
            </label>
          {/each}
        </fieldset>
      {/if}

      {#if access.apiMount}
        <fieldset>
          <legend>Apps outside NoFlex</legend>
          <p class="hint">An API other apps speak, at the server’s own address. People sign those apps in with an API key they make in their account.</p>
          <label class="toggle">
            <span class="what"><strong>Serve it</strong><small class="mono">/{access.apiMount.prefix}/</small></span>
            <input type="checkbox" class="switch" bind:checked={draft.apiMount} />
          </label>
        </fieldset>
      {/if}

      {#if access.durableEvents.length}
        <fieldset>
          <legend>Reliable delivery</legend>
          <p class="hint">Events queued for it on the server: retried when it fails, and caught up after it was down. Otherwise it only hears what happens while it’s running.</p>
          {#each access.durableEvents as topic (topic.topic)}
            <label class="toggle">
              <span class="what"><strong>{topicLabel(topic.topic)}</strong></span>
              <input type="checkbox" class="switch" checked={draft.durable.includes(topic.topic)} onchange={() => (draft.durable = toggle(draft.durable, topic.topic))} />
            </label>
          {/each}
        </fieldset>
      {/if}

      {#if !offersAccess(access)}<p class="hint">This plugin asks for nothing beyond its own data.</p>{/if}
    </form>
  {/if}
  {#snippet footer()}
    <button class="btn ghost" onclick={() => (open = false)}>Cancel</button>
    <button class="btn primary" form="plugin-access" disabled={saving || !changes.length}>{#if saving}<span class="spinner sm"></span>{/if}Save</button>
  {/snippet}
</Dialog>

<style>
  .form { display: grid; gap: 26px; }
  fieldset { display: grid; gap: 12px; margin: 0; padding: 0; border: 0; min-width: 0; }
  legend { padding: 0; margin-bottom: 10px; font-size: 0.72rem; font-weight: 600; letter-spacing: 0.14em; text-transform: uppercase; color: var(--text-3); }
  .hint { margin: 0; color: var(--text-3); font-size: 0.85rem; }
  .group { display: grid; gap: 10px; padding-top: 12px; border-top: 1px solid var(--line); }
  .row { display: flex; flex-wrap: wrap; align-items: center; justify-content: space-between; gap: 8px 12px; }
  .name { font-size: 0.9rem; font-weight: 600; }
  .contract { font-size: 0.84rem; color: var(--text); overflow-wrap: anywhere; }
  .checks { display: grid; gap: 12px; }
  .checks .check { display: flex; min-width: 0; }
  .checks .check small { margin-left: auto; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .providers { display: grid; gap: 4px; margin: 0; padding: 0; list-style: none; }
  .providers li { display: flex; align-items: center; gap: 4px; padding: 4px 4px 4px 12px; border-radius: var(--r-s); background: var(--surface); border: 1px solid var(--line); }
  .providers .icon-btn:disabled { opacity: 0.3; cursor: default; }
  .rank { width: 18px; color: var(--text-3); font-size: 0.8rem; }
  .id { flex: 1; min-width: 0; font-size: 0.88rem; font-weight: 550; overflow-wrap: anywhere; }
  .id.missing { color: var(--text-3); text-decoration: line-through; }
  .suggest { display: flex; flex-wrap: wrap; gap: 6px; }
  .toggle { display: flex; align-items: center; gap: 12px; min-height: 42px; cursor: pointer; }
  .what { flex: 1; display: grid; gap: 1px; min-width: 0; }
  .what strong { font-size: 0.9rem; font-weight: 600; }
  .what small { color: var(--text-3); font-size: 0.8rem; overflow-wrap: anywhere; }
</style>
