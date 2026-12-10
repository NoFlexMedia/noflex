<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script>
  import DotsThreeVertical from "phosphor-svelte/lib/DotsThreeVertical";
  import { timecode } from "$format";
  import { music } from "$lib/music/player.svelte.js";
  import { discs, featured } from "$music/browse";
  import { openWorkMenu, pointAnchor } from "$lib/workMenu.svelte.js";
  import Cover from "./Cover.svelte";
  import EqGlyph from "./EqGlyph.svelte";
  import HiddenMark from "./HiddenMark.svelte";

  /**
   * Tracks as rows (DESIGN.md Music): number, title, featured artists, length.
   * `onplay(track)` starts playback from a row. `numbered` shows each track's
   * own number and splits discs under "Disc N" when there's more than one (an
   * album); otherwise rows count from 1 and `art` and `artists` add the cover
   * and the performers (a list of tracks from anywhere). A track the
   * listener hid is dimmed, with an eye-slash before its length; it still
   * plays when pressed.
   */
  let { tracks = [], onplay, numbered = false, art = false, artists = !numbered, label = "Tracks" } = $props();

  let groups = $derived(numbered ? discs(tracks) : [{ disc: 1, tracks }]);
  let split = $derived(numbered && groups.length > 1);
  let current = $derived(music.current?.track?.id ?? null);

  const line = (track) => [artists ? track.musicTrack?.artistCredit : null].filter(Boolean).join(" · ");

  // ---- the shared menu: a right click, the kebab, or a long press --------------------------
  function menu(track, row, anchor, sheet) {
    openWorkMenu({ work: track, heading: track.title, line: track.musicTrack?.artistCredit ?? "", key: null, card: row, anchor, returnTo: row.querySelector(".play"), sheet });
  }
  let press = null;
  let swallow = false;
  function pressDown(event, track) {
    if (event.pointerType !== "touch" || !event.isPrimary) return;
    clearTimeout(press?.timer);
    const row = event.currentTarget;
    press = { x: event.clientX, y: event.clientY, timer: setTimeout(() => { press = null; swallow = true; navigator.vibrate?.(8); menu(track, row, row, true); }, 500) };
  }
  function pressMove(event) {
    if (press && Math.hypot(event.clientX - press.x, event.clientY - press.y) > 10) pressEnd();
  }
  function pressEnd() {
    clearTimeout(press?.timer);
    press = null;
    if (swallow) setTimeout(() => (swallow = false), 400);
  }
  function contextMenu(event, track) {
    event.preventDefault();
    if (swallow || matchMedia("(hover: none)").matches) return;
    const row = event.currentTarget;
    const keyboard = event.button !== 2 || (!event.clientX && !event.clientY);
    menu(track, row, keyboard ? row.querySelector(".more") : pointAnchor(event.clientX, event.clientY), false);
  }
  function play(track) {
    if (swallow) { swallow = false; return; }
    onplay?.(track);
  }
</script>

<div class="tracks" role="list" aria-label={label}>
  {#each groups as group (group.disc)}
    {#if split}<h3 class="disc">Disc {group.disc}</h3>{/if}
    {#each group.tracks as track, index (track.id)}
      {@const playing = current === track.id}
      {@const guests = featured(track)}
      <!-- svelte-ignore a11y_no_static_element_interactions -->
      <div class="row" class:playing class:with-art={art} class:hidden-track={!!track.userData?.hidden} role="listitem" oncontextmenu={(event) => contextMenu(event, track)} onpointerdown={(event) => pressDown(event, track)} onpointermove={pressMove} onpointerup={pressEnd} onpointercancel={pressEnd}>
        <button class="play" aria-label="Play {track.title}" aria-current={playing ? "true" : undefined} onclick={() => play(track)} disabled={music.preparing != null && music.preparing === track.id}>
          <span class="num tabular">
            {#if playing}<EqGlyph playing={music.playing} />{:else if music.preparing === track.id}<span class="spinner sm"></span>{:else}{numbered ? track.indexNumber ?? "–" : index + 1}{/if}
          </span>
          {#if art}<span class="thumb"><Cover work={track} width={44} /></span>{/if}
          <span class="what">
            <strong>{track.title}</strong>
            {#if guests.length || line(track)}<small>{#if line(track)}{line(track)}{/if}{#if guests.length}{line(track) ? " · " : ""}<span class="feat">feat. {guests.map((artist) => artist.title).join(", ")}</span>{/if}</small>{/if}
          </span>
          <span class="time tabular">{#if track.userData?.hidden}<HiddenMark />{/if}{track.runtimeMs ? timecode(track.runtimeMs) : ""}</span>
        </button>
        <button class="icon-btn sm more" aria-label="More for {track.title}" aria-haspopup="menu" onclick={(event) => menu(track, event.currentTarget.closest(".row"), event.currentTarget, false)}><DotsThreeVertical size={18} weight="bold" /></button>
      </div>
    {/each}
  {/each}
</div>

<style>
  .tracks { display: grid; }
  .disc { margin: 18px 0 6px; padding: 0 12px; font-size: 0.8rem; font-weight: 650; letter-spacing: 0.04em; color: var(--text-3); text-transform: uppercase; }
  .disc:first-child { margin-top: 0; }
  .row { position: relative; display: flex; align-items: center; border-radius: var(--r-s); transition: background var(--t); }
  .row:hover, .row:focus-within { background: var(--surface-2); }
  .play { flex: 1; min-width: 0; display: grid; grid-template-columns: 32px minmax(0, 1fr) auto; align-items: center; gap: 12px; min-height: 52px; padding: 6px 4px 6px 12px; text-align: left; border-radius: inherit; outline: none; }
  .with-art .play { grid-template-columns: 32px 44px minmax(0, 1fr) auto; }
  .play:focus-visible { box-shadow: inset 0 0 0 2px var(--focus); }
  .play:active { transform: scale(0.99); }
  .num { display: grid; place-items: center; color: var(--text-3); font-size: 0.86rem; }
  .thumb { width: 44px; }
  .thumb :global(.art) { border-radius: var(--r-xs); }
  .what { display: grid; min-width: 0; gap: 1px; }
  .what strong { font-weight: 550; font-size: 0.94rem; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
  .what small { color: var(--text-3); font-size: 0.8rem; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
  .feat { color: var(--text-2); }
  .playing .what strong { color: var(--accent); }
  .time { display: inline-flex; align-items: center; gap: 6px; color: var(--text-3); font-size: 0.84rem; padding-left: 8px; }
  /* Hidden ("Don't play this"): its words drop to the faintest tone and its art to half. */
  .hidden-track .what strong, .hidden-track .what small, .hidden-track .feat { color: var(--text-3); }
  .hidden-track .thumb { opacity: 0.5; }
  .more { flex: none; margin-right: 4px; opacity: 0; transition: opacity var(--t); }
  .row:hover .more, .row:focus-within .more { opacity: 1; }
  @media (hover: none) {
    .more { opacity: 1; }
    .row { -webkit-touch-callout: none; user-select: none; -webkit-user-select: none; }
  }
</style>
