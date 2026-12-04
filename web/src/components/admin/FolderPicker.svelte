<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script>
  import ArrowUp from "phosphor-svelte/lib/ArrowUp";
  import EyeSlash from "phosphor-svelte/lib/EyeSlash";
  import FolderSimple from "phosphor-svelte/lib/FolderSimple";
  import HardDrives from "phosphor-svelte/lib/HardDrives";
  import { untrack } from "svelte";
  import { graphql } from "$houdini";
  import { request } from "$lib/graphql.js";
  import State from "$components/State.svelte";
  import Dialog from "$components/ui/Dialog.svelte";
  import Select from "$components/ui/Select.svelte";

  /**
   * Browse the server's folders and pick one. `start` is where to open: the
   * nearest folder of it that exists. With `roots`, browsing stays inside one
   * of them and `onpick` gets the path relative to it, as an exclusion wants.
   */
  let { open = $bindable(false), title = "Choose a folder", start = "", roots = [], onpick } = $props();

  const listing = graphql(`
    query DirectoryListing($path: String, $showHidden: Boolean!) @cache(policy: NetworkOnly) {
      directoryListing(path: $path, showHidden: $showHidden) {
        path parent truncated
        entries { name path hidden }
      }
    }
  `);

  let current = $state(null);
  let typed = $state("");
  let error = $state("");
  let loading = $state(false);
  // Held back so a quick listing shows no skeleton.
  let slow = $state(false);
  let showHidden = $state(false);
  let root = $state("");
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

  $effect(() => {
    if (!open) return;
    // Opening seeds it once; navigating mustn't re-run this.
    untrack(() => {
      const begin = start?.trim() || roots[0] || "";
      root = roots.find((candidate) => inside(begin, candidate)) ?? roots[0] ?? "";
      current = null;
      go(root && !inside(begin, root) ? root : begin, { fallBack: true });
    });
  });

  async function go(path, { fallBack = false } = {}) {
    const mine = ++run;
    loading = true; slow = false; error = "";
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
          const fallible = tries > 0 && target && cause?.codes?.some((code) => code === "NOT_FOUND" || code === "NOT_A_FOLDER");
          if (!fallible) { error = cause instanceof Error ? cause.message : String(cause); return; }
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
  let chosen = $derived(current && (root ? relative(current.path, root) : current.path));
  let drives = $derived(current?.path === "");
  let rootItems = $derived(roots.map((path) => ({ value: path, label: path })));

  function pick() {
    if (!chosen) return;
    onpick?.(chosen);
    open = false;
  }
</script>

<Dialog bind:open {title} description={roots.length ? "Skipped, with everything inside, in each library folder." : "Folders as the server sees them."} width={560}>
  <div class="picker">
    {#if roots.length > 1}
      <label class="field">Library folder<Select value={root} items={rootItems} label="Library folder" onchange={chooseRoot} /></label>
    {/if}
    <form class="bar" onsubmit={submitTyped}>
      <button type="button" class="icon-btn sm solid" disabled={atTop || loading} onclick={() => go(current.parent)} aria-label="Up one folder"><ArrowUp size={16} /></button>
      <input class="input mono" bind:value={typed} spellcheck="false" autocomplete="off" aria-label="Folder path" placeholder="/" />
    </form>

    <div class="list" aria-busy={loading}>
      {#if error}
        <State compact kind="error" title="Couldn’t open this folder" message={error} action={() => go(current?.path ?? root)} actionLabel={current ? "Back" : "Try again"} />
      {:else if !current || (loading && slow)}
        {#each [0, 1, 2, 3, 4] as _}<div class="skeleton row-skel"></div>{/each}
      {:else if !current.entries.length}
        <State compact icon={FolderSimple} title="No folders inside" message={showHidden ? "Pick this folder, or go up." : "Pick this folder, go up, or show hidden folders."} />
      {:else}
        <ul class:dim={loading}>
          {#each current.entries as entry (entry.path)}
            <li>
              <button type="button" class="entry" class:hidden={entry.hidden} onclick={() => go(entry.path)}>
                {#if drives}<HardDrives size={18} />{:else}<FolderSimple size={18} weight="fill" />{/if}
                <span class="name">{entry.name}</span>
                {#if entry.hidden && roots.length}<small>Skipped already</small>{:else if entry.hidden}<EyeSlash size={15} />{/if}
              </button>
            </li>
          {/each}
        </ul>
        {#if current.truncated}<p class="more">Only the first {current.entries.length.toLocaleString()} are shown. Type a path to go further.</p>{/if}
      {/if}
    </div>

    <label class="check"><input type="checkbox" checked={showHidden} onchange={toggleHidden} />Show hidden folders</label>
  </div>
  {#snippet footer()}
    <span class="picked" class:mono={chosen} title={chosen || undefined}>{#if chosen}{chosen}{:else if root && current}Pick a folder inside{/if}</span>
    <button type="button" class="btn ghost" onclick={() => (open = false)}>Cancel</button>
    <button type="button" class="btn primary" disabled={!chosen || drives || loading || !!error} onclick={pick}>{roots.length ? "Exclude" : "Use this folder"}</button>
  {/snippet}
</Dialog>

<style>
  .picker { display: grid; gap: 12px; }
  .bar { display: flex; gap: 8px; align-items: center; }
  .bar input { flex: 1; min-width: 0; font-size: 0.86rem; }
  .bar .icon-btn:disabled { opacity: 0.35; }
  .list { height: min(340px, 44dvh); overflow-y: auto; overscroll-behavior: contain; border: 1px solid var(--line); border-radius: var(--r); background: var(--surface); padding: 4px; }
  .list :global(.empty-state) { height: 100%; align-content: center; }
  ul { display: grid; align-content: start; transition: opacity var(--t) var(--ease-out); }
  ul.dim { opacity: 0.55; }
  .entry { display: flex; align-items: center; gap: 10px; width: 100%; min-height: 36px; padding: 0 10px; border-radius: var(--r-s); text-align: left; color: var(--text); font-size: 0.9rem; transition: background var(--t-fast) var(--ease-out), transform var(--t-fast) var(--ease-out); }
  .entry :global(svg) { flex: none; color: var(--text-3); }
  .entry:hover { background: var(--surface-2); }
  .entry:hover :global(svg:first-child) { color: var(--accent); }
  .entry:active { transform: scale(0.985); }
  .entry.hidden { color: var(--text-2); }
  .name { flex: 1; min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .entry small { color: var(--text-3); font-size: 0.76rem; }
  .row-skel { height: 28px; margin: 6px; border-radius: var(--r-s); }
  .more { padding: 8px 10px; color: var(--text-3); font-size: 0.82rem; }
  .picked { flex: 1; min-width: 0; align-self: center; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; color: var(--text-3); }
</style>
