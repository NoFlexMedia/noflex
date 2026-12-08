<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script>
  import { AcquisitionConnectionsStore, AdminRequestSeasonsStore, ApproveMediaRequestStore, RejectMediaRequestStore, UpdateMediaRequestStore } from "$houdini";
  import { fromList, settle, toInputs } from "$lib/acquisitionOptions.js";
  import { request } from "$lib/graphql.js";
  import { noteRequest } from "$lib/requests.svelte.js";
  import { attempt, toast } from "$lib/ui.svelte.js";
  import AcquisitionOptions from "$components/discover/AcquisitionOptions.svelte";
  import SeasonPicker from "$components/discover/SeasonPicker.svelte";
  import Dialog from "$components/ui/Dialog.svelte";
  import Segmented from "$components/ui/Segmented.svelte";
  import Select from "$components/ui/Select.svelte";

  /**
   * One form for an administrator's decisions. `edit` changes a request in
   * any status; `approve` is the same form, approving as it reads (and
   * reopening a rejected or cancelled request); `reject` takes only a note.
   */
  let { open = $bindable(false), decision = "approve", request: req = null, ondone = null } = $props();

  let reject = $derived(decision === "reject");
  let series = $derived(req?.kind === "SERIES");
  let reopening = $derived(decision === "approve" && req && req.status !== "PENDING");

  let initial = $state(blank());
  let form = $state(blank());
  let note = $state("");
  let saving = $state(false);
  let connections = $state.raw(null);
  let connectionsError = $state("");
  let seasonChoices = $state.raw(null);

  function blank() {
    return { quality: "STANDARD", all: true, seasons: [], future: false, connection: "", values: {} };
  }

  /** The form as `r` reads now. */
  function from(r) {
    return {
      quality: r.quality,
      all: !r.seasons.length,
      seasons: [...r.seasons],
      future: r.monitorFuture,
      connection: r.acquisition?.connectionId ? `${r.acquisition.pluginId}/${r.acquisition.connectionId}` : "",
      values: fromList(r.options?.values),
    };
  }

  $effect(() => {
    if (!open || !req) return;
    const opened = req;
    note = "";
    initial = from(opened);
    form = from(opened);
    if (reject) return;
    connections = null; connectionsError = ""; seasonChoices = null;
    request(new AcquisitionConnectionsStore(), { fresh: false }).then((data) => {
      if (req !== opened) return;
      connections = data.acquisitionConnections.filter((c) => !c.error && c.kinds.includes(opened.kind));
    }, (cause) => { if (req === opened) { connections = []; connectionsError = cause.message; } });
    if (opened.kind === "SERIES") {
      request(new AdminRequestSeasonsStore(), { id: opened.id }).then((data) => {
        if (req === opened) seasonChoices = data.mediaRequest?.seasonChoices ?? [];
      }, () => { if (req === opened) seasonChoices = []; });
    }
  });

  // Without a provider, the seasons it asks for are still there to keep or drop.
  let seasons = $derived(seasonChoices?.length ? seasonChoices : (req?.seasons ?? []).map((number) => ({ number, title: "", episodeCount: null, episodesInLibrary: 0, availability: "NONE" })));
  let connection = $derived(connections?.find((c) => `${c.pluginId}/${c.connectionId}` === form.connection));
  let known = $derived(connections == null || !form.connection || !!connection);
  let scope = $derived({ kinds: req ? [req.kind] : [], quality: form.quality });

  // Another service names other things, so nothing chosen on the last one carries over.
  function setConnection(value) {
    form.connection = value;
    form.values = {};
  }
  // A 4K request usually belongs on another server: unless the administrator
  // picks one, the routes choose again.
  function setQuality(value) {
    form.quality = value;
    if (value !== initial.quality && form.connection === initial.connection && initial.connection) setConnection("");
    else if (value === initial.quality && !form.connection && initial.connection) {
      Object.assign(form, { connection: initial.connection, values: { ...initial.values } });
    } else if (connection) form.values = settle(connection.options, form.values, { kinds: [req.kind], quality: value });
  }

  const same = (a, b) => a.length === b.length && a.every((x, i) => x === b[i]);
  /** What the form changes, as `MediaRequestChangesInput`. */
  let changes = $derived.by(() => {
    const out = {};
    if (form.quality !== initial.quality) out.quality = form.quality;
    if (series) {
      const wanted = form.all ? [] : [...form.seasons].sort((a, b) => a - b);
      const had = initial.all ? [] : [...initial.seasons].sort((a, b) => a - b);
      if (!same(wanted, had)) out.seasons = wanted;
      if (form.future !== initial.future) out.monitorFuture = form.future;
    }
    if (form.connection !== initial.connection) {
      const [pluginId, ...rest] = form.connection.split("/");
      out.target = form.connection ? { pluginId, connectionId: rest.join("/") } : { pluginId: null, connectionId: null };
    }
    if (JSON.stringify(form.values) !== JSON.stringify(initial.values)) {
      out.options = { searchNow: req?.options?.searchNow ?? null, values: toInputs(form.values, connection?.options, scope) };
    }
    return out;
  });
  let changed = $derived(Object.keys(changes).length > 0);
  let ready = $derived(reject || !series || form.all || form.seasons.length > 0);

  async function submit(event) {
    event.preventDefault();
    if (!ready) return;
    const id = req.id;
    const text = note.trim() || null;
    saving = true;
    let result;
    if (reject) {
      result = await attempt(() => request(new RejectMediaRequestStore(), { id, note: text }), `Rejected ${req.title}`);
      if (result) noteRequest(result.rejectMediaRequest);
    } else if (decision === "approve") {
      result = await attempt(() => request(new ApproveMediaRequestStore(), { id, changes: changed ? changes : null, note: text }));
      if (result) {
        const made = result.approveMediaRequest;
        noteRequest(made);
        toast(made.id === id ? `${reopening ? "Reopened" : "Approved"} ${req.title}` : `${req.title} joined the open request for it`, "success");
      }
    } else {
      result = await attempt(() => request(new UpdateMediaRequestStore(), { id, changes, note: text }));
      if (result) {
        const { merged, request: now } = result.updateMediaRequest;
        noteRequest(now);
        toast(merged ? `${req.title} joined the open ${now.quality === "UHD" ? "4K " : ""}request for it` : `Changed ${req.title}`, "success");
      }
    }
    saving = false;
    if (!result) return;
    open = false;
    ondone?.();
  }

  let heading = $derived(reject ? "Reject" : decision === "edit" ? "Change" : reopening ? "Reopen" : "Approve");
  let description = $derived(
    reject ? "They’re told it was rejected, with your note if you leave one."
    : decision === "edit" ? (req?.status === "PENDING" ? "It still waits for approval." : ["REJECTED", "CANCELLED"].includes(req?.status) ? "It stays closed until you approve it." : "Its service changes it now, or it moves to the new one.")
    : "Change anything first: it goes as it reads here.",
  );
</script>

<Dialog bind:open title="{heading} {req?.title ?? ''}" {description} width={560}>
  <form id="decision-form" class="stack" onsubmit={submit}>
    {#if !reject && req}
      <div class="field quality"><span>Quality</span><Segmented value={form.quality} onchange={setQuality} label="Quality" items={[{ value: "STANDARD", label: "Standard" }, { value: "UHD", label: "4K" }]} /></div>

      {#if series}
        <SeasonPicker {seasons} lockHeld={false} loading={seasonChoices == null} bind:all={form.all} bind:selected={form.seasons} bind:future={form.future} />
      {/if}

      <fieldset class="where">
        <legend>Where it goes</legend>
        {#if connections == null}
          <div class="form-grid"><span class="skeleton select"></span><span class="skeleton select"></span></div>
        {:else if connectionsError}
          <p class="error" role="alert">The services didn’t load: {connectionsError}</p>
        {:else}
          <label class="field">Service<Select value={form.connection} onchange={setConnection} label="Service" items={[{ value: "", label: "As the routes decide" }, ...connections.map((c) => ({ value: `${c.pluginId}/${c.connectionId}`, label: c.name, hint: [c.pluginName, c.quality4K ? "4K" : ""].filter(Boolean).join(" · ") }))]} /></label>
          {#if !known}<p class="faint small">Its current service can’t be reached, so there’s nothing to choose from it.</p>{/if}
          {#if connection?.options.length}
            <div class="form-grid"><AcquisitionOptions fields={connection.options} bind:values={form.values} {scope} idPrefix="decision-option" /></div>
          {/if}
        {/if}
      </fieldset>
    {/if}
    <label class="field">{reject ? "Why" : "Note to the requester"}<textarea bind:value={note} rows="2" maxlength="500" placeholder={reject ? "Optional — the requester sees this" : "Optional"}></textarea></label>
  </form>
  {#snippet footer()}
    <button class="btn ghost" onclick={() => (open = false)}>Cancel</button>
    <button class="btn {reject ? 'danger' : 'primary'}" form="decision-form" disabled={saving || !ready || (decision === "edit" && !changed && !note.trim())}>{#if saving}<span class="spinner sm"></span>{/if}{reject ? "Reject" : decision === "edit" ? "Save changes" : reopening ? (changed ? "Reopen with changes" : "Reopen") : changed ? "Approve with changes" : "Approve"}</button>
  {/snippet}
</Dialog>

<style>
  .quality { justify-items: start; }
  .quality > span { font-size: 0.84rem; }
  .where { display: grid; gap: 12px; margin: 0; padding: 0; border: 0; min-width: 0; }
  legend { padding: 0; margin-bottom: 8px; font-size: 0.84rem; font-weight: 550; color: var(--text-2); }
  .skeleton.select { display: block; height: 40px; border-radius: var(--r-s); }
  .error { color: var(--danger); font-size: 0.9rem; }
  .small { font-size: 0.82rem; }
</style>
