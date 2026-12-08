<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script module lang="ts">
  /** How light a logo's marks are (`DiscoverImage.tone`); null when unmeasured. */
  export type Tone = "LIGHT" | "DARK" | "MIXED" | null;
  export interface Choice { value: string; name: string; image?: { url: string; tone?: Tone } | null }
</script>

<script lang="ts">
  import { untrack } from "svelte";
  import { Row, Text, View } from "svelte-tv-native";
  import { useLocation } from "svelte-tv-native/primitives/router";
  import { sized } from "$lib/images.js";
  import { createRollout } from "$lib/rollout.js";
  import { mediaUrl } from "$lib/tokens.js";
  import { ART_FOCUS } from "$components/Artwork.svelte";
  import { color, gradient, GUTTER, motion, PAGE_WIDTH, radius, RAIL_GAP, RAIL_HEADING, richMotion, toward, type, weight } from "$theme";

  /**
   * Ways into Discover: genres over a title's backdrop (`genre`), streaming
   * services by their app icon (`icon`), studios and networks by their logo
   * in its own colours on the tile its tone reads on (`logo`). Each opens a
   * grid of its titles.
   */
  let { title, id, choices, variant = "genre", onPick }: { title: string; id: string; choices: readonly Choice[]; variant?: "genre" | "icon" | "logo"; onPick: (choice: Choice) => void } = $props();
  const TILE = { width: 360, height: 202 };
  const RING = 6;
  const scrim = gradient([0x07080b10, 0x07080be6], toward.down);
  const location = useLocation();
  const roll = untrack(() => createRollout(location().key, `rail:${id}`, title, choices.slice(0, 6).map((choice) => choice.value)));
  let focused = $state<string | null>(null);
  const contain = { resizeMode: { type: "contain" } } as const;
  const cover = { resizeMode: { type: "cover" } } as const;
  const logos = $derived(variant !== "genre");
  // Light marks on the dark tile, dark and colourful ones on soft white, the rest on mid grey.
  const tile = (tone: Tone | undefined) => variant !== "logo" || tone === "LIGHT" ? { fill: color.surface3, ink: color.text } : tone === "DARK" ? { fill: color.logoLight, ink: color.logoInk } : { fill: color.logoMid, ink: color.logoInk };
</script>

{#if choices.length}
  <View {id} width={PAGE_WIDTH} height={RAIL_HEADING + TILE.height + 48} forwardFocus={0} announceContext={title}>
    <Row y={RAIL_HEADING} width={PAGE_WIDTH - GUTTER} height={TILE.height} gap={RAIL_GAP} scroll="auto" endOffset={GUTTER}>
      {#each choices as choice (choice.value)}
        {@const on = focused === choice.value}
        {@const url = choice.image?.url}
        {@const plate = tile(choice.image?.tone)}
        <view width={TILE.width} height={TILE.height} forwardFocus={0} in:roll|global={choice.value}>
          <View id={`${id}:${choice.value}`} width={TILE.width} height={TILE.height} announce={choice.name}
            scale={on ? 1.06 : 1} zIndex={on ? 5 : 1} transition={richMotion() ? { scale: motion.spring } : undefined}
            onFocusChanged={(has) => { if (has) focused = choice.value; else if (focused === choice.value) focused = null; }}
            onEnter={(event) => { if (!event?.repeat) onPick(choice); return true; }}>
            <view width={TILE.width} height={TILE.height} borderRadius={radius.m} color={logos ? plate.fill : color.surface2} clipping>
              {#if url && logos}
                <view x={48} y={40} width={TILE.width - 96} height={TILE.height - 80} src={sized(mediaUrl(url), TILE.width - 96)} textureOptions={contain} />
              {:else if url}
                <view width={TILE.width} height={TILE.height} src={sized(mediaUrl(url), TILE.width, TILE.height)} textureOptions={cover} alpha={0.85} />
                <view width={TILE.width} height={TILE.height} linearGradient={scrim} />
              {/if}
              {#if !logos || !url}
                <Text x={22} y={TILE.height - 64} width={TILE.width - 44} height={48} lineHeight={48} contain="both" maxLines={1}
                  fontSize={type.lead} fontWeight={weight.semibold} color={logos ? plate.ink : color.text}>{choice.name}</Text>
              {/if}
            </view>
            <View x={-RING} y={-RING} width={TILE.width + 2 * RING} height={TILE.height + 2 * RING}
              color={color.clear} borderRadius={radius.m + RING} border={{ width: 4, color: ART_FOCUS }}
              alpha={on ? 1 : 0} transition={richMotion() ? { alpha: motion.fast } : undefined} skipFocus />
          </View>
        </view>
      {/each}
    </Row>
    <Text width={PAGE_WIDTH - GUTTER} height={56} lineHeight={56} contain="both" maxLines={1}
      fontSize={type.lead} fontWeight={weight.semibold} color={color.text}>{title}</Text>
  </View>
{/if}
