<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script>
  import { untrack } from "svelte";
  import { Row, Text, View } from "svelte-tv-native";
  import Button from "$components/Button.svelte";
  import WorkCard from "$components/WorkCard.svelte";
  import { useLocation } from "svelte-tv-native/primitives/router";
  import { createRollout } from "$lib/rollout.js";
  import { color, GUTTER, PAGE_WIDTH, POSTER, RAIL_GAP, RAIL_HEADING, railHeight, SQUARE, type, weight, WIDE } from "$theme";

  /** @typedef {import('$lib/types.js').Work} Work */
  /** @type {{title: string, works: readonly Work[], onOpen: (work: Work) => void, onMenu?: (work: Work) => void, wide?: boolean, square?: boolean, id?: string, onMore?: () => void}} */
  let { title, works, onOpen, onMenu, wide = false, square = false, id, onMore } = $props();
  const railId = $derived(id ?? `rail:${title}`);
  const size = $derived(wide ? WIDE : square ? SQUARE : POSTER);
  const location = useLocation();
  const roll = untrack(() => createRollout(location().key, `rail:${railId}`, title,
    works.slice(0, Math.ceil((PAGE_WIDTH - GUTTER) / (size.width + RAIL_GAP))).map((work) => work.id)));
</script>

{#if works.length || onMore}
  <View id={railId} width={PAGE_WIDTH} height={railHeight(square ? "square" : wide)} forwardFocus={0} announceContext={title}>
    <Row id={`${railId}:items`} y={RAIL_HEADING} width={PAGE_WIDTH - GUTTER} height={size.total}
      gap={RAIL_GAP} scroll="auto" endOffset={GUTTER}>
      {#each works as work (work.id)}
        <view id={`${railId}:slot:${work.id}`} width={size.width} height={size.total} forwardFocus={0}>
          <view width={size.width} height={size.total} forwardFocus={0}
            in:roll|global={work.id}>
            <WorkCard id={`${railId}:${work.id}`} {work} {wide} {square} {onOpen} {onMenu} />
          </view>
        </view>
      {/each}
      {#if onMore}
        <View id={`${railId}:more`} width={224} height={size.total} forwardFocus={0}>
          <View y={(size.height - 64) / 2} width={224} height={64} forwardFocus={0}>
            <Button id={`${railId}:more-action`} label="See all" icon="caret-right" width={224} onPress={() => onMore?.()} />
          </View>
        </View>
      {/if}
    </Row>
    <Text width={PAGE_WIDTH - GUTTER} height={56} lineHeight={56} contain="both" maxLines={1}
      fontSize={type.lead} fontWeight={weight.semibold} color={color.text}>{title}</Text>
  </View>
{/if}
