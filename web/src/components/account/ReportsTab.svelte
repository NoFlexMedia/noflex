<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script>
  import Flag from "phosphor-svelte/lib/Flag";
  import { untrack } from "svelte";
  import { MyProblemReportsStore } from "$houdini";
  import { failure, fetchQuery, nextPage, refetch } from "$lib/graphql.js";
  import { reportPushes } from "$lib/reports.svelte.js";
  import { attempt } from "$lib/ui.svelte.js";
  import State from "$components/State.svelte";
  import ReportList from "$components/reports/ReportList.svelte";

  // The viewer's reports and those they joined, each with its conversation.
  const store = new MyProblemReportsStore();
  $effect(() => { fetchQuery(store); });
  let reports = $derived(($store.data?.myProblemReports.edges ?? []).map((edge) => edge.node));

  // A report made on another device, or joined, reads the list again.
  let seenPush = reportPushes();
  $effect(() => {
    const version = reportPushes();
    if (version === seenPush) return;
    seenPush = version;
    untrack(() => refetch(store));
  });
</script>

<ReportList {reports} loading={$store.fetching} error={failure($store)}>
  {#snippet empty()}
    <State compact icon={Flag} title="You haven’t reported anything" message="If something won’t play, sounds wrong or is the wrong title, choose Report a problem on its page or in the player’s settings." />
  {/snippet}
  {#snippet more()}
    {#if $store.pageInfo?.hasNextPage}<div class="more"><button class="btn sm" onclick={() => attempt(() => nextPage(store))}>Show older</button></div>{/if}
  {/snippet}
</ReportList>

<style>
  .more { display: flex; justify-content: center; margin-top: 12px; }
</style>
