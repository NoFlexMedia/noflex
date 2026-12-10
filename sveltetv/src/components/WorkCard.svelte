<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script>
  import { getContext, onDestroy } from "svelte";
  import { Text, useHold, View } from "svelte-tv-native";
  import { useLocation } from "svelte-tv-native/primitives/router";
  import { titleCase } from "$format";
  import { pickImage } from "$lib/images.js";
  import { latest } from "$lib/indexing.svelte.js";
  import { music } from "$lib/music/engine.svelte.js";
  import { subtitleFor } from "$lib/playback.svelte.js";
  import { POSTER_FLIGHT } from "$lib/posterFlight.svelte.js";
  import { userDataOf } from "$lib/watch.svelte.js";
  import Artwork, { ART_FOCUS } from "./Artwork.svelte";
  import Icon from "./Icon.svelte";
  import EqGlyph from "./music/EqGlyph.svelte";
  import ScriptText from "./ScriptText.svelte";
  import { CATALOG_SCENE, FOCUSED_WORK } from "./catalogScene.js";
  import { color, COMPACT_POSTER, gradient, motion, POSTER, radius, richMotion, SQUARE, toward, type, weight, WIDE } from "$theme";

  /** @typedef {import('$lib/types.js').Work} Work */
  /** `match`: why search found it, in the accent under the card's line, as every client marks it.
   * `caption`: false leaves the title under a poster to a hero that describes the focused card.
   * `round`: an artist's portrait, a circle on a square card.
   * `note`: a fact ending the card's line, like "3 versions".
   * @type {{work: Work, onOpen: (work: Work) => void, onMenu?: (work: Work) => void, wide?: boolean, square?: boolean, round?: boolean, compact?: boolean, id?: string, autofocus?: boolean, match?: string, note?: string, caption?: boolean}} */
  let { work, onOpen, onMenu, wide = false, square = false, round = false, compact = false, id, autofocus = false, match, note, caption = true } = $props();
  let focused = $state(false);
  let pressed = $state(false);
  let node = $state.raw(/** @type {import('svelte-tv-native').ElementNode | undefined} */ (undefined));
  const flight = /** @type {import('$lib/posterFlight.svelte.js').PosterFlight | undefined} */ (getContext(POSTER_FLIGHT));
  const card = $derived(id ?? `work:${work.id}`);
  const size = $derived(wide ? WIDE : square || round ? SQUARE : compact ? COMPACT_POSTER : POSTER);
  const corner = $derived(round ? SQUARE.width / 2 : radius.m);
  const data = $derived(userDataOf(work));
  const progress = $derived(!data?.played && data?.positionMs && work.runtimeMs ? Math.max(0, Math.min(1, data.positionMs / work.runtimeMs)) : 0);
  const shown = $derived(latest(work));
  // The album or artist of what's playing wears the equalizer bars (DESIGN.md Music).
  const playingHere = $derived.by(() => {
    const track = music.current?.track;
    if (!track) return false;
    if (work.kind === 'ALBUM') return track.parentId === work.id;
    if (work.kind === 'ARTIST') return !!track.musicTrack?.artists?.some((credit) => credit.artist?.id === work.id);
    return false;
  });
  const episode = $derived(shown.kind === 'EPISODE');
  // Where a list asks for the series, an episode or a season leads with it.
  const series = $derived(episode || shown.kind === 'SEASON' ? shown.seriesTitle : null);
  const title = $derived(series ?? shown.title);
  // What shows where no font draws the title.
  const otherNames = $derived(episode || series ? [] : [shown.originalTitle, shown.sortTitle]);
  const subtitle = $derived([subtitleFor(shown),
    series && !/^episode \d+$/i.test(shown.title) ? shown.title : '',
    episode || series ? '' : shown.kind === 'AUDIO_BOOK' ? 'Audiobook' : shown.musicAlbum?.artistCredit ?? shown.musicTrack?.artistCredit ?? titleCase(shown.kind),
    note,
  ].filter(Boolean).join(' · '));
  const lift = { scale: motion.spring };
  const ringFade = { alpha: motion.fast };
  const RING = 6;
  const HOLD = 600;
  const INTENT = 500;
  const scrim = gradient([0x00000000, 0x000000d9], toward.down);
  const location = useLocation();
  const poster = $derived(flight && !wide && !episode && shown.kind !== 'PHOTO' && node
    ? { route: location().key, work: work.id, card, owner: node } : undefined);
  const scene = /** @type {import('./catalogScene.js').CatalogScene | undefined} */ (getContext(CATALOG_SCENE));
  const describe = /** @type {import('./catalogScene.js').FocusedWork | undefined} */ (getContext(FOCUSED_WORK));
  /** @type {ReturnType<typeof setTimeout> | undefined} */
  let preview;
  onDestroy(() => clearTimeout(preview));

  /** @param {boolean} has */
  function focusChanged(has) {
    focused = has;
    clearTimeout(preview);
    if (!has) { pressed = false; flight?.blur(node); return; }
    describe?.(shown);
    const { key, pathname } = location();
    if (!scene || pathname.startsWith('/works/') || pathname === '/search') return;
    // Don't replace the background for every card a held key passes.
    preview = setTimeout(() => scene.backdrop(key, pickImage(shown.images, 'backdrop')), INTENT);
  }

  function open() {
    pressed = false;
    if (!focused) return;
    if (poster && flight) flight.open(poster, node, () => onOpen(work));
    else onOpen(work);
  }
  function menu() { pressed = false; if (focused) onMenu?.(work); }

  // webOS may never send OK up; a press that never repeats still opens the title.
  const [hold, release] = useHold({
    holdThreshold: HOLD,
    holdRequiresRepeat: typeof navigator !== "undefined" && /web[o0]s|netcast/i.test(navigator.userAgent),
    onEnter: open,
    onHold: menu,
  });
</script>

<View id={card} bind:ref={node} width={size.width} height={caption || wide ? size.total : size.height} {autofocus}
  announce={[title, match, subtitle].filter(Boolean).join(', ')}
  scale={focused ? (pressed ? 1.02 : 1.07) : 1} zIndex={focused ? 5 : 1}
  transition={richMotion() ? lift : undefined}
  onFocusChanged={focusChanged}
  onEnter={(event, target, node) => {
    if (onMenu) { if (!event?.repeat) pressed = true; return hold(event, target, node); }
    if (!event?.repeat) open();
    return true;
  }}
  onEnterRelease={(event, target, node) => onMenu ? release(event, target, node) : true}
  onKeyPress={(event, key) => {
    if (!onMenu || (key !== 'Menu' && event.key !== 'ContextMenu')) return false;
    if (!event.repeat) menu();
    return true;
  }}>
  <!-- Focus lifts the card off the page: the shadow it casts fades in under it. The caster
       is the page's own colour, so art that's still loading (or a placeholder) doesn't go black. -->
  <View y={10} width={size.width} height={size.height - 10} borderRadius={corner} color={color.bg}
    shadow={{ color: 0x000000c0, x: 0, y: 22, blur: 48, spread: -4 }}
    alpha={focused ? 1 : 0} transition={richMotion() ? ringFade : undefined} skipFocus />
  <Artwork {work} {poster} kind={wide ? 'thumb' : 'poster'} width={size.width} height={size.height} rounded={corner} />
  {#if playingHere}
    <View x={size.width - 64} y={12} width={52} height={52} borderRadius={26} color={0x07080bc7} skipFocus>
      <!-- Still bars: moving ones would redraw the whole page each frame while music plays. -->
      <EqGlyph x={12} y={12} size={28} playing={false} />
    </View>
  {/if}
  {#if data?.played}
    <View x={12} y={12} width={40} height={40} borderRadius={20} color={color.accent}>
      <Icon name="check" size={24} x={8} y={8} color={color.accentInk} />
    </View>
  {:else if progress > 0}
    <View x={14} y={size.height - 20} width={size.width - 28} height={6} borderRadius={3} color={0xffffff38}>
      <View width={(size.width - 28) * progress} height={6} borderRadius={3} color={color.accent} />
    </View>
  {/if}
  {#if wide}
    <View y={size.height - 110} width={size.width} height={110}
      borderRadius={[0, 0, radius.m, radius.m]} linearGradient={scrim} />
    <ScriptText x={18} y={size.height - 88} width={size.width - 36} text={title} alternatives={otherNames}
      fontSize={type.caption} fontWeight={weight.semibold} color={color.text} marquee={focused} />
    <ScriptText x={18} y={size.height - 54} width={size.width - 36} text={subtitle} fontSize={22} color={color.text2} />
  {:else if caption}
    <ScriptText y={size.height + 16} width={size.width} text={title} alternatives={otherNames} fontSize={type.caption}
      fontWeight={weight.semibold} color={focused ? color.text : color.text2} marquee={focused} />
    <ScriptText y={size.height + 50} width={size.width} text={subtitle} fontSize={22} color={color.text3} />
    {#if match}
      <Text y={size.height + 82} width={size.width} contain="width" maxLines={1} fontSize={22} fontWeight={weight.semibold}
        color={color.accent}>{match}</Text>
    {/if}
  {/if}
  <View x={-RING} y={-RING} width={size.width + 2 * RING} height={size.height + 2 * RING}
    color={color.clear} borderRadius={corner + RING} border={{ width: 4, color: ART_FOCUS }}
    alpha={focused ? 1 : 0} transition={richMotion() ? ringFade : undefined} />
</View>
