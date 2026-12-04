<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script>
  import ArrowUp from "phosphor-svelte/lib/ArrowUp";
  import Check from "phosphor-svelte/lib/Check";
  import EyeSlash from "phosphor-svelte/lib/EyeSlash";
  import FolderSimple from "phosphor-svelte/lib/FolderSimple";
  import HardDrives from "phosphor-svelte/lib/HardDrives";
  import { untrack } from "svelte";
  import { graphql } from "$houdini";
  import { request } from "$lib/graphql.js";
  import State from "$components/State.svelte";
  import Select from "$components/ui/Select.svelte";

  /**
   * Browse the server's folders, which the browser can't see. `start` is
   * where to open: the nearest folder of it that exists, or else the first of
   * the server's places. With `roots`, browsing stays inside one of them and
   * picks are relative to it, as an exclusion wants. `selection` is what
   * would be picked now, for a host drawing its own button; with `inline`,
   * the browser draws one labelled `action` and calls `onpick`. `chosen`
   * marks folders already picked. With `allowNew`, a typed folder that
   * doesn't exist yet can be picked, for the server to create.
   */
  let { start = "", roots = [], chosen = [], inline = true, action = "", allowNew = false, onpick = null, selection = $bindable(null) } = $props();

  const listing = graphql(`
    query DirectoryListing($path: String, $showHidden: Boolean!) @cache(policy: NetworkOnly) {
      directoryListing(path: $path, showHidden: $showHidden) {
        path parent truncated
        entries { name path hidden }
      }
    }
  `);
  const placesQuery = graphql(`
    query FolderPlaces @cache(policy: NetworkOnly) { folderPlaces { name path } }
  `);

  let current = $state(null);
  let typed = $state("");
  let error = $state("");
  // A typed folder that isn't there, which `allowNew` offers to create.
  let missing = $state("");
  let loading = $state(false);
  // Held back so a quick listing shows no skeleton.
  let slow = $state(false);
  let showHidden = $state(false);
  let root = $state("");
  let places = $state([]);
  let run = 0;

  const trimEnd = (path) => (path.length > 1 ? path.replace(/[\\/]+$/, "") : path);
  const separator = (path) => (path.includes("\\") && !path.includes("/") ? "\\" : "/");
  const parentOf = (path) => {
    const cut = trimEnd(path).replace(/[\\/][^\\/]*$/, "");
    return cut === "" ? separator(path) : /^[A-Za-z]:$/.test(cut) ? `${cut}\\` : cut;
  };
  const inside = (path, base) => {
    const b = trimEnd(base);
    return path === b || path.startsWith(b.endsWith("/") || b.endsWith("\\") ? b : b + separator(b));
  };
  const relative = (path, base) => path.slice(trimEnd(base).length).replace(/^[\\/]+/, "").replaceAll("\\", "/");
  const nameOf = (path) => trimEnd(path).split(/[\\/]/).filter(Boolean).pop() ?? path;

  $effect(() => {
    // Mounting seeds it once; navigating mustn't re-run this.
    untrack(() => {
      const begin = start?.trim() || roots[0] || "";
      root = roots.find((candidate) => inside(begin, candidate)) ?? roots[0] ?? "";
      if (roots.length) { go(root && !inside(begin, root) ? root : begin, { fallBack: true }); return; }
      if (begin) go(begin, { fallBack: true });
      // Somewhere media usually lives beats the top of the filesystem.
      request(placesQuery)
        .then((data) => {
          places = data.folderPlaces;
          if (!begin) go(places[0]?.path ?? "", { fallBack: true });
        })
        .catch(() => { if (!begin) go(""); });
    });
  });

  async function go(path, { fallBack = false } = {}) {
    const mine = ++run;
    loading = true; slow = false; error = ""; missing = "";
    const timer = setTimeout(() => { if (mine === run) slow = true; }, 180);
    let tries = fallBack ? 12 : 1;
    let target = path || null;
    try {
      while (tries--) {
        try {
          const data = await request(listing, { path: target, showHidden });
          if (mine !== run) return;
          const next = data.directoryListing;
          if (root && !inside(next.path, root)) { error = "That folder is outside this library folder."; return; }
          current = next;
          typed = next.path;
          return;
        } catch (cause) {
          if (mine !== run) return;
          const absent = target && cause?.codes?.includes("NOT_FOUND");
          const fallible = tries > 0 && target && (absent || cause?.codes?.includes("NOT_A_FOLDER"));
          if (!fallible) {
            error = cause instanceof Error ? cause.message : String(cause);
            if (absent && allowNew) missing = target;
            return;
          }
          const up = parentOf(target);
          if (root && !inside(up, root)) { error = trimEnd(root) === trimEnd(target) ? "This library folder doesn’t exist on the server." : cause.message; return; }
          target = up === target ? null : up;
        }
      }
    } finally {
      clearTimeout(timer);
      if (mine === run) loading = false;
    }
  }

  function submitTyped(event) {
    event.preventDefault();
    const path = typed.trim();
    if (path && path !== current?.path) go(path);
  }

  function toggleHidden() {
    showHidden = !showHidden;
    if (current) go(current.path);
  }

  function chooseRoot(next) {
    root = next;
    go(next);
  }

  let atTop = $derived(!current || current.parent == null || (root && trimEnd(current.path) === trimEnd(root)));
  let drives = $derived(current?.path === "");
  let here = $derived(missing || (current && !error && !drives ? (root ? relative(current.path, root) : current.path) : ""));
  let already = $derived(!!here && chosen.includes(here));
  let rootItems = $derived(roots.map((path) => ({ value: path, label: path })));
  $effect(() => { selection = here && !loading && !already ? here : null; });

  function pick() {
    if (selection) onpick?.(selection);
  }
</script>

<div class="browser">
  {#if roots.length > 1}
    <label class="field">Library folder<Select value={root} items={rootItems} label="Library folder" onchange={chooseRoot} /></label>
  {/if}
  <form class="bar" onsubmit={submitTyped}>
    <button type="button" class="icon-btn sm solid" disabled={atTop || loading} onclick={() => go(current.parent)} aria-label="Up one folder"><ArrowUp size={16} /></button>
    <input class="input mono" bind:value={typed} spellcheck="false" autocomplete="off" aria-label="Folder path on the server" placeholder="/" />
  </form>

  {#if places.length}
    <div class="places" role="group" aria-label="Places on the server">
      {#each places as place (place.path)}
        <button type="button" class="chip outline" class:on={current?.path === place.path} title={place.path} onclick={() => go(place.path)}><HardDrives size={13} />{place.name}</button>
      {/each}
    </div>
  {/if}

  <div class="entries" aria-busy={loading}>
    {#if missing}
      <State compact icon={FolderSimple} title="No folder here yet" message={`The server can create ${missing} for you.`} />
    {:else if error}
      <State compact kind="error" title="Couldn’t open this folder" message={error} action={() => go(current?.path ?? root)} actionLabel={current ? "Back" : "Try again"} />
    {:else if !current || (loading && slow)}
      {#each [0, 1, 2, 3, 4] as _}<div class="skeleton row-skel"></div>{/each}
    {:else if !current.entries.length}
      <State compact icon={FolderSimple} title="No folders inside" message={showHidden ? "Pick this folder, or go up." : "Pick this folder, go up, or show hidden folders."} />
    {:else}
      <ul class:dim={loading}>
        {#each current.entries as entry (entry.path)}
          {@const added = chosen.includes(root ? relative(entry.path, root) : entry.path)}
          <li>
            <button type="button" class="entry" class:hidden={entry.hidden} onclick={() => go(entry.path)}>
              {#if drives}<HardDrives size={18} />{:else}<FolderSimple size={18} weight="fill" />{/if}
              <span class="name">{entry.name}</span>
              {#if added}<span class="chip accent">Added</span>{/if}
              {#if entry.hidden && roots.length}<small>Skipped already</small>{:else if entry.hidden}<EyeSlash size={15} />{/if}
            </button>
          </li>
        {/each}
      </ul>
      {#if current.truncated}<p class="more">Only the first {current.entries.length.toLocaleString()} are shown. Type a path to go further.</p>{/if}
    {/if}
  </div>

  <label class="check"><input type="checkbox" checked={showHidden} onchange={toggleHidden} />Show hidden folders</label>

  {#if inline}
    <div class="use">
      <span class="picked" class:mono={here} title={here || undefined}>{here || "Choose a folder"}</span>
      <button type="button" class="btn sm primary" disabled={!selection} onclick={pick}>
        {#if already}<Check size={15} />Added{:else if missing}Create and use this folder{:else if action}{action}{:else}Use “{nameOf(here || "this folder")}”{/if}
      </button>
    </div>
  {/if}
</div>

<style>
  .browser { display: grid; grid-template-columns: minmax(0, 1fr); gap: 12px; }
  .bar { display: flex; gap: 8px; align-items: center; }
  .bar input { flex: 1; min-width: 0; font-size: 0.86rem; }
  .bar .icon-btn:disabled { opacity: 0.35; }
  .places { display: flex; flex-wrap: wrap; gap: 6px; }
  .places .chip { cursor: pointer; transition: border-color var(--t), color var(--t); }
  .places .chip:hover { color: var(--text); border-color: var(--text-3); }
  .places .chip.on { color: var(--accent); border-color: var(--accent); }
  .entries { height: min(300px, 40dvh); overflow-y: auto; overscroll-behavior: contain; border: 1px solid var(--line); border-radius: var(--r); background: var(--surface); padding: 4px; }
  .entries :global(.empty-state) { height: 100%; align-content: center; }
  ul { display: grid; align-content: start; margin: 0; padding: 0; list-style: none; transition: opacity var(--t) var(--ease-out); }
  ul.dim { opacity: 0.55; }
  .entry { display: flex; align-items: center; gap: 10px; width: 100%; min-height: 36px; padding: 0 10px; border-radius: var(--r-s); text-align: left; color: var(--text); font-size: 0.9rem; transition: background var(--t-fast) var(--ease-out), transform var(--t-fast) var(--ease-out); }
  .entry :global(svg) { flex: none; color: var(--text-3); }
  .entry:hover { background: var(--surface-2); }
  .entry:hover :global(svg:first-child) { color: var(--accent); }
  .entry:active { transform: scale(0.985); }
  .entry.hidden { color: var(--text-2); }
  .entry .chip { height: 22px; }
  .name { flex: 1; min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .entry small { color: var(--text-3); font-size: 0.76rem; }
  .row-skel { height: 28px; margin: 6px; border-radius: var(--r-s); }
  .more { padding: 8px 10px; color: var(--text-3); font-size: 0.82rem; }
  .use { display: flex; align-items: center; gap: 10px; }
  .picked { flex: 1; min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; color: var(--text-3); font-size: 0.82rem; }
</style>
