<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<!-- The queue (DESIGN.md Music): what played above a quiet divider, what's next
     below it — tracks the listener added under "Playing next", then the rest
     under "From <source>". Rows drag to reorder by their handle (or move with
     the keyboard), and remove with their ✕ or a swipe left; Clear empties a
     section. Tracks the guest DJ or autoplay slipped in say so. The DJ and
     autoplay are chosen at the top. -->
<script>
  import { tick } from "svelte";
  import { flip } from "svelte/animate";
  import { expoOut } from "svelte/easing";
  import { fade } from "svelte/transition";
  import DotsSixVertical from "phosphor-svelte/lib/DotsSixVertical";
  import Infinity from "phosphor-svelte/lib/Infinity";
  import UserSound from "phosphor-svelte/lib/UserSound";
  import X from "phosphor-svelte/lib/X";
  import { goto } from "$app/navigation";
  import { timecode } from "$format";
  import { sections } from "$music/order";
  import { clearSource, music, moveItem, playItem, removeItems, setAutoplay, setDj } from "$lib/music/player.svelte.js";
  import Chip from "$components/ui/Chip.svelte";
  import Dialog from "$components/ui/Dialog.svelte";
  import Select from "$components/ui/Select.svelte";
  import VoiceButton from "$components/ui/VoiceButton.svelte";
  import { saveQueueAsPlaylist } from "$lib/music/playlists.js";
  import { attempt, motionMs, toast } from "$lib/ui.svelte.js";
  import EqGlyph from "$components/music/browse/EqGlyph.svelte";
  import HiddenMark from "$components/music/browse/HiddenMark.svelte";
  import Art from "./Art.svelte";

  /** `portal`: Now playing, so the save dialog shows over it. */
  let { onclose, portal = undefined } = $props();

  // ---- keeping the queue as a playlist --------------------------------------------
  let saving = $state(false);
  let naming = $state(false);
  let name = $state("");
  async function save(event) {
    event.preventDefault();
    if (!name.trim() || saving) return;
    saving = true;
    const id = await attempt(() => saveQueueAsPlaylist(name.trim()));
    saving = false;
    if (!id) return;
    naming = false;
    toast(`Saved as “${name.trim()}”`, "success", { label: "View", run: () => { music.expanded = false; goto(`/music/playlists/${id}`); } });
  }

  const DJS = [
    { value: "", label: "No guest DJ", hint: "Only what you queued" },
    { value: "FRIENDLY", label: "Friendly", hint: "Crowd-pleasers like what’s playing" },
    { value: "DEEP_CUTS", label: "Deep cuts", hint: "Album tracks and B-sides" },
    { value: "ECLECTIC", label: "Eclectic", hint: "Anything, for a change of direction" },
    { value: "TIME_MACHINE", label: "Time machine", hint: "Music from the same few years" },
  ];
  const ORIGIN = { DJ: { label: "DJ", icon: UserSound }, AUTOPLAY: { label: "Autoplay", icon: Infinity } };

  let parts = $derived(sections(music.items, music.current?.itemId ?? null));
  let current = $derived(music.current);
  let more = $derived(Math.max(0, (music.queue?.length ?? 0) - music.items.length));

  // ---- dragging ------------------------------------------------------------------
  // The row follows the pointer; the gap opens where it would land, among the upcoming rows only.
  let dragging = $state(null);
  let list = $state();
  function grab(event, item) {
    if (event.button > 0) return;
    event.preventDefault();
    const row = event.currentTarget.closest("[data-item]");
    const rect = row.getBoundingClientRect();
    dragging = { id: item.itemId, startY: event.clientY, dy: 0, height: rect.height, over: item.itemId };
    event.currentTarget.setPointerCapture(event.pointerId);
  }
  function drag(event) {
    if (!dragging) return;
    dragging.dy = event.clientY - dragging.startY;
    const rows = [...list.querySelectorAll("[data-upcoming]")];
    const hit = rows.find((row) => { const box = row.getBoundingClientRect(); return event.clientY >= box.top && event.clientY < box.bottom; });
    if (hit) dragging.over = Number(hit.dataset.item);
  }
  function drop() {
    if (!dragging) return;
    const { id, over, dy } = dragging;
    dragging = null;
    if (over === id) return;
    const upcoming = [...parts.next, ...parts.rest];
    const from = upcoming.findIndex((item) => item.itemId === id);
    const to = upcoming.findIndex((item) => item.itemId === over);
    if (from < 0 || to < 0) return;
    // Dropped below its old place it goes after the row it's over, above it before.
    const after = dy > 0 ? upcoming[to].itemId : to === 0 ? current?.itemId ?? null : upcoming[to - 1].itemId;
    moveItem(id, after === id ? null : after);
  }
  /** Alt+Arrow moves a row by one with the keyboard. */
  async function nudge(event, item) {
    if (!event.altKey || !["ArrowUp", "ArrowDown"].includes(event.key)) return;
    event.preventDefault();
    const upcoming = [...parts.next, ...parts.rest];
    const at = upcoming.findIndex((each) => each.itemId === item.itemId);
    const to = event.key === "ArrowUp" ? at - 1 : at + 1;
    if (to < 0 || to >= upcoming.length) return;
    const after = event.key === "ArrowDown" ? upcoming[to].itemId : to === 0 ? current?.itemId ?? null : upcoming[to - 1].itemId;
    moveItem(item.itemId, after);
    await tick();
    list?.querySelector(`[data-item="${item.itemId}"] .grip`)?.focus();
  }

  // ---- swiping a row away, on touch --------------------------------------------------
  let swipe = $state(null);
  function touchStart(event, item) { if (event.pointerType === "touch") swipe = { id: item.itemId, x: event.clientX, dx: 0 }; }
  function touchMove(event) { if (swipe) swipe.dx = Math.min(0, event.clientX - swipe.x); }
  function touchEnd() {
    if (swipe && swipe.dx < -90) removeItems([swipe.id]);
    swipe = null;
  }
</script>

{#snippet row(item, upcoming)}
  {@const track = item.track}
  {@const origin = ORIGIN[item.origin]}
  <!-- svelte-ignore a11y_no_static_element_interactions -->
  <div
    class="entry"
    class:played={!upcoming && item.itemId !== current?.itemId}
    class:hidden-track={!!item.hidden}
    class:lifted={dragging?.id === item.itemId}
    class:target={dragging && dragging.over === item.itemId && dragging.id !== item.itemId}
    data-item={item.itemId}
    data-upcoming={upcoming ? "" : undefined}
    style:translate={dragging?.id === item.itemId ? `0 ${dragging.dy}px` : swipe?.id === item.itemId ? `${swipe.dx}px 0` : undefined}
    onpointerdown={(event) => upcoming && touchStart(event, item)}
    onpointermove={touchMove}
    onpointerup={touchEnd}
    onpointercancel={touchEnd}
  >
    <button class="play" onclick={() => playItem(item.itemId)} disabled={!track} aria-label="Play {track?.title ?? 'this track'}">
      <span class="thumb"><Art work={track} size={40} />{#if item.itemId === current?.itemId}<span class="mark" aria-hidden="true"><EqGlyph playing={music.playing} /></span>{/if}</span>
      <span class="what">
        <strong>{track?.title ?? "Unavailable"}</strong>
        <small>{track?.musicTrack?.artistCredit ?? ""}</small>
      </span>
    </button>
    {#if origin}<Chip label={origin.label} icon={origin.icon} look="outline" class="origin" />{/if}
    <span class="time tabular">{#if item.hidden}<HiddenMark />{/if}{track?.runtimeMs ? timecode(track.runtimeMs) : ""}</span>
    {#if upcoming}
      <button class="icon-btn sm remove" aria-label="Remove {track?.title ?? 'this track'} from the queue" onclick={() => removeItems([item.itemId])}><X size={15} /></button>
      <button class="icon-btn sm grip" aria-label="Move {track?.title ?? 'this track'}; Alt and an arrow key move it too" onpointerdown={(event) => grab(event, item)} onpointermove={drag} onpointerup={drop} onpointercancel={() => (dragging = null)} onkeydown={(event) => nudge(event, item)}><DotsSixVertical size={18} /></button>
    {/if}
  </div>
{/snippet}

<div class="head">
  <h3>Queue</h3>
  <span class="head-actions">
    {#if music.items.length && !music.remote}<button class="btn ghost sm" onclick={() => { name = music.queue?.title ?? ""; naming = true; }}>Save as playlist</button>{/if}
    <button class="btn ghost sm" onclick={onclose}>Done</button>
  </span>
</div>

<div class="body" bind:this={list}>
  {#if music.queue?.id}
    <div class="options">
      <Select value={music.queue?.dj ?? ""} items={DJS} label="Guest DJ" onchange={(value) => setDj(value || null)} />
      <label class="toggle"><input type="checkbox" class="switch" checked={!!music.queue?.autoplay} onchange={(event) => setAutoplay(event.currentTarget.checked)} disabled={music.queue?.radio} /><span>{music.queue?.radio ? "A radio never ends" : "Keep playing similar music"}</span></label>
    </div>
  {/if}

  {#if parts.played.length}
    <ol class="entries">{#each parts.played as item (item.itemId)}<li animate:flip={{ duration: motionMs(280), easing: expoOut }} out:fade={{ duration: motionMs(160) }}>{@render row(item, false)}</li>{/each}</ol>
    <hr class="rule" aria-hidden="true" />
  {/if}

  {#if current}
    <p class="label">Now playing</p>
    <ol class="entries now"><li>{@render row(current, false)}</li></ol>
  {/if}

  {#if parts.next.length}
    <div class="group"><p class="label">Playing next</p><button class="btn ghost sm" onclick={() => removeItems(parts.next.map((item) => item.itemId))}>Clear</button></div>
    <ol class="entries">{#each parts.next as item (item.itemId)}<li animate:flip={{ duration: motionMs(280), easing: expoOut }} out:fade={{ duration: motionMs(160) }}>{@render row(item, true)}</li>{/each}</ol>
  {/if}

  {#if parts.rest.length}
    <div class="group"><p class="label">From {music.queue?.title ?? "the queue"}</p><button class="btn ghost sm" onclick={clearSource}>Clear</button></div>
    <ol class="entries">{#each parts.rest as item (item.itemId)}<li animate:flip={{ duration: motionMs(280), easing: expoOut }} out:fade={{ duration: motionMs(160) }}>{@render row(item, true)}</li>{/each}</ol>
  {:else if !parts.next.length}
    <p class="empty">{music.queue?.autoplay || music.queue?.radio ? "Similar music follows when this ends." : "Nothing after this. Add tracks with Play next or Add to queue."}</p>
  {/if}
  {#if more}<p class="empty">and {more} more</p>{/if}
</div>

<Dialog bind:open={naming} title="Save as playlist" description="Everything in the queue, in this order." width={440} {portal}>
  <form id="save-queue" onsubmit={save}><span class="with-voice"><input class="input wide" bind:value={name} aria-label="Name" placeholder="Playlist name" maxlength="120" required /><VoiceButton bind:value={name} label="Name" /></span></form>
  {#snippet footer()}
    <button class="btn ghost" type="button" onclick={() => (naming = false)}>Cancel</button>
    <button class="btn primary" type="submit" form="save-queue" disabled={!name.trim() || saving}>{#if saving}<span class="spinner sm"></span>{/if}Save</button>
  {/snippet}
</Dialog>

<style>
  /* Named apart from app.css's .list, .row, .section and .divider, which would lay these out as a settings page's. */
  .head-actions { display: flex; gap: 4px; }
  .wide { width: 100%; }
  .head { display: flex; align-items: center; justify-content: space-between; padding: 12px 12px 8px 16px; border-bottom: 1px solid var(--line); }
  h3 { font-size: 1rem; }
  .body { overflow-y: auto; padding: 8px 8px 16px; scrollbar-width: thin; }
  .options { display: grid; gap: 10px; padding: 6px 8px 14px; }
  .toggle { color: var(--text-2); font-size: 0.86rem; }
  .label { padding: 10px 8px 4px; color: var(--text-3); font-size: 0.76rem; font-weight: 650; letter-spacing: 0.06em; text-transform: uppercase; }
  .group { display: flex; align-items: center; justify-content: space-between; gap: 8px; padding-right: 2px; }
  .rule { margin: 10px 8px; border: none; border-top: 1px solid var(--line); }
  .entries { display: grid; gap: 2px; }
  .entry { position: relative; display: flex; align-items: center; gap: 6px; padding: 4px 4px 4px 6px; border-radius: var(--r); background: transparent; transition: background var(--t), opacity var(--t), box-shadow var(--t); touch-action: pan-y; }
  .entry:hover { background: var(--surface-2); }
  .entry.played { opacity: 0.5; }
  .entry.lifted { z-index: 2; background: var(--surface-3); box-shadow: var(--shadow-2); }
  .entry.target { box-shadow: inset 0 2px 0 var(--accent); }
  .now .entry { background: var(--accent-soft); }
  .play { display: flex; align-items: center; gap: 10px; flex: 1; min-width: 0; text-align: left; }
  .thumb { position: relative; flex: none; width: 40px; height: 40px; border-radius: var(--r-xs); overflow: hidden; }
  .mark { position: absolute; inset: 0; display: grid; place-items: center; background: rgb(7 8 11 / 0.55); }
  .what { display: grid; min-width: 0; }
  .what strong { font-size: 0.88rem; font-weight: 600; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
  .what small { color: var(--text-3); font-size: 0.78rem; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
  .entry :global(.origin) { flex: none; }
  .time { flex: none; display: inline-flex; align-items: center; justify-content: flex-end; gap: 6px; color: var(--text-3); font-size: 0.8rem; min-width: 3.2em; }
  /* Hidden ("Don't play this"), dimmed as the shared track row is: moving on passes over it. */
  .hidden-track .what strong, .hidden-track .what small { color: var(--text-3); }
  .hidden-track .thumb { opacity: 0.5; }
  .remove { opacity: 0; }
  .entry:hover .remove, .remove:focus-visible { opacity: 1; }
  .grip { cursor: grab; touch-action: none; color: var(--text-3); }
  .lifted .grip { cursor: grabbing; }
  .empty { padding: 14px 8px; color: var(--text-3); font-size: 0.86rem; }
  @media (pointer: coarse) { .remove { opacity: 1; } }
</style>
