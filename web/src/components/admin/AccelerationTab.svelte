<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script>
  import Cpu from "phosphor-svelte/lib/Cpu";
  import GraphicsCard from "phosphor-svelte/lib/GraphicsCard";
  import Package from "phosphor-svelte/lib/Package";
  import WarningCircle from "phosphor-svelte/lib/WarningCircle";
  import { graphql } from "$houdini";
  import { bytes } from "$lib/format.js";
  import { failure, refetch } from "$lib/graphql.js";
  import { poll } from "$lib/ui.svelte.js";
  import State from "$components/State.svelte";
  import Chip from "$components/ui/Chip.svelte";
  import AcceleratorPack from "./AcceleratorPack.svelte";
  import InferenceWorkload from "./InferenceWorkload.svelte";

  // Querying `inference` loads ONNX Runtime on the server, so only this tab
  // and the search workload's one line ask for it.
  const store = graphql(`
    query AdminInference @cache(policy: NetworkOnly) {
      inference {
        runtimeError
        hardware { kind vendor label location memoryTotal memoryFree backends }
        packs { id name summary vendors kinds license terms downloadBytes source state bytesDone bytesTotal error devices recommended removable }
        packsDownloadable
        workloads { id label description gpuOnly minMemoryBytes device defaultDevice overridden inUse fellBack error }
      }
    }
  `);

  let info = $derived($store.data?.inference);
  let error = $derived(failure($store));

  const reload = () => refetch(store);
  $effect(() => { reload(); });

  // An install runs on after its mutation returns and `inference.packs`
  // follows it; a model loads when its first job runs, which may be while
  // this tab is open, and nothing announces either. A tick waits out a slow
  // answer rather than cancel it, as a newer request for the same query would.
  let installing = $derived(info?.packs.some((pack) => pack.state === "DOWNLOADING" || pack.state === "UNPACKING") ?? false);
  let unloaded = $derived(!info?.runtimeError && (info?.workloads.some((workload) => !workload.inUse && !workload.error) ?? false));
  let fetching = false;
  const tick = async () => {
    if (fetching) return;
    fetching = true;
    try { await reload(); } finally { fetching = false; }
  };
  $effect(() => { if (installing) return poll(tick, 1000); });
  $effect(() => { if (!installing && unloaded) return poll(tick, 5000); });

  const kindCount = (hardware, kind) => hardware.filter((device) => device.kind === kind).length;
  // The pack that would drive a device nothing drives yet.
  const packFor = (device) => info.packs.find((pack) => pack.recommended && pack.vendors.includes(device.vendor) && pack.kinds.includes(device.kind));
</script>

{#if !info && !error}
  <div class="diag">{#each Array(3) as _}<div class="panel skeleton tall"></div>{/each}</div>
{:else if error && !info}
  <State kind="error" title="Couldn’t read the accelerators" message={error} action={reload} />
{:else}
  <div class="diag">
    {#if info.runtimeError}
      <p class="warn-note banner" role="alert"><WarningCircle size={16} /><span>ONNX Runtime couldn’t load, so no model runs on this server: {info.runtimeError}</span></p>
    {/if}

    <section class="panel dense" aria-labelledby="accel-hardware">
      <header class="panel-head">
        <span class="panel-icon"><GraphicsCard size={18} /></span>
        <div><h2 id="accel-hardware">Hardware</h2><p>The GPUs and NPUs in this server, and what can drive each.</p></div>
      </header>
      {#if info.hardware.length}
        <ul class="rows">
          {#each info.hardware as device, index (`${device.location || device.label}\0${index}`)}
            {@const pack = device.backends.length ? null : packFor(device)}
            <li class="row">
              <div class="row-head">
                <strong>{device.label}</strong>
                <Chip label={device.kind} shape="square" look="outline" />
                {#if device.location && kindCount(info.hardware, device.kind) > 1}<span class="mono faint small">{device.location}</span>{/if}
                <span class="spacer"></span>
                {#if device.memoryTotal}
                  <span class="small faint tabular">{device.memoryFree != null ? `${bytes(device.memoryFree)} free of ${bytes(device.memoryTotal)}` : bytes(device.memoryTotal)}</span>
                {/if}
              </div>
              {#if device.backends.length}
                <div class="chips" aria-label="What can drive it, best first">
                  {#each device.backends as backend (backend)}<Chip label={backend} />{/each}
                </div>
              {:else}
                <p class="small faint">Nothing can drive it yet{#if pack}; install {pack.name} below{/if}.</p>
              {/if}
            </li>
          {/each}
        </ul>
      {:else}
        <p class="empty-note">No GPU or NPU found; models run on the CPU.</p>
      {/if}
    </section>

    <section class="panel dense" aria-labelledby="accel-packs">
      <header class="panel-head">
        <span class="panel-icon"><Package size={18} /></span>
        <div><h2 id="accel-packs">Accelerator packs</h2><p>ONNX Runtime comes with the CPU only. A pack adds a vendor’s way to reach its GPUs and NPUs.</p></div>
      </header>
      {#if !info.packsDownloadable}<p class="small faint note">This server has no data folder, so packs can’t be downloaded here.</p>{/if}
      {#if info.packs.length}
        <ul class="packs">
          {#each info.packs as pack (pack.id)}
            <AcceleratorPack {pack} downloadable={info.packsDownloadable} {reload} />
          {/each}
        </ul>
      {:else}
        <p class="empty-note">No packs for this server’s platform.</p>
      {/if}
    </section>

    <section class="panel dense" aria-labelledby="accel-workloads">
      <header class="panel-head">
        <span class="panel-icon"><Cpu size={18} /></span>
        <div><h2 id="accel-workloads">Where models run</h2><p>Each kind of model runs where it’s set to, once something can drive that hardware.</p></div>
      </header>
      {#if info.workloads.length}
        <ul class="rows">
          {#each info.workloads as workload (workload.id)}
            <InferenceWorkload {workload} {reload} />
          {/each}
        </ul>
      {:else}
        <p class="empty-note">No models run on this server.</p>
      {/if}
    </section>
  </div>
{/if}

<style>
  .tall { height: 220px; }
  .banner { padding: 10px 12px; border-radius: var(--r-s); background: rgb(255 193 100 / 0.08); }
  .rows { display: grid; gap: 8px; }
  .rows > :global(li) { display: grid; gap: 8px; padding: 12px 14px; border-radius: var(--r); background: rgb(255 255 255 / 0.025); border: 1px solid var(--line); min-width: 0; }
  .row-head { display: flex; flex-wrap: wrap; align-items: center; gap: 6px 10px; min-width: 0; }
  .row-head strong { font-weight: 600; overflow-wrap: anywhere; }
  .spacer { flex: 1; }
  .chips { display: flex; flex-wrap: wrap; gap: 6px; }
  .packs { display: grid; gap: 10px; grid-template-columns: repeat(auto-fill, minmax(min(100%, 320px), 1fr)); }
  .note { margin-bottom: 12px; }
  .small { font-size: 0.8rem; }
  .warn-note { display: flex; align-items: flex-start; gap: 8px; font-size: 0.86rem; color: var(--warning); overflow-wrap: anywhere; }
  .warn-note :global(svg) { margin-top: 2px; flex: none; }
</style>
