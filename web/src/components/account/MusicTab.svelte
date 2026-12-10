<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<!-- Settings → Playback → Music (DESIGN.md Music): quality on Wi-Fi and on
     mobile data, downloads (their quality, the playback cache, what they take
     of this browser's storage), sweet fades and their longest overlap, loudness leveling, the
     equalizer, and autoplay. They're this browser's, for these speakers, but
     for the tracks the listener hid, which are theirs everywhere. A
     browser mixes everything at one rate through its own output, so exclusive
     and bit-perfect output and rate matching aren't offered here. -->
<script>
  import DownloadSimple from "phosphor-svelte/lib/DownloadSimple";
  import EyeSlash from "phosphor-svelte/lib/EyeSlash";
  import Faders from "phosphor-svelte/lib/Faders";
  import MusicNotes from "phosphor-svelte/lib/MusicNotes";
  import WifiHigh from "phosphor-svelte/lib/WifiHigh";
  import { QUALITIES } from "$music/delivery";
  import { HiddenTracksStore } from "$houdini";
  import { failure, fetchQuery } from "$lib/graphql.js";
  import { setHidden } from "$lib/music/actions.js";
  import { applySettings } from "$lib/music/player.svelte.js";
  import Cover from "$components/music/browse/Cover.svelte";
  import { CACHE_SIZES, musicSettings, OVERLAP_RANGE } from "$lib/music/settings.svelte.js";
  import { offline } from "$lib/music/offline/offline.svelte.js";
  import { bytes } from "$lib/format.js";
  import { confirmAction } from "$lib/ui.svelte.js";
  import Segmented from "$components/ui/Segmented.svelte";
  import Select from "$components/ui/Select.svelte";
  import Equalizer from "$components/music/player/Equalizer.svelte";

  let settings = $derived(musicSettings.current);
  const qualities = QUALITIES.map((quality) => ({ value: quality.value, label: quality.label, hint: quality.detail }));
  const LEVELING = [
    { value: "off", label: "Off" },
    { value: "track", label: "By track" },
    { value: "album", label: "By album" },
    { value: "auto", label: "Automatic" },
  ];
  const LEVELING_HINT = {
    off: "Every track plays as it was mastered.",
    track: "Every track at the same loudness.",
    album: "Albums at the same loudness, their quiet and loud tracks as mastered.",
    auto: "By album while an album plays in order, by track otherwise.",
  };
  const knowsConnection = typeof navigator !== "undefined" && "connection" in navigator;

  function update(patch) {
    musicSettings.update(patch);
    applySettings();
    if ("cacheMb" in patch) void offline.trimCache().then(measure);
  }

  // ---- what downloads take ----------------------------------------------------------
  const size = (value) => (value ? bytes(value) : "0 B");
  const cacheSizes = CACHE_SIZES.map((mb) => ({ value: String(mb), label: mb === 0 ? "Off" : mb >= 1024 ? `${mb / 1024} GB` : `${mb} MB` }));
  let kept = $derived(Object.values(offline.tracks).reduce((sum, track) => sum + (track.state === "done" ? track.bytes : 0), 0));
  let keptTracks = $derived(Object.values(offline.tracks).filter((track) => track.state === "done").length);
  let storage = $state(null);
  async function measure() {
    try {
      const [estimate, persisted] = await Promise.all([navigator.storage.estimate(), navigator.storage.persisted?.() ?? false]);
      storage = { usage: estimate.usage ?? 0, quota: estimate.quota ?? 0, persisted };
    } catch { storage = null; }
  }
  $effect(() => { kept; offline.cachedBytes; void measure(); });
  // ---- hidden tracks: the server's, latest first ---------------------------------------------
  const hiddenStore = new HiddenTracksStore();
  $effect(() => { if (!offline.away) fetchQuery(hiddenStore); });
  let hidden = $derived($hiddenStore.data?.hiddenTracks ?? []);
  let restoring = $state(new Set());
  async function playAgain(track) {
    restoring = new Set([...restoring, track.id]);
    if (await setHidden(track, false)) await fetchQuery(hiddenStore);
    restoring = new Set([...restoring].filter((id) => id !== track.id));
  }

  async function removeAll() {
    if (await confirmAction({ title: "Remove every download?", message: "Everything kept on this device goes. It all stays on your server.", confirmLabel: "Remove all", danger: true })) {
      await offline.removeAll();
      void measure();
    }
  }
</script>

<div class="stack music-settings">
  <section class="panel">
    <header class="panel-head">
      <span class="panel-icon"><WifiHigh size={19} /></span>
      <div><h2>Streaming quality</h2><p>What this browser asks the server for. Original sends lossless as it is; the others are Opus at that bitrate, or AAC where Opus doesn’t play.</p></div>
    </header>
    <div class="form-grid">
      <label class="field" for="music-wifi">On Wi-Fi<Select id="music-wifi" value={settings.qualityWifi} items={qualities} label="Quality on Wi-Fi" onchange={(value) => update({ qualityWifi: value })} /></label>
      <label class="field" for="music-cellular">On mobile data<Select id="music-cellular" value={settings.qualityCellular} items={qualities} label="Quality on mobile data" onchange={(value) => update({ qualityCellular: value })} />
        <small>{knowsConnection ? "Used on mobile data and with Data Saver on." : "This browser doesn’t say what it’s connected by, so the Wi-Fi quality applies."}</small>
      </label>
    </div>
  </section>

  <section class="panel">
    <header class="panel-head">
      <span class="panel-icon"><DownloadSimple size={19} /></span>
      <div><h2>Downloads</h2><p>Music kept in this browser plays without your server, and goes when you sign out. Listens, favorites and ratings made without the server reach it once it’s back.</p></div>
    </header>
    <div class="form-grid">
      <label class="field" for="music-downloads">Download quality<Select id="music-downloads" value={settings.downloadQuality} items={qualities} label="Download quality" onchange={(value) => update({ downloadQuality: value })} />
        <small>For what you download from now on; apart from streaming quality.</small>
      </label>
      <label class="field" for="music-cache">Keep what you stream<Select id="music-cache" value={String(settings.cacheMb)} items={cacheSizes} label="Playback cache size" onchange={(value) => update({ cacheMb: Number(value) })} />
        <small>Tracks you’ve played, to play again without fetching them; the least recently played go first.</small>
      </label>
    </div>
    <dl class="usage">
      <div><dt>Downloaded</dt><dd>{keptTracks} {keptTracks === 1 ? "track" : "tracks"} · {size(kept)}</dd></div>
      <div><dt>Played and kept</dt><dd>{size(offline.cachedBytes)}</dd></div>
      {#if storage}<div><dt>This browser’s storage</dt><dd>{size(storage.usage)} of {bytes(storage.quota)} used{storage.persisted ? " · kept until you remove it" : " · the browser may clear it when space runs low"}</dd></div>{/if}
      {#if offline.waiting}<div><dt>Waiting for your server</dt><dd>{offline.waiting} {offline.waiting === 1 ? "listen or change" : "listens and changes"}</dd></div>{/if}
    </dl>
    <div class="row-actions">
      <button class="btn sm" disabled={!offline.cachedBytes} onclick={() => offline.clearCache().then(measure)}>Clear played tracks</button>
      <button class="btn sm danger" disabled={!offline.any} onclick={removeAll}>Remove all downloads</button>
    </div>
  </section>

  <section class="panel">
    <header class="panel-head">
      <span class="panel-icon"><MusicNotes size={19} /></span>
      <div><h2>Between tracks</h2><p>Albums always play gaplessly. Sweet fades blend other tracks from how each one ends and the next begins.</p></div>
    </header>
    <div class="stack">
      <label class="toggle"><input type="checkbox" class="switch" checked={settings.sweetFades} onchange={(event) => update({ sweetFades: event.currentTarget.checked })} /><span><strong>Sweet fades</strong><small>Planned by the server from both tracks’ measured loudness.</small></span></label>
      <label class="field overlap" class:dim={!settings.sweetFades}>
        <span>Longest overlap <strong class="tabular">{(settings.maxOverlapMs / 1000).toFixed(1)} s</strong></span>
        <input type="range" min={OVERLAP_RANGE.min} max={OVERLAP_RANGE.max} step={OVERLAP_RANGE.step} value={settings.maxOverlapMs} disabled={!settings.sweetFades} oninput={(event) => update({ maxOverlapMs: Number(event.currentTarget.value) })} aria-valuetext="{(settings.maxOverlapMs / 1000).toFixed(1)} seconds" />
      </label>
      <label class="toggle"><input type="checkbox" class="switch" checked={settings.autoplay} onchange={(event) => update({ autoplay: event.currentTarget.checked })} /><span><strong>Autoplay</strong><small>When a queue runs out, keep going with music like it.</small></span></label>
    </div>
  </section>

  <section class="panel">
    <header class="panel-head">
      <span class="panel-icon"><EyeSlash size={19} /></span>
      <div><h2>Hidden tracks</h2><p>Tracks you said not to play. Radios, mixes, shuffles and autoplay never pick them, and playing their album or playlist passes over them; they still play when you pick one.</p></div>
    </header>
    {#if offline.away}
      <p class="note">Your server can’t be reached.</p>
    {:else if failure($hiddenStore) && !hidden.length}
      <p class="note">{failure($hiddenStore)}</p>
    {:else if !$hiddenStore.data}
      <p class="note"><span class="spinner sm"></span></p>
    {:else if !hidden.length}
      <p class="note">None. Choose Don’t play this in a track’s menu to hide it.</p>
    {:else}
      <ul class="hidden-list" aria-label="Hidden tracks">
        {#each hidden as track (track.id)}
          <li>
            <span class="thumb"><Cover work={track} width={40} round={false} /></span>
            <span class="what"><strong>{track.title}</strong><small>{track.musicTrack?.artistCredit ?? ""}</small></span>
            <button class="btn sm" disabled={restoring.has(track.id)} onclick={() => playAgain(track)}>Play this again</button>
          </li>
        {/each}
      </ul>
    {/if}
  </section>

  <section class="panel">
    <header class="panel-head">
      <span class="panel-icon"><Faders size={19} /></span>
      <div><h2>Sound</h2><p>Leveling and the equalizer apply as you change them.</p></div>
    </header>
    <div class="stack">
      <div class="field">
        Loudness leveling
        <Segmented value={settings.leveling} items={LEVELING} label="Loudness leveling" onchange={(value) => update({ leveling: value })} />
        <small>{LEVELING_HINT[settings.leveling]} Raising a quiet track never clips: a limiter holds its peaks.</small>
      </div>
      <Equalizer eq={settings.equalizer} onchange={(equalizer) => update({ equalizer })} />
      <p class="note">A browser plays every sound through its own mixer at one rate, so there’s no exclusive or bit-perfect output here, nor matching the rate to each track. Now playing says what’s really playing.</p>
    </div>
  </section>
</div>

<style>
  .overlap { display: grid; gap: 6px; }
  .overlap span { display: flex; justify-content: space-between; }
  .overlap strong { color: var(--text); }
  .overlap input { width: 100%; accent-color: var(--accent); }
  .dim { opacity: 0.5; }
  .note { color: var(--text-3); font-size: 0.84rem; }
  .usage { display: grid; gap: 6px; margin-top: 16px; font-size: 0.88rem; }
  .usage div { display: flex; flex-wrap: wrap; gap: 4px 12px; }
  .usage dt { color: var(--text-3); min-width: 170px; }
  .hidden-list { display: grid; gap: 2px; }
  .hidden-list li { display: flex; align-items: center; gap: 12px; padding: 6px 4px; border-radius: var(--r-s); }
  .hidden-list li:hover { background: var(--surface-2); }
  .thumb { flex: none; width: 40px; }
  .thumb :global(.art) { border-radius: var(--r-xs); }
  .what { display: grid; flex: 1; min-width: 0; }
  .what strong { font-weight: 550; font-size: 0.92rem; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
  .what small { color: var(--text-3); font-size: 0.8rem; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
  .row-actions { display: flex; flex-wrap: wrap; gap: 10px; margin-top: 14px; }
</style>
