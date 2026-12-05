<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script>
  import Check from "phosphor-svelte/lib/Check";
  import FaceCover from "./FaceCover.svelte";

  /**
   * A person or pet in a grid: their face, name and photo count. Links to
   * their page, or with `selecting` toggles them through `ontoggle`.
   */
  let { cluster, selecting = false, selected = false, ontoggle } = $props();
  let title = $derived(cluster.name ?? (cluster.kind === "PET" ? "Unnamed pet" : "Add a name"));
</script>

{#if selecting}
  <button type="button" class="card" class:selected aria-pressed={selected} onclick={() => ontoggle(cluster)}>
    <span class="face"><FaceCover cover={cluster.cover} kind={cluster.kind} size={112} />
      <span class="check" aria-hidden="true">{#if selected}<Check size={14} weight="bold" />{/if}</span></span>
    <strong class:unnamed={!cluster.name}>{title}</strong>
    <small>{cluster.assetCount} {cluster.assetCount === 1 ? "photo" : "photos"}</small>
  </button>
{:else}
  <a class="card" href="/photos/people/{cluster.id}">
    <span class="face"><FaceCover cover={cluster.cover} kind={cluster.kind} size={112} /></span>
    <strong class:unnamed={!cluster.name}>{title}</strong>
    <small>{cluster.assetCount} {cluster.assetCount === 1 ? "photo" : "photos"}</small>
  </a>
{/if}

<style>
  .card { display: grid; justify-items: center; gap: 4px; padding: 12px 6px; border-radius: var(--r-lg); background: none; border: 0; color: inherit; text-align: center; transition: background var(--t) var(--ease-out), transform var(--t) var(--ease-out); }
  .card:hover { background: var(--surface); }
  .card:active { transform: scale(0.97); }
  .face { position: relative; margin-bottom: 6px; transition: transform var(--t) var(--ease-out); }
  .card:hover .face { transform: translateY(-2px); }
  strong { font-size: 0.92rem; max-width: 100%; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  strong.unnamed { color: var(--text-3); font-weight: 550; }
  small { color: var(--text-3); font-size: 0.78rem; }
  .check { position: absolute; right: 2px; bottom: 2px; display: grid; place-items: center; width: 26px; height: 26px; border-radius: 50%; border: 2px solid var(--bg); background: var(--surface-3); color: var(--bg); }
  .selected .check { background: var(--accent); }
  .selected .face :global(.cover) { outline: 3px solid var(--accent); outline-offset: 2px; }
</style>
