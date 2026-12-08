<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script lang="ts" generics="W extends { id: string; kind: string; images: readonly { kind: string; url: string }[] }">
  import { untrack } from "svelte";
  import { Row, Text, useHold, View, type ElementNode } from "svelte-tv-native";
  import { useLocation } from "svelte-tv-native/primitives/router";
  import { createRollout } from "$lib/rollout.js";
  import type { SeasonEntry } from "$lib/seasons.js";
  import type { RequestChip } from "$lib/types.js";
  import Artwork, { ART_FOCUS } from "$components/Artwork.svelte";
  import Chip from "$components/Chip.svelte";
  import StatusChip from "$components/StatusChip.svelte";
  import { chip, color, GUTTER, motion, PAGE_WIDTH, POSTER, RAIL_GAP, RAIL_HEADING, railHeight, radius, richMotion, type, weight } from "$theme";

  /**
   * A series' seasons as one row of cards, so a single Down passes them all.
   * Each card says what the library holds of it: all of it, "8 of 10", none,
   * requested (the request's chip) or not aired yet. The row keeps its place:
   * coming back up lands on the card left. `current` is the season whose
   * episodes show below; OK hands the card to `onPick`.
   */
  let { id = "title-seasons", entries, request, current, onPick, onMenu }: {
    id?: string;
    entries: readonly SeasonEntry<W>[];
    request?: RequestChip | null;
    current?: number | null;
    onPick: (entry: SeasonEntry<W>) => void;
    /** Holding OK on a season the library holds: its menu. */
    onMenu?: (entry: SeasonEntry<W>) => void;
  } = $props();

  const location = useLocation();
  const key = (entry: SeasonEntry<W>, index: number) => (entry.work ? `work:${entry.work.id}` : `season:${entry.number}:${index}`);
  // Start on the season whose episodes show: Up from them comes back to it.
  const start = untrack(() => Math.max(0, entries.findIndex((entry) => entry.number === current)));
  const roll = untrack(() => createRollout(location().key, `rail:${id}`, "Seasons",
    entries.slice(0, Math.ceil((PAGE_WIDTH - GUTTER) / (POSTER.width + RAIL_GAP))).map(key)));
  let focused = $state<number | null>(null);
  const RING = 6;
  const chipHeight = chip.compact.line + 2 * chip.compact.insetY;
  const lift = { scale: motion.spring };
  let held: SeasonEntry<W> | null = null;
  // webOS may never send OK up; a press that never repeats still picks the season.
  const [hold, release] = useHold({
    holdThreshold: 600,
    holdRequiresRepeat: typeof navigator !== "undefined" && /web[o0]s|netcast/i.test(navigator.userAgent),
    onEnter: () => { if (held) onPick(held); },
    onHold: () => { if (held?.work) onMenu?.(held); },
  });

  function art(entry: SeasonEntry<W>) {
    if (entry.work) return entry.work;
    return { kind: "SEASON", images: entry.posterUrl ? [{ kind: "PRIMARY", url: entry.posterUrl }] : [] };
  }

  function line(entry: SeasonEntry<W>) {
    switch (entry.state) {
      case "full": return [entry.year, "In your library"].filter(Boolean).join(" · ");
      case "partial": return `${entry.have} of ${entry.of} episodes`;
      case "unaired": return entry.year ? `Airs ${entry.year}` : "Not aired yet";
      default: return [entry.year, "Not in your library"].filter(Boolean).join(" · ");
    }
  }

  function announce(entry: SeasonEntry<W>) {
    return [entry.label, line(entry), entry.requested ? "Requested" : ""].filter(Boolean).join(", ");
  }
</script>

{#if entries.length}
  <View {id} width={PAGE_WIDTH} height={railHeight(false)} forwardFocus={0} announceContext="Seasons">
    <Row id={`${id}:items`} y={RAIL_HEADING} width={PAGE_WIDTH - GUTTER} height={POSTER.total} selected={start}
      gap={RAIL_GAP} scroll="auto" endOffset={GUTTER}>
      {#each entries as entry, index (key(entry, index))}
        {@const on = focused === index}
        {@const dim = entry.state === "missing" || entry.state === "unaired"}
        <view id={`${id}:slot:${key(entry, index)}`} width={POSTER.width} height={POSTER.total} forwardFocus={0}>
          <view width={POSTER.width} height={POSTER.total} forwardFocus={0} in:roll|global={key(entry, index)}>
            <View id={`${id}:${key(entry, index)}`} width={POSTER.width} height={POSTER.total} announce={announce(entry)}
              scale={on ? 1.07 : 1} zIndex={on ? 5 : 1} transition={richMotion() ? lift : undefined}
              onFocusChanged={(has) => { if (has) focused = index; else if (focused === index) focused = null; }}
              onEnter={(event, target, node) => {
                if (!onMenu || !entry.work) { if (!event?.repeat) onPick(entry); return true; }
                if (!event?.repeat) held = entry;
                return hold(event, target, node as ElementNode);
              }}
              onEnterRelease={(event, target, node) => !onMenu || !entry.work ? true : release(event, target, node as ElementNode)}>
              <view width={POSTER.width} height={POSTER.height} alpha={dim && !on ? 0.5 : 1} skipFocus>
                <Artwork work={art(entry) as never} width={POSTER.width} height={POSTER.height} />
              </view>
              {#if entry.requested && request}
                <StatusChip request={request} x={12} y={POSTER.height - 12 - chipHeight} solid maxWidth={POSTER.width - 24} />
              {:else if entry.state === "partial"}
                <Chip label={`${entry.have} of ${entry.of}`} icon="circle-half" solid x={12} y={POSTER.height - 12 - chipHeight} maxWidth={POSTER.width - 24} />
              {:else if entry.state === "missing"}
                <Chip label="Missing" icon="plus" solid x={12} y={POSTER.height - 12 - chipHeight} maxWidth={POSTER.width - 24} />
              {:else if entry.state === "unaired"}
                <Chip label="Not aired" icon="calendar-blank" solid x={12} y={POSTER.height - 12 - chipHeight} maxWidth={POSTER.width - 24} />
              {/if}
              <Text y={POSTER.height + 16} width={POSTER.width} contain="width" maxLines={1} fontSize={type.caption} fontWeight={weight.semibold}
                color={entry.number === current ? color.accent : on ? color.text : color.text2}>{entry.label}</Text>
              <Text y={POSTER.height + 50} width={POSTER.width} contain="width" maxLines={1} fontSize={22} color={color.text3}>{line(entry)}</Text>
              <View x={-RING} y={-RING} width={POSTER.width + 2 * RING} height={POSTER.height + 2 * RING} skipFocus
                color={color.clear} borderRadius={radius.m + RING} border={{ width: 4, color: ART_FOCUS }}
                alpha={on ? 1 : 0} transition={richMotion() ? { alpha: motion.fast } : undefined} />
            </View>
          </view>
        </view>
      {/each}
    </Row>
    <Text width={PAGE_WIDTH - GUTTER} height={56} lineHeight={56} contain="both" maxLines={1}
      fontSize={type.lead} fontWeight={weight.semibold} color={color.text}>Seasons</Text>
  </View>
{/if}
