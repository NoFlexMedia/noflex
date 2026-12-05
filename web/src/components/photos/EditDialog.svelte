<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script>
  import { edit } from "$lib/photos/actions.js";
  import { attempt } from "$lib/ui.svelte.js";
  import Dialog from "$components/ui/Dialog.svelte";
  import Segmented from "$components/ui/Segmented.svelte";

  /**
   * Correct when and where `assets` (`PhotoTile`s of the viewer's own) were
   * taken. One photo is set to a moment in the zone it was taken in; several
   * are moved together by the same amount. `location` is the one photo's,
   * when known. `onsaved(tiles)` follows.
   */
  let { open = $bindable(false), assets = [], location = null, onsaved = null } = $props();

  let one = $derived(assets.length === 1);
  let form = $state(null);
  let saving = $state(false);

  const pad = (n) => String(Math.abs(n)).padStart(2, "0");
  /** A photo's own wall-clock time, for a `datetime-local` input, and its offset. */
  function wallClock(asset) {
    const offset = asset.takenOffsetMinutes ?? -new Date(asset.takenAt).getTimezoneOffset();
    const local = new Date(new Date(asset.takenAt).getTime() + offset * 60_000);
    return { value: local.toISOString().slice(0, 16), offset };
  }
  const offsetText = (minutes) => `${minutes < 0 ? "-" : "+"}${pad(Math.trunc(minutes / 60))}:${pad(minutes % 60)}`;

  $effect(() => {
    if (!open) return;
    const clock = assets.length === 1 ? wallClock(assets[0]) : null;
    form = {
      when: clock?.value ?? "",
      offset: clock?.offset ?? 0,
      days: 0,
      hours: 0,
      place: "keep",
      latitude: location?.latitude ?? "",
      longitude: location?.longitude ?? "",
    };
  });

  const PLACES = [
    { value: "keep", label: "Keep" },
    { value: "set", label: "Set" },
    { value: "clear", label: "Remove" },
  ];

  async function save(event) {
    event.preventDefault();
    const input = {};
    if (one && form.when && form.when !== wallClock(assets[0]).value) input.takenAt = `${form.when}:00${offsetText(form.offset)}`;
    const shift = Math.round((Number(form.days) || 0) * 1440 + (Number(form.hours) || 0) * 60);
    if (!one && shift) input.shiftMinutes = shift;
    if (form.place === "set") input.location = { latitude: Number(form.latitude), longitude: Number(form.longitude) };
    if (form.place === "clear") input.clearLocation = true;
    if (!Object.keys(input).length) { open = false; return; }
    saving = true;
    const saved = await attempt(() => edit(assets.map((asset) => asset.workId), input), one ? "Photo updated" : `${assets.length} photos updated`);
    saving = false;
    if (!saved) return;
    open = false;
    onsaved?.(saved);
  }
</script>

<Dialog bind:open title={one ? "Edit date and place" : `Edit ${assets.length} photos`} description={one ? "The time is where it was taken." : "Each moves by the same amount, keeping its own time zone."} width={460}>
  {#if form}
    <form id="photo-edit" class="form" onsubmit={save}>
      {#if one}
        <label class="field">Taken<input type="datetime-local" bind:value={form.when} required /><small>UTC{offsetText(form.offset)}</small></label>
      {:else}
        <fieldset class="shift">
          <legend>Move by</legend>
          <label class="field">Days<input type="number" step="1" bind:value={form.days} /></label>
          <label class="field">Hours<input type="number" step="1" bind:value={form.hours} /></label>
        </fieldset>
      {/if}
      <div class="field">Place<Segmented bind:value={form.place} items={PLACES} label="Place" size="sm" /></div>
      {#if form.place === "set"}
        <div class="coords">
          <label class="field">Latitude<input type="number" step="any" min="-90" max="90" bind:value={form.latitude} required /></label>
          <label class="field">Longitude<input type="number" step="any" min="-180" max="180" bind:value={form.longitude} required /></label>
        </div>
      {/if}
    </form>
  {/if}
  {#snippet footer()}
    <button class="btn ghost" type="button" onclick={() => (open = false)}>Cancel</button>
    <button class="btn primary" form="photo-edit" disabled={saving}>{#if saving}<span class="spinner sm"></span>{/if}Save</button>
  {/snippet}
</Dialog>

<style>
  .form { display: grid; gap: 16px; }
  .shift { display: grid; grid-template-columns: 1fr 1fr; gap: 12px; border: 0; margin: 0; padding: 0; }
  .shift legend { font-size: 0.84rem; font-weight: 550; color: var(--text-2); margin-bottom: 8px; }
  .coords { display: grid; grid-template-columns: 1fr 1fr; gap: 12px; }
</style>
