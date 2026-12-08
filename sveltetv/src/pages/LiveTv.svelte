<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script lang="ts">
  import { View, VirtualGrid } from "svelte-tv-native";
  import { Image } from "svelte-tv-native/primitives";
  import type { RouteProps } from "svelte-tv-native/primitives/router";
  import { LIVE_CHANNELS, LIVE_GUIDE } from "$lib/graphql/documents.js";
  import { createQuery, request } from "$lib/graphql.svelte.js";
  import type { ResultOf } from "$lib/graphql/document.js";
  import { playChannel, player } from "$lib/playback.svelte.js";
  import { app } from "$lib/session.svelte.js";
  import { mediaUrl } from "$lib/tokens.js";
  import { poll } from "$lib/ui.svelte.js";
  import Icon from "$components/Icon.svelte";
  import CatalogState from "$components/CatalogState.svelte";
  import CatalogPage from "./CatalogPage.svelte";
  import CatalogSkeleton from "./CatalogSkeleton.svelte";
  import { color, radius, type, weight } from "$theme";

  let { isAlive }: RouteProps = $props();
  type Program = ResultOf<typeof LIVE_GUIDE>["liveTvGuide"]["nodes"][number];
  const CARD = { width: 540, height: 200 };
  const GAP = 28;
  const MINUTE = 60_000;
  const channels = createQuery(LIVE_CHANNELS);
  const list = $derived(channels.data()?.liveTvChannels.nodes.filter((channel) => channel.enabled) ?? []);
  const channelKey = $derived(JSON.stringify(list.map((channel) => channel.id)));
  let onNow = $state.raw(new Map<string, Program>());
  let now = $state(Date.now());

  $effect(() => {
    if (!isAlive()) return;
    const channelIds: string[] = JSON.parse(channelKey);
    if (!channelIds.length) return;
    let active = true;
    let latest = 0;
    async function loadGuide() {
      const run = ++latest;
      const time = Date.now();
      now = time;
      try {
        const data = await request(LIVE_GUIDE, {
          channelIds, start: new Date(time).toISOString(), end: new Date(time + MINUTE).toISOString(),
        });
        if (active && run === latest) {
          const current = data.liveTvGuide.nodes.filter((program) => Date.parse(program.startAt) <= time && time < Date.parse(program.endAt));
          onNow = new Map(current.map((program) => [program.channelId, program]));
        }
      } catch {
        if (active && run === latest) onNow = new Map();
      }
    }
    onNow = new Map();
    void loadGuide();
    const stop = poll(() => { if (!player.current) void loadGuide(); }, MINUTE);
    return () => { active = false; stop(); };
  });

  function progress(program: Program) {
    const start = Date.parse(program.startAt);
    return Math.max(0, Math.min(1, (now - start) / (Date.parse(program.endAt) - start)));
  }
</script>

<CatalogPage title="Live TV">
  {#if channels.data()}
    {#if list.length}
      <VirtualGrid id="live-channels" width={3 * (CARD.width + GAP)} columns={3} rows={4} buffer={2} gap={GAP} scroll="always"
        each={list} getKey={(channel) => channel.id}>
        {#snippet children(channel)}
          {@const logo = mediaUrl(channel.logoUrl)}
          {@const program = onNow.get(channel.id)}
          <View id={`channel-${channel.id}`} width={CARD.width} height={CARD.height} borderRadius={radius.l}
            style={{ color: color.surface, border: { width: 3, color: color.line },
              focus: { color: color.surface3, border: { width: 3, color: color.focus }, scale: 1.04, zIndex: 2 } }}
            announce={channel.name} onEnter={() => { void playChannel(channel); return true; }}>
            {#if logo}
              <Image src={logo} x={24} y={24} width={64} height={64} />
            {:else}
              <Icon name="television" size={52} x={28} y={28} color={color.text3} />
            {/if}
            <text x={112} y={24} width={CARD.width - 136} contain="width" maxLines={1} fontSize={type.caption} fontWeight={weight.semibold} color={color.accent}>{channel.number ?? "Live"}</text>
            <text x={112} y={56} width={CARD.width - 136} contain="width" maxLines={1} fontSize={type.body} fontWeight={weight.semibold}>{channel.name}</text>
            <text x={24} y={118} width={CARD.width - 48} contain="width" maxLines={1} fontSize={type.caption} color={color.text2}>
              {player.preparing === channel.id ? "Tuning…" : program?.title ?? "No guide information"}
            </text>
            {#if program}
              <view x={24} y={166} width={CARD.width - 48} height={6} borderRadius={3} color={color.surface3}>
                <view width={(CARD.width - 48) * progress(program)} height={6} borderRadius={3} color={color.accent} />
              </view>
            {/if}
          </View>
        {/snippet}
      </VirtualGrid>
    {:else}
      <CatalogState icon="television" title="No channels yet" detail={app.viewer?.isAdmin ? "Add an M3U tuner source from a browser and its channels appear here." : "Live TV hasn’t been set up on this server yet."} />
    {/if}
  {:else if channels.error()}
    <CatalogState error title="Live TV is out of reach" detail={channels.error()} action={channels.refetch} />
  {:else}
    <CatalogSkeleton columns={3} rows={3} width={CARD.width} height={CARD.height} gap={GAP} captions={false} />
  {/if}
</CatalogPage>
