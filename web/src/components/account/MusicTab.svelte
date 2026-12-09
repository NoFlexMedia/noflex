<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<!-- Settings → Playback → Music (DESIGN.md Music): quality on Wi-Fi and on
     mobile data, sweet fades and their longest overlap, loudness leveling, the
     equalizer, and autoplay. They're this browser's, for these speakers. A
     browser mixes everything at one rate through its own output, so exclusive
     and bit-perfect output and rate matching aren't offered here. -->
<script>
  import Faders from "phosphor-svelte/lib/Faders";
  import MusicNotes from "phosphor-svelte/lib/MusicNotes";
  import WifiHigh from "phosphor-svelte/lib/WifiHigh";
  import { QUALITIES } from "$lib/music/delivery.js";
  import { applySettings } from "$lib/music/player.svelte.js";
  import { musicSettings, OVERLAP_RANGE } from "$lib/music/settings.svelte.js";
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
</style>
