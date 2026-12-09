<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script lang="ts">
  import { Text, useHold, View, type ElementNode } from "svelte-tv-native";
  import { useNavigate } from "svelte-tv-native/primitives/router";
  import { showActions } from "$lib/actionSheet.svelte.js";
  import { titlePath } from "$lib/externalIds.js";
  import { canRequest, onWatchlist, openRequest, requestFor, toggleWatchlist, watchable } from "$lib/requests.svelte.js";
  import type { DiscoverItem, WatchlistItem } from "$lib/types.js";
  import { openWorkMenu } from "$lib/workMenu.svelte.js";
  import Artwork, { ART_FOCUS } from "$components/Artwork.svelte";
  import Icon from "$components/Icon.svelte";
  import WorkCard from "$components/WorkCard.svelte";
  import ScriptText from "$components/ScriptText.svelte";
  import StatusChip from "$components/StatusChip.svelte";
  import { chip, color, COMPACT_POSTER, motion, POSTER, radius, richMotion, type, weight } from "$theme";

  /**
   * A title from a discovery provider or the watchlist. One the viewer can play
   * is the library's own card; the rest open their page in Discover, and
   * holding OK offers to request them or keep them on the watchlist.
   */
  let { item, id, meta, autofocus = false, compact = false }: { item: DiscoverItem | WatchlistItem; id: string; meta?: string; autofocus?: boolean; compact?: boolean } = $props();
  const size = $derived(compact ? COMPACT_POSTER : POSTER);
  const navigate = useNavigate();
  let focused = $state(false);
  let pressed = $state(false);
  const RING = 6;
  const HOLD = 600;
  const art = $derived({ kind: item.kind, images: item.posterUrl ? [{ kind: "PRIMARY", url: item.posterUrl }] : [] } as Parameters<typeof Artwork>[1]["work"]);
  const req = $derived(requestFor(item));
  const saved = $derived(onWatchlist(item));
  const credit = $derived("credit" in item ? item.credit : null);
  const line = $derived(meta ?? credit ?? [item.year, item.kind === "SERIES" ? "Series" : "Film"].filter(Boolean).join(" · "));
  const path = $derived(titlePath(item));
  const lift = { scale: motion.spring };

  function open() {
    pressed = false;
    if (focused && path) navigate(path);
  }

  function menu() {
    pressed = false;
    if (!focused) return;
    const choices = [{ value: "open", label: "Go to title" }];
    if (!req && canRequest(item.kind)) choices.unshift({ value: "request", label: "Request" });
    if (watchable(item)) choices.push({ value: "watchlist", label: saved ? "Remove from watchlist" : "Add to watchlist" });
    const subtitle = [item.year, item.kind === "SERIES" ? "Series" : "Film"].filter(Boolean).join(" · ");
    showActions({ title: item.title, subtitle, choices, pick: (value) => {
      if (value === "open") open();
      else if (value === "request") openRequest(item);
      else if (value === "watchlist") void toggleWatchlist(item);
    } });
  }

  const [hold, release] = useHold({
    holdThreshold: HOLD,
    holdRequiresRepeat: typeof navigator !== "undefined" && /web[o0]s|netcast/i.test(navigator.userAgent),
    onEnter: () => { if (focused && path) navigate(path); pressed = false; },
    onHold: menu,
  });
</script>

{#if item.work}
  <WorkCard {id} work={item.work} {autofocus} {compact} onOpen={(work) => navigate(`/works/${work.id}`)} onMenu={openWorkMenu} />
{:else}
  <View {id} width={size.width} height={size.total} {autofocus}
    announce={line ? `${item.title}, ${line}` : item.title}
    scale={focused ? (pressed ? 1.02 : 1.07) : 1} zIndex={focused ? 5 : 1}
    transition={richMotion() ? lift : undefined}
    onFocusChanged={(has) => { focused = has; if (!has) pressed = false; }}
    onEnter={(event, target, node) => { if (!event?.repeat) pressed = true; return hold(event, target, node as ElementNode); }}
    onEnterRelease={(event, target, node) => release(event, target, node as ElementNode)}
    onKeyPress={(event, key) => {
      if (key !== "Menu" && event.key !== "ContextMenu") return false;
      if (!event.repeat) menu();
      return true;
    }}>
    <Artwork work={art} width={size.width} height={size.height} />
    {#if req}
      <StatusChip request={req} x={12} y={size.height - 12 - (chip.compact.line + 2 * chip.compact.insetY)} solid maxWidth={size.width - 24} />
    {/if}
    {#if saved}
      <View x={size.width - 52} y={12} width={40} height={40} borderRadius={20} color={0x07080bd9} skipFocus>
        <Icon name="bookmark-simple-fill" size={24} x={8} y={8} color={color.accent} />
      </View>
    {/if}
    <ScriptText y={size.height + 16} width={size.width} text={item.title} alternatives={["originalTitle" in item ? item.originalTitle : null]}
      fontSize={type.caption} fontWeight={weight.semibold} color={focused ? color.text : color.text2} marquee={focused} />
    <Text y={size.height + 50} width={size.width} contain="width" maxLines={1} fontSize={22} color={color.text3}>{line}</Text>
    <View x={-RING} y={-RING} width={size.width + 2 * RING} height={size.height + 2 * RING}
      color={color.clear} borderRadius={radius.m + RING} border={{ width: 4, color: ART_FOCUS }}
      alpha={focused ? 1 : 0} transition={richMotion() ? { alpha: motion.fast } : undefined} skipFocus />
  </View>
{/if}
