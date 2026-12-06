<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script>
  import Check from "phosphor-svelte/lib/Check";
  import DotsThreeVertical from "phosphor-svelte/lib/DotsThreeVertical";
  import { cardMenu, MenuPress, openCardMenu } from "$lib/photos/cardMenu.svelte.js";
  import FaceCover from "./FaceCover.svelte";

  /**
   * A person or pet in a grid: their face, name and photo count. Links to
   * their page, or with `selecting` toggles them through `ontoggle`. Its
   * kebab, a right click or a long press open its quick actions
   * (`CardMenu`); `onchanged()` follows a merge.
   */
  let { cluster, selecting = false, selected = false, ontoggle, onchanged = null } = $props();
  let title = $derived(cluster.name ?? (cluster.kind === "PET" ? "Unnamed pet" : "Add a name"));
  let photos = $derived(`${cluster.assetCount} ${cluster.assetCount === 1 ? "photo" : "photos"}`);

  let card = $state();
  let link = $state();
  let more = $state();
  let menuOpen = $derived(cardMenu.open && cardMenu.request?.card === card);
  const press = new MenuPress((anchor, sheet) => openCardMenu({ cluster, onchanged, card, anchor: anchor ?? more, returnTo: sheet ? link : more ?? link, sheet }));
</script>

{#if selecting}
  <button type="button" class="card" class:selected aria-pressed={selected} onclick={() => ontoggle(cluster)}>
    <span class="face"><FaceCover cover={cluster.cover} kind={cluster.kind} size={112} />
      <span class="check" aria-hidden="true">{#if selected}<Check size={14} weight="bold" />{/if}</span></span>
    <strong class:unnamed={!cluster.name}>{title}</strong>
    <small>{photos}</small>
  </button>
{:else}
  <!-- svelte-ignore a11y_no_static_element_interactions -->
  <div class="wrap" bind:this={card} oncontextmenu={press.contextMenu} onpointerdown={press.down} onpointermove={press.move} onpointerup={press.end} onpointercancel={press.end} ontouchend={press.touchEnd}>
    <a class="card" href="/photos/people/{cluster.id}" bind:this={link} onclick={press.click}>
      <span class="face"><FaceCover cover={cluster.cover} kind={cluster.kind} size={112} /></span>
      <strong class:unnamed={!cluster.name}>{title}</strong>
      <small>{photos}</small>
    </a>
    <button class="more" type="button" bind:this={more} aria-label="More for {cluster.name ?? title}" aria-haspopup="menu" aria-expanded={menuOpen} onclick={() => openCardMenu({ cluster, onchanged, card, anchor: more, returnTo: more, sheet: false })}><DotsThreeVertical size={18} weight="bold" /></button>
  </div>
{/if}

<style>
  .wrap { position: relative; min-width: 0; }
  .wrap .card { width: 100%; }
  .card { display: grid; justify-items: center; gap: 4px; padding: 12px 6px; border-radius: var(--r-l); background: none; border: 0; color: inherit; text-align: center; transition: background var(--t) var(--ease-out), transform var(--t) var(--ease-out); }
  .card:hover, .wrap:hover .card { background: var(--surface); }
  .card:active { transform: scale(0.97); }
  .card:focus-visible { outline: 2px solid var(--focus); outline-offset: 2px; }
  .face { position: relative; margin-bottom: 6px; transition: transform var(--t) var(--ease-out); }
  .card:hover .face { transform: translateY(-2px); }
  strong { font-size: 0.92rem; max-width: 100%; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  strong.unnamed { color: var(--text-3); font-weight: 550; }
  small { color: var(--text-3); font-size: 0.78rem; }
  .check { position: absolute; right: 2px; bottom: 2px; display: grid; place-items: center; width: 26px; height: 26px; border-radius: 50%; border: 2px solid var(--bg); background: var(--surface-3); color: var(--bg); }
  .selected .check { background: var(--accent); }
  .selected .face :global(.cover) { outline: 3px solid var(--accent); outline-offset: 2px; }
  /* As an album's or a poster's: on hover, and for keys. */
  .more { position: absolute; top: 6px; right: 6px; display: grid; place-items: center; width: 30px; height: 30px; border-radius: 50%; background: var(--surface-3); color: var(--text); opacity: 0; transform: scale(0.8); transition: opacity 220ms var(--ease-out), transform 320ms var(--ease-spring), background var(--t); }
  .wrap:hover .more, .wrap:has(:focus-visible) .more, .more[aria-expanded="true"] { opacity: 1; transform: none; }
  .more:hover, .more[aria-expanded="true"] { background: var(--line-strong); color: #fff; }
  .more:active { transform: scale(0.9); }
  @media (hover: none) {
    .more { display: none; }
    .wrap { -webkit-touch-callout: none; user-select: none; -webkit-user-select: none; }
  }
</style>
