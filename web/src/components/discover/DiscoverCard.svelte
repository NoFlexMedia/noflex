<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script>
  import Bookmark from "phosphor-svelte/lib/BookmarkSimple";
  import Plus from "phosphor-svelte/lib/Plus";
  import { tilt } from "$lib/actions/index.js";
  import { titleCase } from "$format";
  import { canRequest, onWatchlist, openRequest, requestFor, titleHref, toggleWatchlist } from "$lib/requests.svelte.js";
  import { markMorph } from "$lib/transition.js";
  import Artwork from "$components/Artwork.svelte";
  import WorkCard from "$components/WorkCard.svelte";
  import StatusChip from "$components/ui/StatusChip.svelte";

  /**
   * A title from a discovery provider. One the viewer can play is the
   * library's own card; the rest open their page here and offer to be
   * requested or kept on the watchlist. `key` must be unique on the page.
   */
  let { item, key, meta = null, eager = false } = $props();

  let card = $state();
  let href = $derived(titleHref(item));
  let art = $derived({ title: item.title, kind: item.kind, images: item.posterUrl ? [{ kind: "PRIMARY", url: item.posterUrl }] : [] });
  let req = $derived(requestFor(item));
  let saved = $derived(onWatchlist(item));
  let line = $derived(meta ?? item.credit ?? [item.year, titleCase(item.kind)].filter(Boolean).join(" · "));
  let requestable = $derived(!req && canRequest(item.kind));
</script>

{#if item.work}
  <WorkCard work={item.work} {key} {eager} meta={item.credit ?? null} />
{:else}
  <div class="card" bind:this={card} data-morph={key} data-work={href}>
    <a class="hit" href={href ?? undefined} onclick={() => markMorph(key, href, card)} aria-label="{item.title}{item.year ? `, ${item.year}` : ''}">
      <div class="frame" use:tilt>
        <Artwork work={art} kind="poster" width={190} {eager} />
        {#if req}<span class="status-slot"><StatusChip request={req} solid /></span>{/if}
      </div>
      <span class="caption"><strong>{item.title}</strong>{#if line}<small>{line}</small>{/if}</span>
    </a>
    <div class="over">
      <button class="save" class:on={saved} aria-pressed={saved} aria-label={saved ? `Remove ${item.title} from your watchlist` : `Add ${item.title} to your watchlist`} title={saved ? "On your watchlist" : "Add to watchlist"} onclick={() => toggleWatchlist(item)}>
        <Bookmark size={16} weight={saved ? "fill" : "regular"} />
      </button>
      {#if requestable}
        <button class="quick" aria-label="Request {item.title}" title="Request" onclick={() => openRequest(item)}><Plus size={17} weight="bold" /></button>
      {/if}
    </div>
  </div>
{/if}

<style>
  /* WorkCard's shape and motion, so library and outside titles sit together in a rail. */
  .card { position: relative; min-width: 0; }
  .hit { display: grid; gap: 10px; outline: none; }
  .frame { position: relative; border-radius: var(--r); transform: perspective(900px) rotateX(var(--rx, 0deg)) rotateY(var(--ry, 0deg)) translateZ(0); transition: transform var(--t-lift) var(--ease-out), box-shadow 400ms var(--ease-out), scale var(--t-release) var(--ease-spring); box-shadow: 0 1px 0 rgb(255 255 255 / 0.05) inset, 0 8px 22px -14px rgb(0 0 0 / 0.9); will-change: transform; }
  .frame :global(.art) { outline: 1px solid rgb(255 255 255 / 0.06); outline-offset: -1px; }
  .frame:global([data-tilting]) { transition: transform 120ms linear, box-shadow 400ms var(--ease-out), scale var(--t-release) var(--ease-spring); }
  .hit:active .frame { scale: var(--press); transition-duration: var(--t-lift), 400ms, var(--t-press); }
  .hit:hover .frame:not(:global([data-tilting])) { transform: translateY(var(--lift)); }
  .hit:hover .frame, .hit:focus-visible .frame { box-shadow: 0 1px 0 rgb(255 255 255 / 0.08) inset, 0 26px 44px -18px rgb(0 0 0 / 0.95); }
  .hit:focus-visible .frame { outline: 2px solid var(--focus); outline-offset: 3px; }
  .status-slot { position: absolute; left: 8px; bottom: 8px; right: 8px; display: flex; }
  .caption { display: grid; gap: 2px; padding: 0 2px; min-width: 0; }
  .caption strong { font-weight: 600; font-size: 0.92rem; line-height: 1.3; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
  .caption small { color: var(--text-3); font-size: 0.8rem; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
  .over { position: absolute; top: 0; left: 0; right: 0; aspect-ratio: 2 / 3; pointer-events: none; }
  .over > * { pointer-events: auto; }
  .save, .quick { position: absolute; display: grid; place-items: center; border-radius: 50%; transition: opacity 220ms var(--ease-out), transform 320ms var(--ease-spring), background var(--t), color var(--t); }
  .save { top: 8px; right: 8px; width: 32px; height: 32px; background: rgb(7 8 11 / 0.62); backdrop-filter: blur(10px); color: var(--text); opacity: 0; transform: scale(0.8); }
  .save.on { opacity: 1; transform: none; color: var(--accent); }
  .quick { right: 10px; bottom: 18px; width: 40px; height: 40px; background: rgb(255 255 255 / 0.92); color: #0b0c0f; box-shadow: 0 10px 24px -8px rgb(0 0 0 / 0.7); opacity: 0; transform: scale(0.7); }
  .card:hover .save, .card:has(:focus-visible) .save, .card:hover .quick, .quick:focus-visible { opacity: 1; transform: none; }
  .save:hover { background: rgb(7 8 11 / 0.86); }
  .quick:hover { background: var(--accent); }
  .save:active, .quick:active { transform: scale(0.9); }
  /* No hover on touch: the bookmark stays, and the title's page has Request. */
  @media (hover: none) { .save { opacity: 1; transform: none; } .quick { display: none; } }
</style>
