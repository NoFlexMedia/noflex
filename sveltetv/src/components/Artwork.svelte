<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script module>
  import { pickImage, sized } from "$lib/images.js";

  export const ART_FOCUS = 0xa5dcffff;

  /** @typedef {Partial<Pick<import('$lib/types.js').Work, 'id' | 'kind' | 'images' | 'indexing'>>} ArtWork */
  /** @typedef {import('$lib/images.js').ArtKind} ArtKind */

  /** @param {ArtWork} work @param {ArtKind} kind @param {number} width @param {number} height */
  export function artworkSrc(work, kind, width, height) {
    const url = pickImage(work.images, kind);
    return url ? sized(url, width, kind === "logo" ? undefined : height) : undefined;
  }
</script>

<script>
  import { getContext } from "svelte";
  import { Text, View } from "sveltetv";
  import Icon from "$components/Icon.svelte";
  import { INDEXING_LABEL, latest, watchIndexing } from "$lib/indexing.svelte.js";
  import { POSTER_FLIGHT, uploadedPoster } from "$lib/posterFlight.svelte.js";
  import { color, duration, ease, radius, richMotion } from "$theme";

  /** @typedef {import('sveltetv').ElementNode} ElementNode */
  /** @typedef {import('$lib/posterFlight.svelte.js').PosterAddress & {owner?: ElementNode}} Poster */
  /** @typedef {import('$lib/posterFlight.svelte.js').PosterImage} PosterImage */
  /** @type {{work: ArtWork, kind?: ArtKind, width: number, height: number, rounded?: number, poster?: Poster}} */
  let { work, kind = "poster", width, height, rounded = radius.m, poster } = $props();
  const flight = /** @type {import('$lib/posterFlight.svelte.js').PosterFlight | undefined} */ (getContext(POSTER_FLIGHT));
  let node = $state.raw(/** @type {ElementNode | undefined} */ (undefined));
  const hidden = $derived(poster && flight?.hidden(node));
  const shown = $derived(latest(work));
  const art = $derived(poster && pickImage(shown.images, 'poster'));
  const src = $derived(artworkSrc(shown, kind, width, height));
  const held = $derived(poster && flight?.holds(poster, art));
  const defer = $derived(held && !poster?.card);
  let carried = $state.raw(/** @type {{route: string, work: string, image: PosterImage} | undefined} */ (undefined));
  const preview = $derived(carried && poster && !poster.card && carried.route === poster.route &&
    carried.work === poster.work && (!art || carried.image.art === art) ? carried.image : undefined);
  let image = $state.raw(/** @type {ElementNode | undefined} */ (undefined));
  let loaded = $state(/** @type {string | undefined} */ (undefined));
  let failed = $state(/** @type {string | undefined} */ (undefined));
  const fade = { alpha: { duration: duration.slow, easing: ease.out } };
  $effect(() => {
    if (!poster || !node || (poster.card && (!art || !src))) return;
    const { route, work, card } = poster;
    // Keep the title slot registered when metadata arrives mid-flight.
    return flight?.register({ ...poster, node, get art() { return art; }, get src() { return src; },
      carry: card ? undefined : (image) => { carried = { route, work, image }; },
      picture: () => {
        const texture = art && src && loaded === src && failed !== src && (image?.alpha ?? 0) >= 0.95 && uploadedPoster(src);
        return texture && art ? { art, texture } : preview;
      },
    });
  });
  $effect(() => {
    if (carried && !preview) carried = undefined;
    // A late response can disqualify a landing we already accepted.
    if (hidden && !held) flight?.cancel();
  });
  /** @type {Record<string, string>} */
  const icons = { SERIES: "television", SEASON: "television", EPISODE: "television", ALBUM: "music-notes", TRACK: "music-notes", ARTIST: "music-notes", AUDIO_BOOK: "book-open", PHOTO: "image" };
  const indexing = $derived(kind === "poster" || kind === "thumb" ? shown.indexing : null);
  $effect(() => { if (indexing && work.id) return watchIndexing(work.id); });
  const showPlaceholder = $derived(kind !== 'logo' && !preview && (!src || failed === src));
  const badgeWidth = $derived(Math.min(width - 24, 252));
  const badgeIcon = $derived(badgeWidth >= 248);
  const badgeTextX = $derived(badgeIcon ? 44 : 12);
  const iconSize = $derived(Math.min(72, width / 3, height / 3));
  const cover = /** @type {const} */ ({ resizeMode: { type: "cover" } });
  const contain = /** @type {const} */ ({ resizeMode: { type: "contain" } });
</script>

<View bind:ref={node} {width} {height}
  color={kind === 'logo' ? color.clear : color.surface2} borderRadius={rounded} alpha={hidden || defer ? 0.001 : 1} skipFocus>
  {#if !defer && showPlaceholder && !(indexing && kind === 'thumb')}
    <Icon name={indexing ? 'tag' : icons[shown.kind ?? ''] ?? 'film-strip'} size={iconSize}
      x={(width - iconSize) / 2} y={(height - iconSize) / 2 - (indexing ? 22 : 0)} color={color.text3} />
    {#if indexing}
      <Text y={(height + iconSize) / 2 - 8} {width} contain="width" maxLines={1} textAlign="center" fontSize={22} color={color.text2}>
        {INDEXING_LABEL[indexing]}
      </Text>
    {/if}
  {/if}
  {#if preview}
    <View texture={preview.texture} {width} {height} borderRadius={rounded} textureOptions={cover} />
  {/if}
  {#if !defer && src && failed !== src}
    {#key src}
      <View bind:ref={image} {src} {width} {height} borderRadius={rounded} textureOptions={kind === 'logo' ? contain : cover}
        alpha={loaded === src ? 1 : 0.001} transition={!held && richMotion() ? fade : undefined}
        onEvent={{ loaded: (node) => { loaded = node.src ?? undefined; if (!richMotion()) carried = undefined; },
          failed: (node) => { failed = node.src ?? undefined; } }}
        onAnimation={{ stopped: (prop, value) => { if (prop === 'alpha' && value === 1) carried = undefined; } }} />
    {/key}
  {/if}
  {#if indexing && (kind === 'thumb' || !showPlaceholder)}
    <View x={12} y={12} width={badgeWidth} height={44} borderRadius={22} color={0x000000b8}>
      {#if badgeIcon}<Icon name="tag" size={26} x={10} y={9} color={color.text2} />{/if}
      <Text x={badgeTextX} width={badgeWidth - badgeTextX - 12} height={44} lineHeight={44} contain="both" maxLines={1} fontSize={22} color={color.text}>
        {INDEXING_LABEL[indexing]}
      </Text>
    </View>
  {/if}
</View>
