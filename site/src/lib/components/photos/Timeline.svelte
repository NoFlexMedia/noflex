<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script>
  import Aperture from "phosphor-svelte/lib/Aperture";
  import CloudArrowUp from "phosphor-svelte/lib/CloudArrowUp";
  import CloudCheck from "phosphor-svelte/lib/CloudCheck";
  import DeviceMobile from "phosphor-svelte/lib/DeviceMobile";
  import Heart from "phosphor-svelte/lib/Heart";
  import MagnifyingGlass from "phosphor-svelte/lib/MagnifyingGlass";
  import MapPin from "phosphor-svelte/lib/MapPin";
  import Panorama from "phosphor-svelte/lib/Panorama";
  import Play from "phosphor-svelte/lib/Play";
  import Stack from "phosphor-svelte/lib/Stack";
  import WifiHigh from "phosphor-svelte/lib/WifiHigh";
  import { prefersReducedMotion, reveal } from "$lib/actions";
  import { scene } from "$lib/scenes";

  // Each row's tiles share a height: a tile's width grows with its aspect ratio.
  const groups = [
    { label: "Today", rows: [[
      { s: "dusk", a: 1.5, fresh: true },
      { s: "city", a: 0.75, fresh: true, badge: "motion" },
      { s: "harbor", a: 1.33, fresh: true },
    ]] },
    { label: "Last week", place: "Lisbon, Portugal", rows: [
      [{ s: "beach", a: 1.5, badge: "favorite" }, { s: "lake", a: 0.8 }, { s: "autumn", a: 1.33, badge: "burst" }],
      [{ s: "desert", a: 1.78, badge: "video" }, { s: "meadow", a: 1 }, { s: "lavender", a: 0.75 }, { s: "forest", a: 1 }],
    ] },
    { label: "October", rows: [[{ s: "snow", a: 3, badge: "panorama" }, { s: "aurora", a: 0.8 }]] },
  ];
  const badges = { motion: Aperture, favorite: Heart, burst: Stack, video: Play, panorama: Panorama };
  const labels = { motion: "Motion photo", favorite: "Favorite", burst: "Burst", video: "Video", panorama: "Panorama" };
  const fresh = groups[0].rows[0].length;

  // How far the backup has got: tiles before `sent` are in, `progress` is the next one's.
  let sent = $state(fresh);
  let progress = $state(0);
  let timer = 0;
  $effect(() => () => clearInterval(timer));

  function start() {
    if (prefersReducedMotion() || timer) return;
    let hold = 0;
    sent = 0;
    timer = setInterval(() => {
      if (hold > 0) { hold--; return; }
      if (sent >= fresh) { sent = 0; progress = 0; hold = 8; return; }
      progress = Math.min(1, progress + 0.07 + Math.random() * 0.06);
      if (progress >= 1) {
        sent++;
        progress = 0;
        hold = sent === fresh ? 40 : 3;
      }
    }, 90);
  }
</script>

<div class="timeline panel" use:reveal={start}>
  <div class="head">
    <h3>Photos</h3>
    <span class="search" aria-hidden="true"><MagnifyingGlass size={15} />Search your photos</span>
    <span class="backup" class:done={sent >= fresh}>
      {#if sent >= fresh}<CloudCheck size={15} weight="fill" />Backed up{:else}<CloudArrowUp size={15} />Backing up · {fresh - sent} left{/if}
    </span>
  </div>
  <div class="body">
    {#each groups as group, g}
      <section>
        <p class="when"><strong>{group.label}</strong>{#if group.place}<span><MapPin size={12} weight="fill" />{group.place}</span>{/if}</p>
        {#each group.rows as row}
          <div class="row">
            {#each row as tile, t}
              {@const waiting = g === 0 && t >= sent}
              {@const Badge = tile.badge && badges[tile.badge]}
              <span class="tile" class:waiting style:flex-grow={tile.a} style:aspect-ratio={tile.a} role="img" aria-label={tile.badge ? labels[tile.badge] : "Photo"}>
                <span class="pic" style:background={scene(tile.s, tile.a)}></span>
                {#if Badge}<span class="mark"><Badge size={13} weight="fill" /></span>{/if}
                {#if waiting}<span class="ring" style:--p={g === 0 && t === sent ? progress : 0}></span>{/if}
              </span>
            {/each}
          </div>
        {/each}
      </section>
    {/each}
  </div>
  <div class="foot">
    <DeviceMobile size={18} />
    <div>
      <strong>Camera backup</strong>
      <small><WifiHigh size={12} /> Pixel 9 · on Wi-Fi · only what's new is sent</small>
    </div>
  </div>
</div>

<style>
  .timeline { padding: 0; overflow: hidden; background: linear-gradient(180deg, rgb(255 255 255 / 0.05), rgb(255 255 255 / 0.02)); box-shadow: var(--shadow-3); }
  .head { display: flex; align-items: center; gap: 12px; padding: 16px 18px; border-bottom: 1px solid var(--line); }
  h3 { font-size: 1.08rem; }
  .search { display: inline-flex; flex: 1; align-items: center; gap: 8px; min-width: 0; height: 34px; padding: 0 12px; border-radius: 999px; background: var(--surface-2); color: var(--text-3); font-size: 0.82rem; white-space: nowrap; overflow: hidden; }
  .backup { display: inline-flex; align-items: center; gap: 6px; height: 28px; padding: 0 11px; border-radius: 999px; background: var(--surface-2); color: var(--text-2); font-size: 0.76rem; font-weight: 600; white-space: nowrap; font-variant-numeric: tabular-nums; }
  .backup.done { background: var(--accent-soft); color: var(--accent); animation: pop 520ms var(--ease-spring); }
  @keyframes pop { from { transform: scale(0.85); } }
  .body { display: grid; gap: 14px; padding: 14px 18px 18px; }
  section { display: grid; gap: 4px; }
  .when { display: flex; align-items: baseline; gap: 10px; margin-bottom: 4px; font-size: 0.84rem; }
  .when span { display: inline-flex; align-items: center; gap: 3px; color: var(--text-3); font-size: 0.76rem; }
  .row { display: flex; gap: 4px; }
  .tile { position: relative; flex: 1 1 0; min-width: 0; border-radius: 5px; overflow: hidden; }
  .pic { position: absolute; inset: 0; transition: filter 700ms var(--ease-out), opacity 700ms var(--ease-out), scale 700ms var(--ease-out); }
  .waiting .pic { filter: blur(4px) saturate(0.7); opacity: 0.55; scale: 1.08; }
  .mark { position: absolute; top: 6px; right: 6px; display: grid; place-items: center; color: #fff; filter: drop-shadow(0 1px 2px rgb(0 0 0 / 0.6)); }
  .ring { position: absolute; inset: 0; margin: auto; width: 26px; height: 26px; border-radius: 50%; background: conic-gradient(var(--accent) calc(var(--p) * 360deg), rgb(255 255 255 / 0.25) 0); mask: radial-gradient(circle, transparent 9px, #000 10px); }
  .foot { display: grid; grid-template-columns: auto minmax(0, 1fr); align-items: center; gap: 12px; padding: 14px 18px; border-top: 1px solid var(--line); background: rgb(0 0 0 / 0.18); color: var(--text-2); }
  .foot div { display: grid; }
  .foot strong { font-size: 0.86rem; color: var(--text); }
  .foot small { display: inline-flex; align-items: center; gap: 5px; color: var(--text-3); font-size: 0.76rem; }
  @media (max-width: 520px) {
    .search { display: none; }
    .head h3 { margin-right: auto; }
    .body { padding: 12px; }
  }
</style>
