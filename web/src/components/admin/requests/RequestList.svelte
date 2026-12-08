<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script>
  import ArrowClockwise from "phosphor-svelte/lib/ArrowClockwise";
  import Check from "phosphor-svelte/lib/Check";
  import PencilSimple from "phosphor-svelte/lib/PencilSimple";
  import Prohibit from "phosphor-svelte/lib/Prohibit";
  import Tray from "phosphor-svelte/lib/Tray";
  import { untrack } from "svelte";
  import { AdminCancelMediaRequestStore, AdminRequestsStore, RetryMediaRequestStore } from "$houdini";
  import { failure, fetchQuery, nextPage, refetch, request } from "$lib/graphql.js";
  import { noteRequest, REQUEST_STATUSES, requestPushes, statusName } from "$lib/requests.svelte.js";
  import { attempt, confirmAction } from "$lib/ui.svelte.js";
  import State from "$components/State.svelte";
  import Segmented from "$components/ui/Segmented.svelte";
  import Select from "$components/ui/Select.svelte";
  import RequestCard from "$components/discover/RequestCard.svelte";
  import DecisionDialog from "./DecisionDialog.svelte";

  /** `queue`: only what waits for a decision, without filters. `users` name requesters and actors. */
  let { queue = false, users = [], oncount = null } = $props();

  const store = new AdminRequestsStore();
  let status = $state("");
  let kind = $state("");
  let user = $state("");
  let variables = $derived(queue ? { statuses: ["PENDING"], kind: null, user: null } : { statuses: status ? [status] : [], kind: kind || null, user: user || null });
  $effect(() => { fetchQuery(store, variables); });
  let requests = $derived(($store.data?.mediaRequests.edges ?? []).map((edge) => edge.node));
  $effect(() => { if ($store.data) oncount?.(requests.length); });

  // Every request is pushed to administrators; the list reads itself again on
  // each, so a new one joins it and a decided one leaves the queue.
  let seenPush = requestPushes();
  $effect(() => {
    const version = requestPushes();
    if (version === seenPush) return;
    seenPush = version;
    untrack(() => refetch(store));
  });

  let deciding = $state({ open: false, decision: "approve", request: null });
  const decide = (decision, req) => (deciding = { open: true, decision, request: req });

  async function retry(req) {
    const result = await attempt(() => request(new RetryMediaRequestStore(), { id: req.id }), `Trying ${req.title} again`);
    if (result) noteRequest(result.retryMediaRequest);
  }
  async function cancel(req) {
    if (!(await confirmAction({ title: `Cancel the request for ${req.title}?`, message: "The service stops looking for it. Nothing already downloaded is deleted, and whoever asked is told.", confirmLabel: "Cancel request", danger: true }))) return;
    const result = await attempt(() => request(new AdminCancelMediaRequestStore(), { id: req.id }), "Request cancelled");
    if (result) noteRequest(result.cancelMediaRequest);
  }
</script>

{#snippet actions(req)}
  <button class="btn ghost sm" onclick={() => decide("edit", req)}><PencilSimple size={14} />Edit</button>
  {#if req.status === "PENDING"}
    <button class="btn ghost sm" onclick={() => decide("reject", req)}><Prohibit size={14} />Reject</button>
    <button class="btn primary sm" onclick={() => decide("approve", req)}><Check size={14} weight="bold" />Approve</button>
  {:else}
    {#if req.status === "FAILED"}<button class="btn sm" onclick={() => retry(req)}><ArrowClockwise size={14} />Try again</button>{/if}
    {#if req.canCancel}<button class="btn ghost sm" onclick={() => cancel(req)}>Cancel request</button>{/if}
    {#if req.status === "REJECTED" || req.status === "CANCELLED"}<button class="btn sm" onclick={() => decide("approve", req)}><Check size={14} weight="bold" />Reopen</button>{/if}
  {/if}
{/snippet}

{#if !queue}
  <div class="filters">
    <div class="pick"><Select bind:value={status} label="Status" items={[{ value: "", label: "Any status" }, ...REQUEST_STATUSES.filter((s) => s !== "SUBMITTED").map((s) => ({ value: s, label: statusName(s) }))]} /></div>
    <Segmented bind:value={kind} label="Kind" items={[{ value: "", label: "All" }, { value: "MOVIE", label: "Films" }, { value: "SERIES", label: "Series" }]} />
    <div class="pick"><Select bind:value={user} label="Requested by" items={[{ value: "", label: "Anyone" }, ...users.map((u) => ({ value: u.id, label: u.name, hint: u.username }))]} /></div>
  </div>
{/if}

{#if $store.fetching && !$store.data}
  <ul class="requests" aria-busy="true">{#each Array(3) as _}<li class="panel skel"><span class="skeleton poster"></span><span class="lines"><span class="skeleton l1"></span><span class="skeleton l2"></span><span class="skeleton l3"></span></span></li>{/each}</ul>
{:else if failure($store) && !$store.data}
  <State kind="error" title="Requests didn’t load" message={failure($store)} action={() => refetch(store)} />
{:else if !requests.length}
  <div class="panel empty-panel"><State compact icon={Tray} title={queue ? "Nothing waits for you" : "No requests match"} message={queue ? "Requests that need approval land here. Whoever may approve their own requests skips this queue." : "Try another status, kind or person."} /></div>
{:else}
  <ul class="requests stagger">
    {#each requests as req, index (req.id)}<li style:--i={index % 20}><RequestCard request={req} admin {users} {actions} /></li>{/each}
  </ul>
  {#if $store.pageInfo?.hasNextPage}<div class="more"><button class="btn sm" onclick={() => attempt(() => nextPage(store))}>Show older</button></div>{/if}
{/if}

<DecisionDialog bind:open={deciding.open} decision={deciding.decision} request={deciding.request} ondone={() => refetch(store)} />

<style>
  .filters { display: flex; flex-wrap: wrap; gap: 10px; align-items: center; margin-bottom: 18px; }
  .pick { width: min(100%, 220px); }
  .requests { display: grid; gap: 12px; max-width: 980px; }
  .skel { display: flex; gap: 16px; }
  .skel .poster { width: 64px; aspect-ratio: 2 / 3; border-radius: 9px; flex: none; }
  .lines { flex: 1; display: grid; gap: 10px; align-content: start; }
  .l1 { height: 16px; width: 40%; border-radius: 6px; }
  .l2 { height: 24px; width: 130px; border-radius: 99px; }
  .l3 { height: 12px; width: 60%; border-radius: 6px; }
  .more { display: flex; justify-content: center; margin-top: 16px; }
</style>
