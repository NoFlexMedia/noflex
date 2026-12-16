<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script>
  import Check from "phosphor-svelte/lib/Check";
  import DotsThreeVertical from "phosphor-svelte/lib/DotsThreeVertical";
  import Play from "phosphor-svelte/lib/Play";
  import BookOpen from "phosphor-svelte/lib/BookOpen";
  import Headphones from "phosphor-svelte/lib/Headphones";
  import { tilt } from "$lib/actions/index.js";
  import { kindLabel, readFraction } from "$lib/books.js";
  import { player, subtitleFor } from "$lib/playback.svelte.js";
  import { audiobook } from "$lib/audiobook.svelte.js";
  import { markMorph } from "$lib/transition.js";
  import { isContainer, playTitle } from "$lib/workActions.svelte.js";
  import { openWorkMenu, pointAnchor, workMenu } from "$lib/workMenu.svelte.js";
  import Artwork from "$components/Artwork.svelte";

  /** `key` must be unique on the page; it scopes the poster morph. */
  let { work, key = work.id, wide = false, width = wide ? 340 : 190, meta = null, eager = false, match = null } = $props();

  let card = $state();
  let link = $state();
  let more = $state();
  let progress = $derived.by(() => {
    const data = work.userData;
    if (work.kind === "BOOK") return readFraction(data);
    if (!data || data.played || !data.positionMs || !work.runtimeMs) return null;
    return Math.min(1, data.positionMs / work.runtimeMs);
  });
  let verb = $derived(work.kind === "BOOK" ? "Read" : work.kind === "AUDIO_BOOK" ? "Listen to" : "Play");
  let PlayGlyph = $derived(work.kind === "BOOK" ? BookOpen : work.kind === "AUDIO_BOOK" ? Headphones : Play);
  // Where a list asks for the series, an episode or a season leads with it: "Low Water"
  // or "Season 2" means nothing on its own. Unmatched episodes are only titled with their number.
  let series = $derived(work.kind === "EPISODE" || work.kind === "SEASON" ? work.seriesTitle : null);
  let heading = $derived(series ?? work.title);
  let episodeTitle = $derived(series && !/^episode \d+$/i.test(work.title) ? work.title : "");
  let label = $derived(series ? [series, subtitleFor(work), episodeTitle].filter(Boolean).join(", ") : work.title);
  let line = $derived(meta ?? ([subtitleFor(work), episodeTitle, work.kind !== "EPISODE" && !series ? kindLabel(work.kind) : "", work.server?.name].filter(Boolean).join(" · ")));
  let href = $derived(work.server ? `/works/${work.id}?server=${work.server.id}` : `/works/${work.id}`);

  let playing = $derived(player.preparing === work.id || audiobook.preparing === work.id);
  let playable = $derived(!isContainer(work));

  // ---- the card's menu: the kebab, a right click, or a long press -------------
  let menuOpen = $derived(workMenu.open && workMenu.request?.card === card);
  function menu(anchor, sheet) {
    openWorkMenu({ work, heading, line, key, card, anchor, returnTo: sheet ? link : more ?? link, sheet });
  }
  // A long press opens it as a sheet. Moving the finger (a scroll) cancels, and
  // the click its release would make is swallowed so the title doesn't open too.
  const PRESS_MS = 500;
  const SLOP = 10;
  let press = null;
  let swallow = false;
  function pressDown(event) {
    if (event.pointerType !== "touch" || !event.isPrimary) return;
    clearTimeout(press?.timer);
    press = { x: event.clientX, y: event.clientY, timer: setTimeout(longPress, PRESS_MS) };
  }
  function pressMove(event) {
    if (press && Math.hypot(event.clientX - press.x, event.clientY - press.y) > SLOP) pressEnd();
  }
  function pressEnd() {
    clearTimeout(press?.timer);
    press = null;
    // No click follows a press some browsers took as their own; don't eat the next tap.
    if (swallow) setTimeout(() => (swallow = false), 400);
  }
  function longPress() {
    clearTimeout(press?.timer);
    press = null;
    swallow = true;
    navigator.vibrate?.(8);
    menu(card, true);
  }
  // Ending a long press makes no click, so no focus moves out of the sheet it opened either.
  function touchEnd(event) {
    if (swallow) event.preventDefault();
  }
  function open(event) {
    if (swallow) { event.preventDefault(); swallow = false; return; }
    markMorph(key, work.id, card);
  }
  function contextMenu(event) {
    event.preventDefault();
    if (swallow || press || matchMedia("(hover: none)").matches) {
      // A touch's own long press (Android's) beat the timer to it.
      if (press) longPress();
      return;
    }
    // From the keyboard (the menu key, Shift+F10) there's no point to open at.
    const keyboard = event.button !== 2 || (!event.clientX && !event.clientY);
    menu(keyboard ? more : pointAnchor(event.clientX, event.clientY), false);
  }
</script>

<!-- svelte-ignore a11y_no_static_element_interactions -->
<div class="card" class:wide bind:this={card} data-morph={key} data-work={work.id} oncontextmenu={contextMenu} onpointerdown={pressDown} onpointermove={pressMove} onpointerup={pressEnd} onpointercancel={pressEnd} ontouchend={touchEnd}>
  <!-- Preloading a linked server's title would switch servers for a page we may not open. -->
  <a class="hit" {href} bind:this={link} data-sveltekit-preload-data={work.server ? "off" : undefined} onclick={open} aria-label={match ? `${label}, ${match}` : label}>
    <div class="frame" use:tilt>
      <Artwork {work} kind={wide ? "thumb" : "poster"} {width} {eager} contain={!wide && work.kind === "AUDIO_BOOK"} />
      <span class="glare" aria-hidden="true"></span>
      {#if work.userData?.played}<span class="watched" title="Watched"><Check size={13} weight="bold" /></span>{/if}
      {#if wide}<span class="wide-title"><strong>{heading}</strong>{#if line}<small>{line}</small>{/if}</span>{/if}
      {#if progress != null}<span class="progress" aria-label="{Math.round(progress * 100)}% {work.kind === "BOOK" ? "read" : work.kind === "AUDIO_BOOK" ? "listened" : "watched"}"><span style:width="{progress * 100}%"></span></span>{/if}
    </div>
    {#if !wide}
      <span class="caption"><strong>{heading}</strong>{#if line}<small>{line}</small>{/if}{#if match}<small class="match">{match}</small>{/if}</span>
    {/if}
  </a>
  <!-- Over the artwork, whichever shape it is, and beside the link rather than in it. -->
  <div class="over">
    {#if playable}
      <button class="quick-play" class:busy={playing} class:book={PlayGlyph !== Play} aria-label="{verb} {label}" onclick={() => playTitle(work)} disabled={playing}>
        {#if playing}<span class="spinner sm"></span>{:else}<PlayGlyph size={16} weight="fill" />{/if}
      </button>
    {/if}
    <button class="more" bind:this={more} aria-label="More for {label}" aria-haspopup="menu" aria-expanded={menuOpen} onclick={() => menu(more, false)}><DotsThreeVertical size={18} weight="bold" /></button>
  </div>
</div>

<style>
  .card { position: relative; min-width: 0; }
  .hit { display: grid; gap: 10px; outline: none; }
  .frame {
    position: relative;
    border-radius: var(--r);
    transform: perspective(900px) rotateX(var(--rx, 0deg)) rotateY(var(--ry, 0deg)) translateZ(0);
    transition: transform var(--t-lift) var(--ease-out), box-shadow 400ms var(--ease-out), scale var(--t-release) var(--ease-spring);
    box-shadow: 0 1px 0 rgb(255 255 255 / 0.05) inset, 0 8px 22px -14px rgb(0 0 0 / 0.9);
    will-change: transform;
  }
  .frame :global(.art) { outline: 1px solid rgb(255 255 255 / 0.06); outline-offset: -1px; }
  .frame:global([data-tilting]) { transition: transform 120ms linear, box-shadow 400ms var(--ease-out), scale var(--t-release) var(--ease-spring); }
  /* A press sinks the poster; `scale` composes with the tilt transform. */
  .hit:active .frame { scale: var(--press); transition-duration: var(--t-lift), 400ms, var(--t-press); }
  .hit:hover .frame, .hit:focus-visible .frame { box-shadow: 0 1px 0 rgb(255 255 255 / 0.08) inset, 0 26px 44px -18px rgb(0 0 0 / 0.95); }
  .hit:hover .frame:not(:global([data-tilting])) { transform: translateY(var(--lift)); }
  .hit:focus-visible .frame { outline: 2px solid var(--focus); outline-offset: 3px; }
  .glare { position: absolute; inset: 0; border-radius: inherit; pointer-events: none; opacity: 0; background: radial-gradient(circle at var(--gx, 50%) var(--gy, 0%), rgb(255 255 255 / 0.22), transparent 55%); mix-blend-mode: soft-light; transition: opacity 300ms var(--ease-out); }
  .frame:global([data-tilting]) .glare { opacity: 1; }
  .caption { display: grid; gap: 2px; padding: 0 2px; min-width: 0; }
  .caption strong, .wide-title strong { font-weight: 600; font-size: 0.92rem; line-height: 1.3; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; transition: color var(--t); }
  .caption small, .wide-title small { color: var(--text-3); font-size: 0.8rem; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
  /* Why search found it, in the accent as every client marks it. */
  .caption .match { color: var(--accent); font-weight: 600; }
  .hit:hover .caption strong { color: #fff; }
  .wide-title { position: absolute; inset: auto 0 0 0; display: grid; gap: 1px; padding: 40px 14px 14px; border-radius: 0 0 var(--r) var(--r); background: linear-gradient(to top, rgb(0 0 0 / 0.85), transparent); pointer-events: none; }
  .watched { position: absolute; top: 8px; left: 8px; display: grid; place-items: center; width: 22px; height: 22px; border-radius: 50%; background: var(--accent); color: var(--accent-ink); box-shadow: var(--shadow-1); }
  .progress { position: absolute; left: 10px; right: 10px; bottom: 9px; height: 3px; border-radius: 9px; background: rgb(255 255 255 / 0.22); overflow: hidden; }
  .wide .progress { bottom: 7px; }
  .progress span { display: block; height: 100%; border-radius: inherit; background: var(--accent); }
  .over { position: absolute; top: 0; left: 0; right: 0; aspect-ratio: 2 / 3; pointer-events: none; }
  .wide .over { aspect-ratio: 16 / 9; }
  .over > * { pointer-events: auto; }
  .quick-play {
    position: absolute;
    right: 10px;
    bottom: 18px;
    display: grid;
    place-items: center;
    width: 40px;
    height: 40px;
    border-radius: 50%;
    background: rgb(255 255 255 / 0.92);
    color: #0b0c0f;
    box-shadow: 0 10px 24px -8px rgb(0 0 0 / 0.7);
    opacity: 0;
    transform: scale(0.7);
    transition: opacity 260ms var(--ease-out), transform 360ms var(--ease-spring), background var(--t);
  }
  .quick-play :global(svg) { margin-left: 2px; }
  .quick-play.book :global(svg) { margin-left: 0; }
  .card:hover .quick-play, .quick-play:focus-visible, .quick-play.busy { opacity: 1; transform: none; }
  .quick-play:hover { background: var(--accent); }
  .quick-play:active { transform: scale(0.9); }
  .wide .quick-play { right: 14px; }
  /* The menu's button shows on hover, as Play does, and for keys. */
  .more {
    position: absolute;
    top: 8px;
    right: 8px;
    display: grid;
    place-items: center;
    width: 32px;
    height: 32px;
    border-radius: 50%;
    background: rgb(7 8 11 / 0.62);
    backdrop-filter: blur(10px);
    color: var(--text);
    opacity: 0;
    transform: scale(0.8);
    transition: opacity 220ms var(--ease-out), transform 320ms var(--ease-spring), background var(--t);
  }
  .card:hover .more, .card:has(:focus-visible) .more, .more[aria-expanded="true"] { opacity: 1; transform: none; }
  .more:hover, .more[aria-expanded="true"] { background: rgb(7 8 11 / 0.86); }
  .more:active { transform: scale(0.9); }
  .wide .more { top: 10px; right: 10px; }
  /* Touch has the long press instead: the system's callout and a text selection would fight it. */
  @media (hover: none) {
    .quick-play, .more { display: none; }
    .card { -webkit-touch-callout: none; user-select: none; -webkit-user-select: none; }
  }
</style>
