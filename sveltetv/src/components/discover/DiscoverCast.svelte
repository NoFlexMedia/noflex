<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script lang="ts">
  import { Row } from "svelte-tv-native";
  import { useNavigate } from "svelte-tv-native/primitives/router";
  import { personPath } from "$lib/externalIds.js";
  import type { DiscoverTitle } from "$lib/types.js";
  import { ART_FOCUS } from "$components/Artwork.svelte";
  import PersonPhoto from "$components/PersonPhoto.svelte";
  import ScriptText from "$components/ScriptText.svelte";
  import { color, GUTTER, motion, PAGE_WIDTH, richMotion, type, weight } from "$theme";

  /** A provider's cast, each opening their filmography. */
  let { cast }: { cast: DiscoverTitle["cast"] } = $props();
  const navigate = useNavigate();
  const FACE = 150;
  const CARD = 230;
  const HEIGHT = FACE + 90;
  let focused = $state<number | null>(null);
</script>

<view id="discover-cast" width={PAGE_WIDTH} height={72 + HEIGHT + 40} forwardFocus={1}>
  <text height={56} lineHeight={56} fontSize={type.lead} fontWeight={weight.semibold}>Cast</text>
  <Row y={72} width={PAGE_WIDTH - GUTTER} height={HEIGHT} gap={12} scroll="auto">
    {#each cast.slice(0, 30) as person, index (index)}
      {@const path = personPath(person)}
      <view width={CARD} height={HEIGHT} scale={focused === index ? 1.06 : 1} zIndex={focused === index ? 5 : 1}
        transition={richMotion() ? { scale: motion.spring } : undefined}
        onFocusChanged={(has: boolean) => { if (has) focused = index; else if (focused === index) focused = null; }}
        onEnter={() => { if (path) navigate(path); return true; }}>
        <view x={(CARD - FACE) / 2} width={FACE} height={FACE}>
          <PersonPhoto name={person.name} url={person.photoUrl} width={FACE} height={FACE} rounded={FACE / 2} />
          {#if focused === index}
            <view width={FACE} height={FACE} borderRadius={FACE / 2} color={color.clear} border={{ width: 4, color: ART_FOCUS }} />
          {/if}
        </view>
        <ScriptText y={FACE + 14} width={CARD} textAlign="center" fontSize={type.caption} fontWeight={weight.semibold}
          color={focused === index ? color.text : color.text2} text={person.name} />
        {#if person.role}
          <text y={FACE + 48} width={CARD} contain="width" maxLines={1} textAlign="center" fontSize={22} color={color.text3}>{person.role}</text>
        {/if}
      </view>
    {/each}
  </Row>
</view>
