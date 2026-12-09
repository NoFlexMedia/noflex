<!-- SPDX-License-Identifier: AGPL-3.0-only -->

<script lang="ts">
  import type { RouteProps } from "svelte-tv-native/primitives/router";
  import { WORK_DETAIL } from "$lib/graphql/documents.js";
  import { createQuery } from "$lib/graphql.svelte.js";
  import CatalogState from "$components/CatalogState.svelte";
  import SkeletonPulse from "$components/SkeletonPulse.svelte";
  import BookDetail from "$components/BookDetail.svelte";
  import TitleDetail from "$components/TitleDetail.svelte";
  import { color, PAGE_WIDTH, PAGE_X, radius, SCREEN } from "../theme.js";

  let { params }: RouteProps = $props();
  const detail = createQuery(WORK_DETAIL, () => params.id ? { id: params.id } : null);
  const work = $derived(detail.data()?.work);
</script>

{#if work && work.id === params.id}
  {#key work.id}
    {#if work.kind === "AUDIO_BOOK" || work.kind === "BOOK"}
      <BookDetail {work} editions={detail.data()?.editions ?? []} />
    {:else}
      <TitleDetail {work} editions={detail.data()?.editions ?? []} refetch={detail.refetch} />
    {/if}
  {/key}
{:else}
  <view x={PAGE_X} width={PAGE_WIDTH} height={SCREEN.height} forwardFocus={0}>
    {#if detail.error() || (!detail.fetching() && !work)}
      <CatalogState y={380} error title="This title is out of reach" detail={detail.error() || undefined} action={detail.refetch} />
    {:else}
      <SkeletonPulse>
        <view y={72} width={340} height={510} borderRadius={radius.m} color={color.surface2} skipFocus />
        <view x={400} y={430} width={680} height={66} borderRadius={radius.s} color={color.surface2} skipFocus />
        <view x={400} y={520} width={910} height={62} borderRadius={radius.s} color={color.surface2} skipFocus />
        <view x={400} y={596} width={220} height={76} borderRadius={radius.l} color={color.surface2} skipFocus />
      </SkeletonPulse>
    {/if}
  </view>
{/if}
