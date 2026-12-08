<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script>
  import ArrowsClockwise from "phosphor-svelte/lib/ArrowsClockwise";
  import FastForward from "phosphor-svelte/lib/FastForward";
  import { graphql, RefetchAllSegmentsStore, SegmentSettingsStore, SetSegmentSettingsStore } from "$houdini";
  import { request } from "$lib/graphql.js";
  import { listed } from "$lib/format.js";
  import { attempt, toast } from "$lib/ui.svelte.js";
  import Segmented from "$components/ui/Segmented.svelte";
  import State from "$components/State.svelte";

  // The marker providers installed, by the names their plugins give.
  const pluginList = graphql(`
    query MarkerProviders { plugins { id displayName hooks } }
  `);
  let providers = $state.raw([]);
  $effect(() => { request(pluginList).then((data) => { providers = data.plugins.filter((plugin) => plugin.hooks.includes("SEGMENTS")).map((plugin) => plugin.displayName); }, () => {}); });

  let form = $state(null);
  let error = $state("");
  let saving = $state(false);
  let refetching = $state(false);

  const asForm = (settings) => ({ ...settings, refreshFoundDays: String(settings.refreshFoundDays), refreshUnknownDays: String(settings.refreshUnknownDays) });
  function load() {
    error = "";
    request(new SegmentSettingsStore()).then((data) => { form = asForm(data.segmentSettings); }, (cause) => { error = cause.message; });
  }
  $effect(() => { load(); });

  const days = (text, fallback) => Math.max(1, Math.round(Number(text)) || fallback);
  async function save(event) {
    event.preventDefault();
    saving = true;
    const input = { remote: form.remote, localDetection: form.localDetection, refreshFoundDays: days(form.refreshFoundDays, 30), refreshUnknownDays: days(form.refreshUnknownDays, 7) };
    const result = await attempt(() => request(new SetSegmentSettingsStore(), { input }), "Marker settings saved");
    saving = false;
    if (result) form = asForm(result.setSegmentSettings);
  }
  async function refetchAll() {
    refetching = true;
    const result = await attempt(() => request(new RefetchAllSegmentsStore()));
    refetching = false;
    if (result) toast(result.refetchAllSegments ? `Asking about ${result.refetchAllSegments} films and episodes again, in the background` : "Nothing to ask about yet", "success");
  }
</script>

<section class="panel markers">
  <header class="panel-head">
    <span class="panel-icon"><FastForward size={19} /></span>
    <div><h2>Skip markers</h2><p>Where intros, recaps and credits come from. Providers time them on releases of the same runtime; the server finds them itself by comparing episodes.</p></div>
  </header>
  {#if error}
    <State compact kind="error" title="Marker settings didn’t load" message={error} action={load} />
  {:else if !form}
    <div aria-busy="true">{#each Array(3) as _}<div class="skeleton line"></div>{/each}</div>
  {:else}
    <form class="stack" onsubmit={save}>
      <label class="toggle"><input type="checkbox" class="switch" bind:checked={form.remote} /><span><strong>Ask marker providers</strong><small>{providers.length ? `${listed(providers)} ${providers.length === 1 ? "is" : "are"}` : "Marker plugins are"} asked about every film and episode, and their markers outrank what the server finds.</small></span></label>
      <div class="field detection">
        <span>The server’s own detection</span>
        <Segmented bind:value={form.localDetection} label="Local detection" items={[{ value: "ALWAYS", label: "Always" }, { value: "FALLBACK", label: "When providers have none" }, { value: "OFF", label: "Off" }]} />
        <small>{form.localDetection === "ALWAYS" ? "Runs for everything; a provider’s markers still win." : form.localDetection === "FALLBACK" ? "Saves the work where a provider already has markers." : "Only providers’ markers and ones set by hand."}</small>
      </div>
      <div class="form-grid">
        <label class="field">Ask again after, when found<input type="number" min="1" step="1" bind:value={form.refreshFoundDays} disabled={!form.remote} /><small>Days</small></label>
        <label class="field">Ask again after, when unknown<input type="number" min="1" step="1" bind:value={form.refreshUnknownDays} disabled={!form.remote} /><small>Days</small></label>
      </div>
      <div class="form-actions">
        <button type="button" class="btn ghost" onclick={refetchAll} disabled={refetching || !form.remote}>{#if refetching}<span class="spinner sm"></span>{:else}<ArrowsClockwise size={15} />{/if}Ask about everything again</button>
        <button class="btn primary" disabled={saving}>{#if saving}<span class="spinner sm"></span>{/if}Save</button>
      </div>
    </form>
  {/if}
</section>

<style>
  .markers { margin-top: 28px; max-width: 900px; }
  .skeleton.line { height: 20px; margin-top: 14px; border-radius: 6px; }
  .field > span { font-size: 0.84rem; }
  .detection { justify-items: start; }
</style>
