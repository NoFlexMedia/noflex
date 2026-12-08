<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script module>
  export const SWITCHES = [
    { key: "discover", label: "Browse Discover", hint: "See titles outside the library." },
    { key: "requestMovies", label: "Request films" },
    { key: "requestSeries", label: "Request series" },
    { key: "requestUhd", label: "Request 4K", hint: "Where a 4K service is set up." },
    { key: "autoApproveMovies", label: "Films need no approval" },
    { key: "autoApproveSeries", label: "Series need no approval" },
    { key: "autoApproveUhd", label: "4K needs no approval" },
    { key: "advanced", label: "Choose service options", hint: "Pick the quality profile, folder and server when requesting." },
    { key: "autoRequestWatchlist", label: "Request what they add to their Watchlist", hint: "Once they turn it on in their account." },
    { key: "reportProblems", label: "Can report problems", hint: "Tell administrators what’s wrong with a title. Guests never can." },
  ];
</script>

<script>
  import Select from "$components/ui/Select.svelte";

  /**
   * What a user may request. `policy` holds booleans and quota numbers as
   * strings ("" for none). With `defaults`, each field may also follow them:
   * booleans are "default" | "on" | "off", and a blank quota follows them.
   */
  let { policy = $bindable(), defaults = null } = $props();
  let tri = $derived(!!defaults);
  const onOff = (value) => (value ? "On" : "Off");
  const quotaText = (value) => (value == null ? "no limit" : `${value}`);
</script>

<div class="policy">
  <div class="switches">
    {#each SWITCHES as field (field.key)}
      {#if tri}
        <div class="tri">
          <span><strong>{field.label}</strong>{#if field.hint}<small>{field.hint}</small>{/if}</span>
          <div class="pick"><Select bind:value={policy[field.key]} label={field.label} items={[{ value: "default", label: `Default · ${onOff(defaults[field.key])}` }, { value: "on", label: "On" }, { value: "off", label: "Off" }]} /></div>
        </div>
      {:else}
        <label class="toggle"><input type="checkbox" class="switch" bind:checked={policy[field.key]} /><span><strong>{field.label}</strong>{#if field.hint}<small>{field.hint}</small>{/if}</span></label>
      {/if}
    {/each}
  </div>
  <div class="form-grid quotas">
    <label class="field">Films per period<input type="number" min="0" step="1" inputmode="numeric" bind:value={policy.movieQuota} placeholder={tri ? `Default · ${quotaText(defaults.movieQuota)}` : "No limit"} /></label>
    <label class="field">Series per period<input type="number" min="0" step="1" inputmode="numeric" bind:value={policy.seriesQuota} placeholder={tri ? `Default · ${quotaText(defaults.seriesQuota)}` : "No limit"} /></label>
    <label class="field">Period, in days<input type="number" min="1" step="1" inputmode="numeric" bind:value={policy.quotaDays} placeholder={tri ? `Default · ${defaults.quotaDays}` : "7"} required={!tri} /></label>
  </div>
  {#if tri}
    <div class="tri">
      <span><strong>No limits at all</strong><small>Ignore the numbers above.</small></span>
      <div class="pick"><Select bind:value={policy.unlimited} label="No limits at all" items={[{ value: "default", label: `Default · ${onOff(defaults.unlimited)}` }, { value: "on", label: "On" }, { value: "off", label: "Off" }]} /></div>
    </div>
  {:else}
    <label class="toggle"><input type="checkbox" class="switch" bind:checked={policy.unlimited} /><span><strong>No limits at all</strong><small>Ignore the numbers above.</small></span></label>
  {/if}
</div>

<style>
  .policy { display: grid; gap: 18px; }
  .switches { display: grid; grid-template-columns: repeat(auto-fill, minmax(min(100%, 260px), 1fr)); gap: 14px 22px; }
  .tri { display: flex; align-items: center; justify-content: space-between; gap: 12px; }
  .tri > span { display: grid; gap: 2px; min-width: 0; }
  .tri strong { font-size: 0.9rem; font-weight: 600; }
  .tri small { color: var(--text-3); font-size: 0.8rem; }
  .pick { width: 150px; flex: none; }
  .quotas { grid-template-columns: repeat(auto-fit, minmax(150px, 1fr)); }
</style>
