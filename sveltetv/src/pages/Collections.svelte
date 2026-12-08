<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script lang="ts">
  import { Column } from "svelte-tv-native";
  import { useNavigate, type RouteProps } from "svelte-tv-native/primitives/router";
  import { COLLECTIONS } from "$lib/graphql/documents.js";
  import { cacheEpoch, request } from "$lib/graphql.svelte.js";
  import type { ResultOf } from "$lib/graphql/document.js";
  import { app } from "$lib/session.svelte.js";
  import type { Work } from "$lib/types.js";
  import { openWorkMenu } from "$lib/workMenu.svelte.js";
  import CatalogState from "$components/CatalogState.svelte";
  import WorkRail from "$components/WorkRail.svelte";
  import CatalogPage from "./CatalogPage.svelte";
  import CatalogSkeleton from "./CatalogSkeleton.svelte";
  import { PAGE_WIDTH, SCREEN } from "$theme";

  let { isAlive }: RouteProps = $props();
  type Shelf = ResultOf<typeof COLLECTIONS>["collections"]["nodes"][number];
  const navigate = useNavigate();
  const open = (work: Work) => navigate(`/works/${work.id}`);
  let shelves = $state.raw<Shelf[] | null>(null);
  let error = $state("");
  let retry = $state(0);
  let busy = $state(true);
  let previousEpoch: number | undefined;

  // Collections live per library, and a request's complexity budget is about one page of shelves.
  async function shelvesOf(library: string, active: () => boolean): Promise<Shelf[]> {
    const found: Shelf[] = [];
    let after: string | null = null;
    do {
      const data: ResultOf<typeof COLLECTIONS> = await request(COLLECTIONS, { library, after });
      if (!active()) return [];
      found.push(...data.collections.nodes);
      after = data.collections.pageInfo?.hasNextPage ? data.collections.pageInfo.endCursor ?? null : null;
    } while (after);
    return found;
  }

  $effect(() => {
    if (!isAlive()) return;
    const epoch = cacheEpoch();
    const libraries = app.libraries.map((library) => library.id);
    retry;
    if (epoch !== previousEpoch) shelves = null;
    previousEpoch = epoch;
    let active = true;
    busy = true;
    void Promise.all(libraries.map((library) => shelvesOf(library, () => active && epoch === cacheEpoch()))).then((answers) => {
      if (!active) return;
      const seen = new Set<string>();
      shelves = answers.flat().filter((shelf) => {
        if (!shelf.items.nodes.length || seen.has(shelf.id)) return false;
        seen.add(shelf.id);
        return true;
      });
      error = "";
    }).catch((cause: unknown) => {
      if (active) error = cause instanceof Error ? cause.message : String(cause);
    }).finally(() => { if (active) busy = false; });
    return () => { active = false; };
  });
</script>

<CatalogPage title="Collections">
  {#if shelves?.length}
    <Column id="collections" width={PAGE_WIDTH} height={SCREEN.height * 2} scroll="always" gap={8}>
      {#each shelves as shelf (shelf.id)}
        <WorkRail id={`collection-${shelf.id}`} title={shelf.title} works={shelf.items.nodes} onOpen={open} onMenu={openWorkMenu} />
      {/each}
    </Column>
  {:else if error}
    <CatalogState error title="Collections are out of reach" detail={error} action={() => { retry++; }} {busy} />
  {:else if shelves}
    <CatalogState icon="cards-three" title="No collections yet" detail="Make one from a browser, and it shows up here." />
  {:else}
    <CatalogSkeleton rows={1} />
  {/if}
</CatalogPage>
