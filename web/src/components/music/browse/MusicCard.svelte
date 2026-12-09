<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script>
  import DotsThreeVertical from "phosphor-svelte/lib/DotsThreeVertical";
  import Play from "phosphor-svelte/lib/Play";
  import { tilt } from "$lib/actions/index.js";
  import { music, playMusic } from "$lib/music/player.svelte.js";
  import { albumTypeLabel } from "$music/browse";
  import { markMorph } from "$lib/transition.js";
  import { openWorkMenu, pointAnchor, workMenu } from "$lib/workMenu.svelte.js";
  import Cover from "./Cover.svelte";
  import EqGlyph from "./EqGlyph.svelte";

  /**
   * An album (square) or an artist (round) as a card: opens its page, plays
   * from its art, and opens the shared menu as `WorkCard` does. `key` must be
   * unique on the page; it scopes the poster morph. `meta` replaces the line
   * under the title.
   */
  let { work, key = work.id, meta = null, width = 190, eager = false } = $props();

  let card = $state();
  let link = $state();
  let more = $state();
  let artist = $derived(work.kind === "ARTIST");
  let line = $derived(meta ?? (artist ? "Artist" : [work.musicAlbum?.artistCredit, albumTypeLabel(work.musicAlbum?.albumType), work.year].filter(Boolean).join(" · ")));
  let busy = $derived(music.preparing === work.id);
  // What's playing is from here: the album the track is on, or an artist it's by.
  let playingHere = $derived.by(() => {
    const track = music.current?.track;
    if (!track || music.remote) return false;
    return artist ? (track.musicTrack?.artists ?? []).some((credit) => credit.artist?.id === work.id) : track.parentId === work.id;
  });

  const play = () => playMusic(artist ? { artist: work.id } : { album: work.id });

  // ---- the menu: the kebab, a right click, or a long press -------------------------
  let menuOpen = $derived(workMenu.open && workMenu.request?.card === card);
  function menu(anchor, sheet) {
    openWorkMenu({ work, heading: work.title, line, key, card, anchor, returnTo: sheet ? link : more ?? link, sheet });
  }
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
    if (swallow) setTimeout(() => (swallow = false), 400);
  }
  function longPress() {
    clearTimeout(press?.timer);
    press = null;
    swallow = true;
    navigator.vibrate?.(8);
    menu(card, true);
  }
  function touchEnd(event) { if (swallow) event.preventDefault(); }
  function open(event) {
    if (swallow) { event.preventDefault(); swallow = false; return; }
    markMorph(key, work.id, card);
  }
  function contextMenu(event) {
    event.preventDefault();
    if (swallow || press || matchMedia("(hover: none)").matches) {
      if (press) longPress();
      return;
    }
    const keyboard = event.button !== 2 || (!event.clientX && !event.clientY);
    menu(keyboard ? more : pointAnchor(event.clientX, event.clientY), false);
  }
</script>

<!-- svelte-ignore a11y_no_static_element_interactions -->
<div class="card" class:artist bind:this={card} data-morph={key} data-work={work.id} oncontextmenu={contextMenu} onpointerdown={pressDown} onpointermove={pressMove} onpointerup={pressEnd} onpointercancel={pressEnd} ontouchend={touchEnd}>
  <a class="hit" href="/works/{work.id}" bind:this={link} onclick={open} aria-label={line ? `${work.title}, ${line}` : work.title}>
    <div class="frame" use:tilt><Cover {work} {width} {eager} />{#if playingHere}<span class="now" aria-hidden="true"><EqGlyph playing={music.playing} /></span>{/if}</div>
    <span class="caption"><strong>{work.title}</strong>{#if line}<small>{line}</small>{/if}</span>
  </a>
  <div class="over">
    <button class="quick-play" class:busy aria-label="Play {work.title}" onclick={play} disabled={busy}>
      {#if busy}<span class="spinner sm"></span>{:else}<Play size={16} weight="fill" />{/if}
    </button>
    <button class="more" bind:this={more} aria-label="More for {work.title}" aria-haspopup="menu" aria-expanded={menuOpen} onclick={() => menu(more, false)}><DotsThreeVertical size={18} weight="bold" /></button>
  </div>
</div>

<style>
  .card { position: relative; min-width: 0; }
  .hit { display: grid; gap: 10px; outline: none; }
  .frame { position: relative; border-radius: var(--r); transform: perspective(900px) rotateX(var(--rx, 0deg)) rotateY(var(--ry, 0deg)) translateZ(0); transition: transform var(--t-lift) var(--ease-out), box-shadow 400ms var(--ease-out), scale var(--t-release) var(--ease-spring); box-shadow: 0 8px 22px -14px rgb(0 0 0 / 0.9); will-change: transform; }
  .artist .frame { border-radius: 50%; }
  .frame:global([data-tilting]) { transition: transform 120ms linear, box-shadow 400ms var(--ease-out), scale var(--t-release) var(--ease-spring); }
  .hit:active .frame { scale: var(--press); transition-duration: var(--t-lift), 400ms, var(--t-press); }
  .hit:hover .frame, .hit:focus-visible .frame { box-shadow: 0 26px 44px -18px rgb(0 0 0 / 0.95); }
  .hit:hover .frame:not(:global([data-tilting])) { transform: translateY(var(--lift)); }
  .hit:focus-visible .frame { outline: 2px solid var(--focus); outline-offset: 3px; }
  /* The playing album's or artist's mark: the live bars on the scrim, at the art's foot. */
  .now { position: absolute; left: 10px; bottom: 10px; display: grid; place-items: center; width: 30px; height: 30px; border-radius: 50%; background: rgb(7 8 11 / 0.7); backdrop-filter: blur(10px); animation: settle 360ms var(--ease-spring); }
  .artist .now { left: 10%; bottom: 10%; }
  @keyframes settle { from { transform: scale(0.6); opacity: 0; } }
  @media (prefers-reduced-motion: reduce) { .now { animation: none; } }
  .caption { display: grid; gap: 2px; padding: 0 2px; min-width: 0; }
  .artist .caption { justify-items: center; text-align: center; }
  .caption strong { font-weight: 600; font-size: 0.92rem; line-height: 1.3; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; max-width: 100%; }
  .caption small { color: var(--text-3); font-size: 0.8rem; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; max-width: 100%; }
  .hit:hover .caption strong { color: #fff; }
  .over { position: absolute; top: 0; left: 0; right: 0; aspect-ratio: 1; pointer-events: none; }
  .over > * { pointer-events: auto; }
  .quick-play { position: absolute; right: 10px; bottom: 10px; display: grid; place-items: center; width: 40px; height: 40px; border-radius: 50%; background: rgb(255 255 255 / 0.92); color: #0b0c0f; box-shadow: 0 10px 24px -8px rgb(0 0 0 / 0.7); opacity: 0; transform: scale(0.7); transition: opacity 260ms var(--ease-out), transform 360ms var(--ease-spring), background var(--t); }
  .artist .quick-play { right: 8%; bottom: 8%; }
  .quick-play :global(svg) { margin-left: 2px; }
  .card:hover .quick-play, .quick-play:focus-visible, .quick-play.busy { opacity: 1; transform: none; }
  .quick-play:hover { background: var(--accent); }
  .quick-play:active { transform: scale(0.9); }
  .more { position: absolute; top: 8px; right: 8px; display: grid; place-items: center; width: 32px; height: 32px; border-radius: 50%; background: rgb(7 8 11 / 0.62); backdrop-filter: blur(10px); color: var(--text); opacity: 0; transform: scale(0.8); transition: opacity 220ms var(--ease-out), transform 320ms var(--ease-spring), background var(--t); }
  .artist .more { top: 4%; right: 4%; }
  .card:hover .more, .card:has(:focus-visible) .more, .more[aria-expanded="true"] { opacity: 1; transform: none; }
  .more:hover, .more[aria-expanded="true"] { background: rgb(7 8 11 / 0.86); }
  @media (hover: none) {
    .quick-play, .more { display: none; }
    .card { -webkit-touch-callout: none; user-select: none; -webkit-user-select: none; }
  }
</style>
