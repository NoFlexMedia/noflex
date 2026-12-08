<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script>
  import CaretRight from "phosphor-svelte/lib/CaretRight";
  import { DiscoverTitleStore, graphql, RequestMediaStore, RequestPolicyStore } from "$houdini";
  import { request } from "$lib/graphql.js";
  import { app } from "$lib/session.svelte.js";
  import { settle, toInputs } from "$lib/acquisitionOptions.js";
  import { discovery, idInputs, noteRequest, requestDialog } from "$lib/requests.svelte.js";
  import { attempt, toast } from "$lib/ui.svelte.js";
  import Artwork from "$components/Artwork.svelte";
  import Dialog from "$components/ui/Dialog.svelte";
  import Segmented from "$components/ui/Segmented.svelte";
  import Select from "$components/ui/Select.svelte";
  import AcquisitionOptions from "./AcquisitionOptions.svelte";
  import SeasonPicker from "./SeasonPicker.svelte";

  // Mounted once by the layout; `requestDialog` says what it's for.
  const connections = graphql(`
    query RequestConnections($kind: WorkKind!) @cache(policy: NetworkOnly) {
      standard: requestChoices(kind: $kind, quality: STANDARD) { ...RequestChoice }
      uhd: requestChoices(kind: $kind, quality: UHD) { ...RequestChoice }
    }
  `);

  // An administrator can ask on someone else's behalf.
  const people = graphql(`
    query RequestForUsers @cache(policy: NetworkOnly) {
      users { id name username role }
    }
  `);

  let item = $derived(requestDialog.item);
  let admin = $derived(!!app.viewer?.isAdmin);
  let users = $state.raw([]);
  let series = $derived(item?.kind === "SERIES");
  let policy = $state(null);
  let title = $state(null);
  // What each connection that could take it offers at each quality, already narrowed to it by the server.
  let offered = $state.raw({ STANDARD: [], UHD: [] });
  let loading = $state(false);
  let error = $state("");
  let form = $state(fresh(null));
  let saving = $state(false);

  function fresh(seasons) {
    return { quality: "STANDARD", all: !seasons?.length, seasons: seasons ?? [], future: true, comment: "", connection: "", values: {}, forUser: "" };
  }

  // Each opening starts over, with the seasons the page picked if it did.
  $effect(() => {
    if (!requestDialog.open || !item) return;
    const opened = item;
    form = fresh(requestDialog.seasons);
    policy = null; title = null; offered = { STANDARD: [], UHD: [] }; error = "";
    loading = true;
    Promise.all([
      request(new RequestPolicyStore()).then((data) => data.requestPolicy),
      series && opened.externalIds?.length ? request(new DiscoverTitleStore(), { kind: "SERIES", ids: idInputs(opened.externalIds) }).then((data) => data.discoverTitle) : null,
    ]).then(([nextPolicy, nextTitle]) => {
      if (requestDialog.item !== opened) return;
      policy = nextPolicy;
      title = nextTitle;
      loading = false;
      // What each connection that could take it offers, for those allowed to choose.
      if (admin) request(people).then((data) => {
        if (requestDialog.item === opened) users = data.users.filter((user) => user.role !== "GUEST" && user.id !== app.viewer?.id);
      }, () => {});
      if (nextPolicy.advanced) request(connections, { kind: opened.kind }).then((data) => {
        if (requestDialog.item === opened) offered = { STANDARD: data.standard, UHD: data.uhd };
      }, () => {});
    }, (cause) => {
      if (requestDialog.item !== opened) return;
      loading = false;
      error = cause.message;
    });
  });

  let uhd = $derived(discovery.canRequestUhd && policy?.requestUhd);
  let approves = $derived(policy && (form.quality === "UHD" ? policy.autoApproveUhd : series ? policy.autoApproveSeries : policy.autoApproveMovies));
  let quota = $derived(policy && !policy.unlimited ? (series ? policy.seriesQuota : policy.movieQuota) : null);
  let ready = $derived(!!item && !loading && !error && (!series || form.all || form.seasons.length > 0));

  let quality = $derived(uhd ? form.quality : "STANDARD");
  let options = $derived(offered[quality]);
  const targetOf = (c) => `${c.pluginId}/${c.connectionId}`;
  let connection = $derived(options.find((c) => targetOf(c) === form.connection));
  let scope = $derived({ kinds: item ? [item.kind] : [], quality });

  // Another service names other things, so nothing chosen on the last one carries over.
  function setConnection(value) {
    form.connection = value;
    form.values = {};
  }
  // A connection's choices differ by quality: keep what still fits, or drop a service that doesn't take it.
  function setQuality(value) {
    form.quality = value;
    const next = offered[uhd ? value : "STANDARD"].find((c) => targetOf(c) === form.connection);
    if (!next) setConnection("");
    else form.values = settle(next.options, form.values, { kinds: [item.kind], quality: value });
  }

  async function submit(event) {
    event.preventDefault();
    if (!ready) return;
    const advanced = policy?.advanced && connection ? { searchNow: null, values: toInputs(form.values, connection.options, scope) } : null;
    const input = {
      kind: item.kind,
      externalIds: idInputs(item.externalIds),
      title: item.title,
      year: item.year ?? null,
      quality,
      seasons: series && !form.all ? form.seasons : [],
      monitorFuture: series ? form.future : false,
      comment: form.comment.trim() || null,
      posterUrl: item.posterUrl ?? null,
      anime: !!title?.anime,
      language: item.originalLanguage ?? null,
      options: advanced,
      forUser: admin && form.forUser ? form.forUser : null,
    };
    saving = true;
    const result = await attempt(() => request(new RequestMediaStore(), { input }));
    saving = false;
    if (!result) return;
    const { joined, request: made } = result.requestMedia;
    noteRequest(made);
    requestDialog.open = false;
    const forName = users.find((user) => user.id === form.forUser)?.name;
    if (forName) toast(joined ? `${forName} joined the request for ${item.title}` : `Requested ${item.title} for ${forName}`, "success");
    else if (joined) toast("Already requested — we’ll let you know too", "success");
    else if (made.status === "PENDING") toast(`Requested ${item.title}. An administrator approves it first.`, "success");
    else toast(`Requested ${item.title}`, "success");
  }
</script>

<Dialog bind:open={requestDialog.open} title="Request {item?.title ?? ''}" width={520}>
  {#if item}
    <form id="request-form" class="stack" onsubmit={submit}>
      <div class="what">
        <span class="poster"><Artwork work={{ title: item.title, kind: item.kind, images: item.posterUrl ? [{ kind: "PRIMARY", url: item.posterUrl }] : [] }} width={64} /></span>
        <div>
          <strong>{item.title}</strong>
          <small>{[item.year, series ? "Series" : "Film"].filter(Boolean).join(" · ")}</small>
          {#if policy}<small class="note">{approves ? "It’s fetched without waiting for approval." : "An administrator approves it before it’s fetched."}{#if quota != null} You can request {quota} {series ? "series" : quota === 1 ? "film" : "films"} every {policy.quotaDays} {policy.quotaDays === 1 ? "day" : "days"}.{/if}</small>{/if}
        </div>
      </div>

      {#if error}
        <p class="error" role="alert">{error}</p>
      {:else if loading}
        <div class="skeleton line"></div>
        {#if series}{#each Array(3) as _}<div class="skeleton row"></div>{/each}{/if}
      {:else}
        {#if uhd}
          <div class="field quality"><span>Quality</span><Segmented value={form.quality} onchange={setQuality} label="Quality" items={[{ value: "STANDARD", label: "Standard" }, { value: "UHD", label: "4K" }]} /></div>
        {/if}

        {#if series}
          <SeasonPicker seasons={title?.seasons ?? []} bind:all={form.all} bind:selected={form.seasons} bind:future={form.future} />
        {/if}

        <label class="field">Note for the administrator<textarea bind:value={form.comment} rows="2" maxlength="500" placeholder="Optional"></textarea></label>

        {#if (policy?.advanced && options.length) || (admin && users.length)}
          <details class="advanced">
            <summary><CaretRight size={14} />Advanced</summary>
            <div class="form-grid">
              {#if admin && users.length}
                <label class="field">Request for<Select bind:value={form.forUser} label="Request for" items={[{ value: "", label: "Me" }, ...users.map((user) => ({ value: user.id, label: user.name, hint: user.username !== user.name ? user.username : undefined }))]} /></label>
              {/if}
              {#if policy?.advanced && options.length}
              <label class="field">Service<Select value={form.connection} onchange={setConnection} placeholder="As the routes decide" label="Service" items={[{ value: "", label: "As the routes decide" }, ...options.map((c) => ({ value: targetOf(c), label: c.name, hint: c.quality4K ? "4K" : undefined }))]} /></label>
              {#if connection}<AcquisitionOptions fields={connection.options} bind:values={form.values} {scope} idPrefix="request-option" />{/if}
              {/if}
            </div>
          </details>
        {/if}
      {/if}
    </form>
  {/if}
  {#snippet footer()}
    <button class="btn ghost" onclick={() => (requestDialog.open = false)}>Cancel</button>
    <button class="btn primary" form="request-form" disabled={!ready || saving}>{#if saving}<span class="spinner sm"></span>{/if}Request{#if series && !loading && !form.all && form.seasons.length} {form.seasons.length} {form.seasons.length === 1 ? "season" : "seasons"}{/if}</button>
  {/snippet}
</Dialog>

<style>
  .what { display: flex; gap: 14px; align-items: flex-start; }
  .poster { width: 64px; flex: none; }
  .what div { display: grid; gap: 2px; min-width: 0; }
  .what strong { font-size: 1rem; font-weight: 650; }
  .what small { color: var(--text-3); font-size: 0.84rem; }
  .what .note { color: var(--text-2); margin-top: 6px; }
  .error { color: var(--danger); font-size: 0.9rem; }
  .skeleton.line { height: 36px; width: 180px; border-radius: 999px; }
  .skeleton.row { height: 22px; border-radius: 6px; }
  .field > span { font-size: 0.84rem; }
  .quality { justify-items: start; }
  .advanced summary { display: inline-flex; align-items: center; gap: 6px; cursor: pointer; color: var(--text-2); font-size: 0.88rem; font-weight: 600; list-style: none; }
  .advanced summary::-webkit-details-marker { display: none; }
  .advanced summary :global(svg) { transition: transform var(--t) var(--ease-out); }
  .advanced[open] summary :global(svg) { transform: rotate(90deg); }
  .advanced .form-grid { margin-top: 12px; }
</style>
