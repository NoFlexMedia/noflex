<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script>
  import UsersThree from "phosphor-svelte/lib/UsersThree";
  import { page } from "$app/state";
  import { PhotoPartnerNameStore } from "$houdini";
  import { request } from "$lib/graphql.js";
  import ScopePage from "$components/photos/ScopePage.svelte";

  let owner = $derived(page.params.id);
  let share = $state(null);
  $effect(() => {
    const id = owner;
    request(new PhotoPartnerNameStore(), {}, { policy: "CacheAndNetwork" })
      .then((data) => { share = data.photoPartners.incoming.find((each) => each.ownerId === id) ?? null; })
      .catch(() => {});
  });
  let name = $derived(share?.owner?.name ?? "Your partner");
  const since = (value) => new Date(value).toLocaleDateString(undefined, { dateStyle: "long" });
</script>

<svelte:head><title>{name} · Photos · NoFlex</title></svelte:head>

{#key owner}
  <ScopePage kind="partner" scope={{ partner: owner }} title={`${name}’s photos`} subtitle={share?.since ? `Shared from ${since(share.since)}` : "Shared with you"} ownerName={() => name} empty={{ icon: UsersThree, title: "Nothing shared here", message: "They haven’t shared anything with you, or they’ve stopped." }} />
{/key}
