<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script lang="ts">
  import { getContext } from "svelte";
  import { Column, Row } from "svelte-tv-native";
  import { useLocation, useNavigate } from "svelte-tv-native/primitives/router";
  import { editionGroups, releaseSections } from "$music/browse";
  import { MUSIC_ARTIST_ALBUMS, MUSIC_ARTIST_PAGE } from "$lib/graphql/documents.js";
  import { createQuery } from "$lib/graphql.svelte.js";
  import { pickImage, sized } from "$lib/images.js";
  import { radioFrom, shuffle } from "$lib/music/actions.js";
  import { music, playMusic } from "$lib/music/engine.svelte.js";
  import type { Work } from "$lib/types.js";
  import { openWorkMenu } from "$lib/workMenu.svelte.js";
  import Button from "$components/Button.svelte";
  import Icon from "$components/Icon.svelte";
  import ScriptText from "$components/ScriptText.svelte";
  import WorkRail from "$components/WorkRail.svelte";
  import { CATALOG_SCENE, type CatalogScene } from "$components/catalogScene.js";
  import { color, PAGE_WIDTH, PAGE_X, SCREEN, type, weight } from "$theme";
  import AboutText, { aboutHeight } from "./AboutText.svelte";
  import TrackRow from "./TrackRow.svelte";

  /**
   * An artist's page (DESIGN.md Music): a circular portrait over the ambient,
   * Play and Radio, their story when it's known, then Top tracks (five,
   * expandable), albums grouped by type (a release's editions once), Appears
   * on, and Similar artists.
   */
  let { work }: { work: Work } = $props();
  const navigate = useNavigate();
  const location = useLocation();
  const scene = getContext<CatalogScene | undefined>(CATALOG_SCENE);
  const PORTRAIT = 320;
  const HEAD = 520;
  const LIST_WIDTH = Math.min(1400, PAGE_WIDTH - 64);

  const page = createQuery(MUSIC_ARTIST_PAGE, () => ({ id: work.id }));
  const albums = createQuery(MUSIC_ARTIST_ALBUMS, () => ({ id: work.id }));
  const detail = $derived(page.data()?.work?.id === work.id ? page.data()?.work : undefined);
  const top = $derived((detail?.topTracks ?? []) as unknown as Work[]);
  // A release's editions show once, the earliest standing for them.
  const groups = $derived(editionGroups(albums.data()?.works.nodes ?? []));
  const versions = $derived(new Map(groups.map((group) => [group.album.id, group.versions.length])));
  const sections = $derived(releaseSections(groups.map((group) => group.album) as unknown as Work[]));
  const versionsOf = (album: Work) => { const count = versions.get(album.id) ?? 1; return count > 1 ? `${count} versions` : undefined; };
  const releases = $derived(sections.reduce((sum, section) => sum + section.albums.length, 0));
  let expanded = $state(false);
  const shown = $derived(expanded ? top : top.slice(0, 5));
  const portrait = $derived(pickImage(work.images, "poster"));
  const busy = $derived(music.preparing === work.id);
  const open = (target: Work) => navigate(`/works/${target.id}`);
  const bio = $derived(detail?.overview?.trim() ?? "");

  $effect(() => {
    const route = location();
    if (route.pathname === `/works/${work.id}`) scene?.backdrop(route.key, pickImage(work.images, "backdrop") ?? portrait);
  });
</script>

<view x={PAGE_X} width={PAGE_WIDTH} height={SCREEN.height} forwardFocus={0}>
  <Column id="artist-content" width={PAGE_WIDTH} height={SCREEN.height} scroll="always" gap={24}>
    <view width={PAGE_WIDTH} height={HEAD + 40} forwardFocus={0}>
      <view y={140} width={PORTRAIT} height={PORTRAIT} borderRadius={PORTRAIT / 2} color={color.surface2} skipFocus>
        {#if portrait}
          <view width={PORTRAIT} height={PORTRAIT} borderRadius={PORTRAIT / 2} src={sized(portrait, PORTRAIT, PORTRAIT, "top")} />
        {:else}
          <Icon name="user" size={120} x={(PORTRAIT - 120) / 2} y={(PORTRAIT - 120) / 2} color={color.text3} />
        {/if}
      </view>
      <text x={PORTRAIT + 64} y={190} fontSize={22} fontWeight={weight.semibold} letterSpacing={3} color={color.text3}>ARTIST</text>
      <ScriptText x={PORTRAIT + 64} y={226} width={PAGE_WIDTH - PORTRAIT - 128} text={work.title} alternatives={[work.originalTitle, work.sortTitle]}
        lineHeight={100} fontSize={type.display} fontWeight={weight.bold} />
      {#if releases}
        <text x={PORTRAIT + 64} y={340} fontSize={type.caption} color={color.text2}>{`${releases} ${releases === 1 ? "release" : "releases"}`}</text>
      {/if}
      <Row x={PORTRAIT + 56} y={400} width={PAGE_WIDTH - PORTRAIT - 120} height={76} gap={14} scroll="none">
        <Button id="artist-play" label={busy ? "Starting…" : "Play"} icon="play" primary height={76} autofocus
          onPress={() => void playMusic({ artist: work.id }, { key: work.id })} />
        <Button id="artist-shuffle" label="Shuffle" icon="shuffle" height={76} onPress={() => void shuffle(work)} />
        <Button id="artist-radio" label="Radio" icon="broadcast" height={76} onPress={() => void radioFrom(work)} />
        <Button id="artist-more" label="More" icon="dots-three" iconOnly height={76} onPress={() => openWorkMenu(work)} />
      </Row>
    </view>
    {#if bio}
      <view width={PAGE_WIDTH} height={aboutHeight(bio, "", 3)} forwardFocus={0}>
        <view x={-24} width={LIST_WIDTH} height={aboutHeight(bio, "", 3)} forwardFocus={0}>
          <AboutText id="artist-about" text={bio} source={detail?.overviewSource} title={`About ${work.title}`} width={LIST_WIDTH} lines={3} />
        </view>
      </view>
    {/if}
    {#if top.length}
      <view width={PAGE_WIDTH} height={72 + shown.length * 104 + (top.length > 5 ? 84 : 0)} forwardFocus={0}>
        <text height={56} lineHeight={56} fontSize={type.lead} fontWeight={weight.semibold}>Top tracks</text>
        <Column id="artist-top" y={72} width={LIST_WIDTH} height={shown.length * 104 + (top.length > 5 ? 84 : 0)} gap={8} scroll="none">
          {#each shown as track, index (track.id)}
            <TrackRow id={`artist-top-${track.id}`} {track} width={LIST_WIDTH} number={index + 1}
              current={music.current?.track?.id === track.id} playing={music.playing}
              onPlay={() => void playMusic({ works: top.map((each) => each.id) }, { startWorkId: track.id, key: track.id })}
              onMenu={() => openWorkMenu(track)} />
          {/each}
          {#if top.length > 5}
            <view width={LIST_WIDTH} height={76} forwardFocus={0}>
              <view y={12} width={300} height={64} forwardFocus={0}>
                <Button id="artist-top-more" label={expanded ? "Show fewer" : "Show all"} icon={expanded ? "caret-up" : "caret-down"} quiet
                  onPress={() => { expanded = !expanded; }} />
              </view>
            </view>
          {/if}
        </Column>
      </view>
    {/if}
    {#each sections as section (section.key)}
      <WorkRail id={`artist-${section.key}`} title={section.title} works={section.albums} square noteFor={versionsOf} onOpen={open} onMenu={openWorkMenu} />
    {/each}
    {#if detail?.appearsOn.length}
      <WorkRail id="artist-appears" title="Appears on" works={detail.appearsOn as unknown as Work[]} square onOpen={open} onMenu={openWorkMenu} />
    {/if}
    {#if detail?.similar.length}
      <WorkRail id="artist-similar" title="Similar artists" works={detail.similar as unknown as Work[]} round onOpen={open} onMenu={openWorkMenu} />
    {/if}
    <view width={PAGE_WIDTH} height={200} skipFocus />
  </Column>
</view>
