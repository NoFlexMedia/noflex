<!-- SPDX-License-Identifier: AGPL-3.0-only -->

<script lang="ts">
  import { Row } from "sveltetv";
  import { SvelteSet } from "svelte/reactivity";
  import { useNavigate } from "sveltetv/primitives/router";
  import { sized } from "$lib/images.js";
  import { mediaUrl } from "$lib/tokens.js";
  import type { Work } from "$lib/types.js";
  import { ART_FOCUS } from "./Artwork.svelte";
  import { color, GUTTER, motion, PAGE_WIDTH, richMotion, type, weight } from "../theme.js";

  let { credits }: { credits: NonNullable<Work["credits"]> } = $props();
  const navigate = useNavigate();
  const FACE = 150;
  const CARD = 230;
  const CAST_HEIGHT = FACE + 90;
  const TINTS = [0x5a688cff, 0x7a5a8cff, 0x5a8c7aff, 0x8c7a5aff, 0x8c5a68ff, 0x5a7a8cff];
  const ROLES = ["Director", "Writer", "Producer", "Composer"];

  const crew = $derived(ROLES.map((role) => [role, credits.filter((credit) => credit.role === role).map((credit) => credit.name).join(", ")] as const).filter(([, names]) => names));
  const crewWidth = $derived((PAGE_WIDTH - GUTTER - 56 * (crew.length - 1)) / crew.length);
  let focused = $state<number | null>(null);
  const drawn = new SvelteSet<string>();
  const grow = { scale: motion.spring };

  const initials = (name: string) => name.split(/\s+/).filter(Boolean).slice(0, 2).map((part) => part.charAt(0)).join("").toUpperCase();
  const tint = (name: string) => TINTS[name.split("").reduce((sum, char) => sum + char.charCodeAt(0), 0) % TINTS.length];
</script>

{#snippet placeholder(name: string)}
  <text width={FACE} height={FACE} lineHeight={FACE} contain="both" textAlign="center" fontSize={type.title} fontWeight={weight.bold}>{initials(name)}</text>
{/snippet}

<view id="title-credits" width={PAGE_WIDTH} height={72 + (crew.length ? 90 : 0) + CAST_HEIGHT + 40} forwardFocus={crew.length ? 2 : 1}>
  <text height={56} lineHeight={56} fontSize={type.lead} fontWeight={weight.semibold}>Cast &amp; Crew</text>
  {#if crew.length}
    <view y={66} width={PAGE_WIDTH - GUTTER} height={70} display="flex" gap={56} skipFocus>
      {#each crew as [role, names] (role)}
        <view width={crewWidth} height={70}>
          <text fontSize={20} fontWeight={weight.semibold} letterSpacing={2} color={color.text3}>{role.toUpperCase()}</text>
          <text y={32} width={crewWidth} contain="width" maxLines={1} fontSize={type.caption}>{names}</text>
        </view>
      {/each}
    </view>
  {/if}
  <Row y={72 + (crew.length ? 90 : 0)} width={PAGE_WIDTH - GUTTER} height={CAST_HEIGHT} gap={12} scroll="auto">
    {#each credits.slice(0, 30) as person, index}
      <view title={person.name} width={CARD} height={CAST_HEIGHT} scale={focused === index ? 1.06 : 1} zIndex={focused === index ? 5 : 1}
        transition={richMotion() ? grow : undefined}
        onFocusChanged={(has: boolean) => { if (has) focused = index; else if (focused === index) focused = null; }}
        onEnter={() => { navigate(`/search?q=${encodeURIComponent(person.name)}`); return true; }}>
        <view x={(CARD - FACE) / 2} width={FACE} height={FACE} borderRadius={FACE / 2} color={tint(person.name)}>
          {#if person.photo?.url}
            {@const src = sized(mediaUrl(person.photo.url), FACE, FACE, "top")}
            <view {src} width={FACE} height={FACE} borderRadius={FACE / 2}
              onEvent={{ loaded: () => { drawn.add(src); }, failed: () => { drawn.delete(src); } }} />
            {#if !drawn.has(src)}{@render placeholder(person.name)}{/if}
          {:else}
            {@render placeholder(person.name)}
          {/if}
          {#if focused === index}
            <view width={FACE} height={FACE} borderRadius={FACE / 2} color={color.clear} border={{ width: 4, color: ART_FOCUS }} />
          {/if}
        </view>
        <text y={FACE + 14} width={CARD} contain="width" maxLines={1} textAlign="center" fontSize={type.caption} fontWeight={weight.semibold}
          color={focused === index ? color.text : color.text2}>{person.name}</text>
        {#if person.character || person.role}
          <text y={FACE + 48} width={CARD} contain="width" maxLines={1} textAlign="center" fontSize={22} color={color.text3}>{person.character ?? person.role}</text>
        {/if}
      </view>
    {/each}
  </Row>
</view>
