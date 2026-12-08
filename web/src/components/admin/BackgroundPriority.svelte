<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script module>
  /** The choices and the wait each sets, in seconds, while the server is elevated. */
  export const PRIORITIES = [
    { value: "WATCHING_FIRST", secs: 1800, title: "Watching comes first", body: "Background work waits up to half an hour for a busy server to quiet. For a modest server that several people watch from at once." },
    { value: "BALANCED", secs: 600, title: "Balanced", body: "Background work waits up to ten minutes, then carries on a little at a time. Right for most servers." },
    { value: "CATCH_UP", secs: 60, title: "Catch up quickly", body: "Background work waits only a minute. For while you’re filling a new library, or a server with power to spare." },
  ];
</script>

<script>
  import Barbell from "phosphor-svelte/lib/Barbell";
  import Popcorn from "phosphor-svelte/lib/Popcorn";
  import Scales from "phosphor-svelte/lib/Scales";
  import { onMount } from "svelte";
  import { AdminBackgroundPriorityStore, SetAdminBackgroundPriorityStore } from "$houdini";
  import { request } from "$lib/graphql.js";
  import { attempt } from "$lib/ui.svelte.js";
  import Choices from "$components/ui/Choices.svelte";

  /**
   * How long background work (scans, metadata, search indexing, photo
   * analysis, optimized copies, plugins' tasks) waits for a busy server
   * before running anyway. Saved as soon as it's picked.
   */
  const ICONS = { WATCHING_FIRST: Popcorn, BALANCED: Scales, CATCH_UP: Barbell };

  let settings = $state(null);
  let error = $state("");
  let value = $state(null);
  let saving = $state(false);
  let saved = $state(0);

  // With no choice made, the configuration's wait reads as the choice it matches.
  const matching = (s) => s.priority ?? PRIORITIES.find((p) => p.secs === s.configMaxDeferSecs)?.value ?? null;
  onMount(() => {
    request(new AdminBackgroundPriorityStore()).then((data) => { settings = data.backgroundPriority; value = matching(settings); }, (cause) => { error = cause.message; });
  });

  async function pick(next) {
    saving = true;
    const result = await attempt(() => request(new SetAdminBackgroundPriorityStore(), { priority: next }));
    saving = false;
    if (result) { settings = result.setBackgroundPriority; saved++; }
    else value = settings ? matching(settings) : null;
  }

  let items = $derived(PRIORITIES.map((p) => ({ ...p, icon: ICONS[p.value], note: p.value === "BALANCED" ? "Default" : undefined })));
  let wait = $derived(settings?.maxDeferSecs ?? 600);
  const minutes = (secs) => (secs < 60 ? `${secs} s` : secs % 3600 === 0 ? `${secs / 3600} h` : `${Math.round(secs / 60)} min`);
  // The scale runs to the longest choice's critical wait, on a square-root
  // axis so a minute is still a visible sliver beside three hours.
  const MAX = 1800 * 6;
  const at = (secs) => `${Math.sqrt(Math.min(secs, MAX) / MAX) * 100}%`;
</script>

{#if error}
  <p class="error" role="alert">{error}</p>
{:else if !settings}
  <div class="skeleton block"></div>
{:else}
  <div class="priority">
    <Choices bind:value {items} label="What comes first" onchange={pick} disabled={saving} />
    <figure class="meter" aria-label="How long background work waits">
      <div class="track">
        <span class="busy" style:width={at(wait)}></span>
        <span class="critical" style:left={at(wait)} style:width="calc({at(wait * 6)} - {at(wait)})"></span>
      </div>
      <figcaption>
        <span><span class="key busy"></span>Waits up to <strong class="tabular">{minutes(wait)}</strong> while the server is busy</span>
        <span><span class="key critical"></span><strong class="tabular">{minutes(wait * 6)}</strong> while it’s struggling</span>
        {#key saved}{#if saved}<span class="saved">Saved</span>{/if}{/key}
      </figcaption>
    </figure>
    {#if settings.priority == null && !PRIORITIES.some((p) => p.secs === settings.configMaxDeferSecs)}
      <p class="note">The server’s configuration sets its own wait of {minutes(settings.configMaxDeferSecs)}. Picking one here replaces it.</p>
    {/if}
  </div>
{/if}

<style>
  .priority { display: grid; gap: 16px; }
  .meter { display: grid; gap: 10px; margin: 0; padding: 14px 16px; border-radius: var(--r); background: var(--surface); border: 1px solid var(--line); }
  .track { position: relative; height: 8px; border-radius: 99px; background: var(--surface-2); overflow: hidden; }
  .track span { position: absolute; top: 0; bottom: 0; transition: width var(--t-slow) var(--ease-spring), left var(--t-slow) var(--ease-spring); }
  .track .busy { left: 0; border-radius: 99px; background: var(--accent); z-index: 1; }
  .track .critical { background: var(--accent-soft); border-radius: 0 99px 99px 0; }
  figcaption { display: flex; flex-wrap: wrap; align-items: center; gap: 6px 18px; color: var(--text-3); font-size: 0.82rem; }
  figcaption > span { display: inline-flex; align-items: center; gap: 7px; }
  figcaption strong { color: var(--text); font-weight: 650; }
  .key { width: 10px; height: 10px; border-radius: 3px; }
  .key.busy { background: var(--accent); }
  .key.critical { background: var(--accent-soft); box-shadow: inset 0 0 0 1px rgb(212 255 90 / 0.4); }
  .saved { margin-left: auto; color: var(--success); font-weight: 600; animation: saved 1.6s var(--ease-out) both; }
  @keyframes saved { 0% { opacity: 0; transform: translateY(4px); } 15%, 70% { opacity: 1; transform: none; } 100% { opacity: 0; } }
  .note { color: var(--text-3); font-size: 0.84rem; }
  .error { color: var(--danger); font-size: 0.88rem; }
  .skeleton.block { height: 180px; }
</style>
