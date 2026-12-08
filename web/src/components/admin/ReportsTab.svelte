<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script>
  import Flag from "phosphor-svelte/lib/Flag";
  import { untrack } from "svelte";
  import { ProblemReportsStore } from "$houdini";
  import { failure, fetchQuery, nextPage, refetch } from "$lib/graphql.js";
  import { CATEGORIES, reportPushes } from "$lib/reports.svelte.js";
  import { attempt } from "$lib/ui.svelte.js";
  import State from "$components/State.svelte";
  import Segmented from "$components/ui/Segmented.svelte";
  import Select from "$components/ui/Select.svelte";
  import ReportList from "$components/reports/ReportList.svelte";

  /** `admin` is the page's Admin store, for its libraries. */
  let { admin } = $props();

  const store = new ProblemReportsStore();
  let status = $state("OPEN");
  let category = $state("");
  let library = $state("");
  let libraries = $derived(($admin.data?.libraries ?? []).filter((item) => item.kind !== "PHOTOS"));
  $effect(() => { fetchQuery(store, { status, category: category || null, library: library || null }); });
  let reports = $derived(($store.data?.problemReports.edges ?? []).map((edge) => edge.node));

  // Every report is pushed to administrators and lands in the cache in place;
  // the list reads itself again so a new one joins it and a resolved one leaves.
  let seenPush = reportPushes();
  $effect(() => {
    const version = reportPushes();
    if (version === seenPush) return;
    seenPush = version;
    untrack(() => refetch(store));
  });
</script>

<div class="filters">
  <Segmented bind:value={status} label="Status" items={[{ value: "OPEN", label: "Open" }, { value: "RESOLVED", label: "Resolved" }]} />
  <div class="pick"><Select bind:value={category} label="Category" items={[{ value: "", label: "Any problem" }, ...CATEGORIES.map((item) => ({ value: item.value, label: item.label }))]} /></div>
  {#if libraries.length > 1}<div class="pick"><Select bind:value={library} label="Library" items={[{ value: "", label: "Every library" }, ...libraries.map((item) => ({ value: item.id, label: item.name }))]} /></div>{/if}
</div>

<ReportList {reports} admin {libraries} loading={$store.fetching} error={failure($store)}>
  {#snippet empty()}
    <State compact icon={Flag} title={status === "OPEN" && !category && !library ? "Nothing’s wrong, as far as anyone’s said" : "No reports match"} message={status === "OPEN" && !category && !library ? "When someone reports a problem with a title, it lands here." : "Try another category or library."} />
  {/snippet}
  {#snippet more()}
    {#if $store.pageInfo?.hasNextPage}<div class="more"><button class="btn sm" onclick={() => attempt(() => nextPage(store))}>Show older</button></div>{/if}
  {/snippet}
</ReportList>

<style>
  .filters { display: flex; flex-wrap: wrap; gap: 10px; align-items: center; margin-bottom: 18px; }
  .pick { width: min(100%, 220px); }
  .more { display: flex; justify-content: center; margin-top: 12px; }
</style>
