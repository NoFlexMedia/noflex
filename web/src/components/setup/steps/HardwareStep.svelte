<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script>
  import Brain from "phosphor-svelte/lib/Brain";
  import CheckCircle from "phosphor-svelte/lib/CheckCircle";
  import Cpu from "phosphor-svelte/lib/Cpu";
  import FilmStrip from "phosphor-svelte/lib/FilmStrip";
  import FolderOpen from "phosphor-svelte/lib/FolderOpen";
  import GraphicsCard from "phosphor-svelte/lib/GraphicsCard";
  import Info from "phosphor-svelte/lib/Info";
  import MonitorPlay from "phosphor-svelte/lib/MonitorPlay";
  import Package from "phosphor-svelte/lib/Package";
  import WarningCircle from "phosphor-svelte/lib/WarningCircle";
  import { AdminInferenceStore, AdminTranscoderStore } from "$houdini";
  import { bytes } from "$lib/format.js";
  import { failure, fetchQuery, refetch } from "$lib/graphql.js";
  import { poll } from "$lib/ui.svelte.js";
  import AcceleratorPack from "$components/admin/AcceleratorPack.svelte";
  import StorageFolders from "$components/admin/StorageFolders.svelte";
  import Learn from "../Learn.svelte";
  import Step from "../Step.svelte";

  // What this server's hardware can do for video and for models, and where it keeps its data.

  const transcoder = new AdminTranscoderStore();
  // Asking for `inference` loads ONNX Runtime on the server; this page is about exactly that.
  const inference = new AdminInferenceStore();
  $effect(() => { fetchQuery(transcoder); refetch(inference); });

  let video = $derived($transcoder.data?.transcoderInfo);
  let ai = $derived($inference.data?.inference);
  let installing = $derived(ai?.packs.some((pack) => pack.state === "DOWNLOADING" || pack.state === "UNPACKING") ?? false);
  let fetching = false;
  const tick = async () => {
    if (fetching) return;
    fetching = true;
    try { await refetch(inference); } finally { fetching = false; }
  };
  $effect(() => { if (installing) return poll(tick, 1000); });

  const BACKEND = { software: "the processor", vaapi: "VA-API", nvenc: "NVIDIA NVENC", qsv: "Intel Quick Sync", amf: "AMD AMF", videotoolbox: "VideoToolbox", mf: "Media Foundation", cuda: "NVIDIA" };
  const backend = (name) => BACKEND[name] ?? name;
  // Hardware encoders worth naming: the codecs the server can make on the GPU.
  let hwCodecs = $derived([...new Set((video?.encoders ?? []).filter((encoder) => encoder.available && encoder.media === "VIDEO" && encoder.backend !== "software").map((encoder) => codecOf(encoder.name)).filter(Boolean))]);
  function codecOf(name) {
    if (/av1/.test(name)) return "AV1";
    if (/hevc|h265/.test(name)) return "HEVC";
    if (/h264/.test(name)) return "H.264";
    if (/vp9/.test(name)) return "VP9";
    return null;
  }

  let gpus = $derived(ai?.hardware ?? []);
  let driven = $derived(gpus.filter((device) => device.backends.length));
  let recommended = $derived((ai?.packs ?? []).filter((pack) => pack.recommended));
  let others = $derived((ai?.packs ?? []).filter((pack) => !pack.recommended));
  let moreOpen = $state(false);
  // Two of the same card read as one name with a count.
  function named(devices) {
    const counts = new Map();
    for (const device of devices) counts.set(device.label, (counts.get(device.label) ?? 0) + 1);
    return [...counts].map(([label, n]) => (n > 1 ? `${n} × ${label}` : label)).join(", ");
  }
</script>

<Step eyebrow="What it’s working with" title="This server" lead="Before anything else, here’s what this machine can do. Two kinds of work lean on its hardware: converting video for screens that can’t play a file as it is, and running the models behind search and Photos.">
  <div class="s-grid two">
    <section class="s-card" class:good={video?.hardwareAccelerated} class:attention={video && !video.hardwareAccelerated && gpus.length}>
      <div class="s-card-head">
        <span class="s-icon" class:ok={video?.hardwareAccelerated}><FilmStrip size={20} /></span>
        <div><h3>Video</h3><small>Converting for each screen</small></div>
      </div>
      {#if !video && !failure($transcoder)}
        <div class="skeleton line"></div>
      {:else if !video}
        <p class="s-status bad"><WarningCircle size={15} />{failure($transcoder)}</p>
      {:else if video.hardwareAccelerated}
        <p class="s-status ok"><CheckCircle size={15} weight="fill" />Uses {backend(video.resolvedBackend)}</p>
        <p>Video that needs converting is done on the graphics hardware: fast, and the processor stays free.{#if hwCodecs.length} It can make {hwCodecs.join(", ")}.{/if}</p>
      {:else}
        <p class="s-status"><Cpu size={15} />Converts on the processor</p>
        <p>{gpus.length ? "Graphics hardware is here, but the video tools can’t reach it, so conversions run on the processor. Administration → Transcoding shows why." : "No graphics hardware was found, so conversions run on the processor. Most screens play most files as they are, so this matters less than it sounds."}</p>
      {/if}
      {#if video?.fellBack}<p class="s-status warn"><WarningCircle size={15} />The configured {video.configuredHwaccel} wasn’t available.</p>{/if}
    </section>

    <section class="s-card" class:good={driven.length} class:attention={!driven.length && recommended.length}>
      <div class="s-card-head">
        <span class="s-icon" class:ok={driven.length}><Brain size={20} /></span>
        <div><h3>Models</h3><small>Search, faces, places and text in photos</small></div>
      </div>
      {#if !ai && !failure($inference)}
        <div class="skeleton line"></div>
      {:else if !ai}
        <p class="s-status bad"><WarningCircle size={15} />{failure($inference)}</p>
      {:else if ai.runtimeError}
        <p class="s-status bad"><WarningCircle size={15} />The model runtime couldn’t load</p>
        <p>{ai.runtimeError}</p>
      {:else if driven.length}
        <p class="s-status ok"><CheckCircle size={15} weight="fill" />Can use {named(driven)}</p>
        <p>Models run on it where they’re set to, and fall back to the processor if they can’t.</p>
      {:else if recommended.length}
        <p class="s-status warn"><Package size={15} />One download away from {named(gpus)}</p>
        <p>The model runtime comes able to use the processor only. Install the pack below to use the graphics hardware too.</p>
      {:else}
        <p class="s-status"><Cpu size={15} />Runs on the processor</p>
        <p>That’s plenty for search. Finding faces and text in a large photo library takes longer, but runs in the background.</p>
      {/if}
    </section>
  </div>

  {#if gpus.length}
    <section class="s-section">
      <h2>Found in this server</h2>
      <ul class="devices">
        {#each gpus as device, index (`${device.location || device.label}\0${index}`)}
          <li style:--i={index}>
            <span class="s-icon" class:on={device.backends.length}><GraphicsCard size={18} /></span>
            <span class="what"><strong>{device.label}</strong><small>{device.kind}{#if device.memoryTotal} · {bytes(device.memoryTotal)}{/if}</small></span>
            <span class="s-status" class:ok={device.backends.length}>{#if device.backends.length}<CheckCircle size={14} weight="fill" />{device.backends[0]}{:else}Not driven yet{/if}</span>
          </li>
        {/each}
      </ul>
    </section>
  {/if}

  {#if recommended.length}
    <section class="s-section">
      <h2>Recommended for your hardware</h2>
      <p>A pack is the vendor’s own runtime for its chips, downloaded once and kept in the data folder. You can remove it later.</p>
      <ul class="packs">{#each recommended as pack (pack.id)}<AcceleratorPack {pack} downloadable={ai.packsDownloadable} reload={() => refetch(inference)} />{/each}</ul>
    </section>
  {/if}

  <Learn title="Playing as it is, or converting on the fly">
    {#snippet figure()}
      <div class="flow">
        <div class="flow-node"><FilmStrip size={18} /><strong>The file</strong>AV1, HEVC…</div>
        <span class="flow-link"></span>
        <div class="flow-node lit"><MonitorPlay size={18} /><strong>Can the screen play it?</strong></div>
        <span class="flow-link" style:--d="0.7s"></span>
        <div class="flow-node"><strong>Yes: sent as is</strong>No: converted as it plays</div>
      </div>
    {/snippet}
    <p>When you press play, NoFlex asks the screen what it can decode. If it can play the file, the file is <strong>sent as it is</strong>, at full quality, costing the server almost nothing.</p>
    <p>If it can’t (an old TV that doesn’t know AV1, say, or a phone on a slow connection), the server <strong>converts it as it plays</strong>. That’s the heavy part, and graphics hardware does it many times faster than a processor, for many viewers at once.</p>
    <p>Models are similar: they run on the processor anywhere, and a graphics card or neural processor makes them quicker.</p>
  </Learn>

  <Learn title="Where NoFlex keeps its data" icon={FolderOpen} controls bind:open={moreOpen}>
    <p class="s-sub">The defaults suit most servers. Move them to put the database on a disk that’s backed up, or conversions on a fast disk with room.</p>
    <StorageFolders fresh />
  </Learn>

  {#if others.length}
    <Learn title="Other accelerator packs" icon={Package} controls>
      <ul class="packs">{#each others as pack (pack.id)}<AcceleratorPack {pack} downloadable={ai.packsDownloadable} reload={() => refetch(inference)} />{/each}</ul>
    </Learn>
  {/if}

  <p class="s-sub foot"><Info size={14} />Fine-tuning for each is in Administration → Transcoding and Acceleration.</p>
</Step>

<style>
  .two { grid-template-columns: repeat(auto-fit, minmax(min(100%, 300px), 1fr)); }
  .skeleton.line { height: 40px; }
  .devices { display: grid; gap: 8px; margin: 0; padding: 0; list-style: none; }
  .devices li { display: flex; align-items: center; gap: 12px; padding: 10px 14px; border-radius: var(--r); border: 1px solid var(--line); background: var(--surface); animation: fade-up var(--t-slow) var(--ease-out) both; animation-delay: calc(var(--i) * var(--stagger-step)); }
  .devices .what { display: grid; flex: 1; min-width: 0; }
  .devices strong { font-size: 0.92rem; font-weight: 600; }
  .devices small { color: var(--text-3); font-size: 0.8rem; }
  .packs { display: grid; gap: 10px; grid-template-columns: repeat(auto-fill, minmax(min(100%, 320px), 1fr)); margin: 0; padding: 0; list-style: none; }
  .foot { display: flex; align-items: center; gap: 8px; }
</style>
