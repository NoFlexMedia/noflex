<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script>
  import WarningCircle from "phosphor-svelte/lib/WarningCircle";
  import { graphql } from "$houdini";
  import { bytes } from "$lib/format.js";
  import { attempt } from "$lib/ui.svelte.js";
  import Chip from "$components/ui/Chip.svelte";
  import Segmented from "$components/ui/Segmented.svelte";

  /** One kind of model and where it runs. `reload` refetches `inference`. */
  let { workload, reload } = $props();

  const setDevice = graphql(`
    mutation SetInferenceDevice($workload: String!, $device: InferenceDevice) {
      setInferenceDevice(workload: $workload, device: $device) { id device defaultDevice overridden inUse fellBack error }
    }
  `);

  const DEVICE = { CPU: "CPU", GPU: "GPU", NPU: "NPU", AUTO: "Auto" };
  const HINT = { CPU: "Works everywhere", GPU: "A GPU a pack drives", NPU: "A neural processor a pack drives", AUTO: "NPU, then GPU, then CPU" };
  // A GPU-only workload's models don't fit a CPU or an NPU.
  let items = $derived(Object.keys(DEVICE).map((value) => ({ value, label: DEVICE[value], hint: HINT[value], disabled: workload.gpuOnly && (value === "CPU" || value === "NPU") })));

  let device = $state("");
  $effect(() => { device = workload.device; });
  let saving = $state(false);

  async function choose(next) {
    saving = true;
    const done = await attempt(() => setDevice.mutate({ workload: workload.id, device: next }), "Saved; models load there on their next run");
    saving = false;
    if (!done) device = workload.device;
    reload();
  }
</script>

<li>
  <div class="head">
    <strong>{workload.label}</strong>
    {#if workload.gpuOnly}<Chip label="GPU only" />{/if}
  </div>
  <p class="description">{workload.description}</p>
  <div class="control">
    <Segmented bind:value={device} {items} label="Where {workload.label} runs" size="sm" disabled={saving} onchange={choose} />
    <span class="small faint">Default: {DEVICE[workload.defaultDevice]}</span>
    {#if workload.overridden}<button class="btn sm ghost" disabled={saving} onclick={() => choose(null)}>Use default</button>{/if}
  </div>
  <p class="small status">
    {#if workload.inUse}Running on <span class="mono">{workload.inUse}</span>{:else}Not loaded yet{/if}{#if workload.minMemoryBytes}<span class="faint"> · Needs {bytes(workload.minMemoryBytes)} free</span>{/if}
  </p>
  {#if workload.fellBack}
    <p class="warn-note"><WarningCircle size={14} /><span>It asked for {workload.device === "AUTO" ? "an accelerator" : `the ${DEVICE[workload.device]}`} but runs on the CPU. Install a pack above for this hardware.</span></p>
  {/if}
  {#if workload.error}<p class="warn-note"><WarningCircle size={14} /><span>{workload.error}</span></p>{/if}
</li>

<style>
  .head { display: flex; flex-wrap: wrap; align-items: center; gap: 6px 10px; }
  .head strong { font-weight: 600; }
  .description { font-size: 0.86rem; color: var(--text-3); }
  .control { display: flex; flex-wrap: wrap; align-items: center; gap: 8px 12px; }
  .small { font-size: 0.8rem; }
  .status { color: var(--text-2); overflow-wrap: anywhere; }
  .warn-note { display: flex; align-items: flex-start; gap: 8px; font-size: 0.84rem; color: var(--warning); overflow-wrap: anywhere; }
  .warn-note :global(svg) { margin-top: 3px; flex: none; }
</style>
