<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script lang="ts">
  import { onDestroy } from "svelte";
  import { Column, Row, View, type ElementNode } from "svelte-tv-native";
  import { FocusScope } from "svelte-tv-native/primitives";
  import { MUSIC_RADIO_CHOICES, MUSIC_SEED_SEARCH } from "$lib/graphql/documents.js";
  import { createQuery, request } from "$lib/graphql.svelte.js";
  import { mixNarrowings, mixValue, radioChoicesFromFacets, type MixNarrowing } from "$music/browse";
  import { pickImage, sized } from "$lib/images.js";
  import { coverOf, music, readAlbumCovers } from "$lib/music/engine.svelte.js";
  import { addToMix, clearMix, dropPreview, MAX_SEEDS, mix, playMix, previewCurrent, previewMix, removeSeed, type Seed } from "$lib/music/mix.svelte.js";
  import Button from "$components/Button.svelte";
  import Chip from "$components/Chip.svelte";
  import Icon from "$components/Icon.svelte";
  import Keyboard, { KEYBOARD_HEIGHT, KEYBOARD_WIDTH } from "$components/keyboard/Keyboard.svelte";
  import TextField from "$components/keyboard/TextField.svelte";
  import VoiceButton, { VOICE_SIZE } from "$components/keyboard/VoiceButton.svelte";
  import ScriptText from "$components/ScriptText.svelte";
  import Sheet from "$components/Sheet.svelte";
  import Spinner from "$components/Spinner.svelte";
  import { chip, color, GUTTER, motion, radius, richMotion, SCREEN, type, weight } from "$theme";
  import TrackRow, { ROW_HEIGHT } from "./TrackRow.svelte";

  /**
   * The mix builder (DESIGN.md Music), ten feet away: the keyboard and its
   * microphone on the left search artists, albums and tracks; OK on a result
   * picks it as a seed, a chip with its art, and OK on a chip removes it.
   * Preview makes the station and lists its first tracks, Play plays exactly
   * that. Keep it to holds the blend to one mood, genre, style or decade
   * the library's tracks carry, picked kind first, then value. Back closes
   * it; the seeds stay, and an unplayed preview goes.
   */
  const LEFT = GUTTER + 48;
  const RIGHT = LEFT + KEYBOARD_WIDTH + 80;
  const RIGHT_WIDTH = SCREEN.width - RIGHT - GUTTER;
  const FIELD_Y = 236;
  const FIELD = KEYBOARD_WIDTH - VOICE_SIZE - 16;
  const CHIP_ROW = chip.regular.line + 2 * chip.regular.insetY;
  const LIST_Y = 420;
  const LIST_HEIGHT = SCREEN.height - LIST_Y - 56;
  const KIND: Record<string, string> = { ARTIST: "Artist", ALBUM: "Album", TRACK: "Track" };

  type Found = Seed & { musicTrack?: { artistCredit?: string | null } | null; musicAlbum?: { artistCredit?: string | null } | null };
  let text = $state("");
  let caret = $state<number>();
  let results = $state.raw<Found[]>([]);
  let searching = $state(false);
  let hearing = $state(false);
  let playing = $state(false);
  let keyboard = $state.raw<Keyboard>();
  let mic: ElementNode | undefined;
  let right: ElementNode | undefined;
  let typing = $state(true);

  $effect(() => {
    const query = text.trim();
    if (query.length < 2) { results = []; searching = false; return; }
    let current = true;
    const timer = setTimeout(async () => {
      searching = true;
      try {
        const data = await request(MUSIC_SEED_SEARCH, { text: query });
        if (!current) return;
        const found = data.search.edges.flatMap((edge) => (edge.node.work ? [edge.node.work as unknown as Found] : []));
        readAlbumCovers(found);
        results = found;
      } catch {
        if (current) results = [];
      } finally {
        if (current) searching = false;
      }
    }, 300);
    return () => { current = false; clearTimeout(timer); };
  });

  // What a mix can keep to: the moods, genres, styles and decades the library's tracks carry.
  const choices = createQuery(MUSIC_RADIO_CHOICES, () => ({}) as never);
  const narrowings = $derived(mixNarrowings(radioChoicesFromFacets(choices.data()?.workFacets ?? [])));
  /** The Keep it to sheet: its kinds, then one kind's values. */
  let keeping = $state<"kinds" | MixNarrowing["facet"] | null>(null);
  const keepChoices = $derived(keeping === "kinds"
    ? [{ value: "", label: "Anything", hint: "Whatever sounds like the picks" }, ...narrowings.map((group) => ({ value: group.facet, label: group.title, more: true }))]
    : (narrowings.find((group) => group.facet === keeping)?.items ?? []).map((item) => ({ value: mixValue(item)!, label: item.label })));
  function keep(value: string) {
    if (keeping === "kinds" && value) { keeping = value as MixNarrowing["facet"]; return; }
    mix.narrow = narrowings.flatMap((group) => group.items).find((item) => mixValue(item) === value) ?? null;
    keeping = null;
  }

  const picked = $derived(new Set(mix.seeds.map((seed) => seed.id)));
  const full = $derived(mix.seeds.length >= MAX_SEEDS);
  const current = $derived(previewCurrent());
  // A preview of other seeds is stale: it goes as soon as they change.
  $effect(() => { if (mix.preview && !current) void dropPreview(); });
  const showing = $derived(text.trim().length >= 2 ? "results" : current ? "preview" : "none");

  const artOf = (work: Seed) => pickImage(work.images as never, "poster") ?? (work.parentId ? music.covers[work.parentId] ?? null : null);
  const lineOf = (work: Found) => [KIND[work.kind], work.musicTrack?.artistCredit ?? work.musicAlbum?.artistCredit ?? work.line].filter(Boolean).join(" · ");

  function toggle(work: Found) {
    if (picked.has(work.id)) removeSeed(work.id);
    else addToMix(work, false);
  }

  async function play() {
    if (playing) return;
    playing = true;
    try { if (await playMix()) mix.open = false; } finally { playing = false; }
  }

  function close() {
    mix.open = false;
  }
  // A preview nobody played isn't kept.
  onDestroy(() => { void dropPreview(); });

  function focusRight(): boolean {
    if (!right) return false;
    right.setFocus();
    return true;
  }
  let chipFocus = $state<string | null>(null);
  let resultFocus = $state<string | null>(null);
</script>

<FocusScope width={SCREEN.width} height={SCREEN.height} zIndex={118} onDismiss={close}
  onCaptureKey={(event) => (typing ? keyboard?.captureKey(event) : undefined)}
>
  <view width={SCREEN.width} height={SCREEN.height} color={color.bg} skipFocus />
  <text x={LEFT} y={72} fontSize={type.heading} fontWeight={weight.bold} skipFocus>Mix builder</text>
  <text x={LEFT} y={148} width={SCREEN.width - 2 * LEFT} contain="width" maxLines={1} fontSize={type.caption} color={color.text2} skipFocus>
    Pick artists, albums and tracks. The mix blends them with what sounds like them, and keeps going.
  </text>

  <!-- Searching for seeds: the field, its microphone, the keyboard. -->
  <View x={LEFT} y={FIELD_Y} width={KEYBOARD_WIDTH} height={SCREEN.height - FIELD_Y} forwardFocus={1}
    onFocusChanged={(has) => { if (has) typing = true; }} onRight={focusRight}>
    <TextField width={FIELD} height={88} icon="magnifying-glass" fontSize={type.body} value={text} {caret} active={typing}
      placeholder={hearing ? "Listening…" : full ? `A mix takes up to ${MAX_SEEDS}` : "Find an artist, album or track"} />
    <view x={FIELD + 16} y={6} width={VOICE_SIZE} height={VOICE_SIZE} forwardFocus={0}
      onDown={() => { keyboard?.focus(); return true; }}>
      <VoiceButton id="mix-voice" ref={(node) => { mic = node; }} value={text} prompt="Find an artist, album or track" active={typing}
        onListening={(on) => { hearing = on; }} onText={(next) => { text = next; }} />
    </view>
    <view y={120} width={KEYBOARD_WIDTH} height={KEYBOARD_HEIGHT} forwardFocus={0}
      onUp={() => { if (!mic) return false; mic.setFocus(); return true; }}>
      <Keyboard bind:this={keyboard} id="mix-keys" autofocus value={text}
        onChange={(next) => { text = next; }} onCaret={(index) => { caret = index; }} />
    </view>
  </View>

  <!-- What's picked, what to do with it, and what was found or previewed. -->
  <View x={RIGHT} y={FIELD_Y} width={RIGHT_WIDTH} height={SCREEN.height - FIELD_Y} forwardFocus={0}
    ref={(node) => { right = node; }} onFocusChanged={(has) => { if (has) typing = false; }}
    onLeft={() => { keyboard?.focus(true); return true; }}>
    <Column width={RIGHT_WIDTH} height={SCREEN.height - FIELD_Y} gap={28} scroll="none"
      selected={showing === "results" && results.length ? 2 : mix.seeds.length ? 0 : 1}>
      <View width={RIGHT_WIDTH} height={CHIP_ROW + 44} forwardFocus={0} skipFocus={!mix.seeds.length}>
        {#if mix.seeds.length}
          <Row y={44} width={RIGHT_WIDTH} height={CHIP_ROW} gap={12} scroll="auto">
            {#each mix.seeds as seed (seed.id)}
              <view id={`mix-seed-${seed.id}`} display="flex" flexDirection="row" height={CHIP_ROW} announce={`Remove ${seed.title}`}
                onFocusChanged={(has: boolean) => { if (has) chipFocus = seed.id; else if (chipFocus === seed.id) chipFocus = null; }}
                onEnter={(event: KeyboardEvent) => { if (!event?.repeat) removeSeed(seed.id); return true; }}>
                <Chip label={seed.title} fullLabel={`${seed.title}${seed.line ? `, ${seed.line}` : ""}`} size="regular" maxWidth={420}
                  art={artOf(seed)} round={seed.kind === "ARTIST"} icon="intersect-three" removable focused={chipFocus === seed.id} />
              </view>
            {/each}
          </Row>
        {/if}
        <text width={RIGHT_WIDTH} height={36} lineHeight={36} fontSize={type.caption} fontWeight={weight.semibold} color={color.text3} skipFocus>
          {mix.seeds.length ? `In this mix · ${mix.seeds.length} of ${MAX_SEEDS}` : "Nothing picked yet: search, or choose Add to mix from any album, artist or track’s menu."}
        </text>
      </View>
      <Row width={RIGHT_WIDTH} height={64} gap={16} scroll="none">
        <Button id="mix-play" label={playing ? "Starting…" : "Play mix"} icon="play" primary disabled={!mix.seeds.length || playing} onPress={() => void play()} />
        <Button id="mix-preview" label={mix.previewing ? "Making the preview…" : "Preview"} icon="eye" disabled={!mix.seeds.length || mix.previewing || current}
          onPress={() => void previewMix()} />
        {#if narrowings.length}
          <Button id="mix-keep" label={mix.narrow ? `Keep to ${mix.narrow.label}` : "Keep it to…"} icon="funnel-simple" quiet onPress={() => { keeping = "kinds"; }} />
        {/if}
        <Button id="mix-clear" label="Clear" quiet disabled={!mix.seeds.length && !mix.narrow} onPress={clearMix} />
      </Row>
      <View width={RIGHT_WIDTH} height={LIST_HEIGHT - 100} clipping forwardFocus={0} skipFocus={showing === "none" || (showing === "results" && !results.length)}>
        {#if showing === "results"}
          {#if results.length}
            <Column width={RIGHT_WIDTH} height={LIST_HEIGHT - 100} gap={8} scroll="auto">
              {#each results as work (work.id)}
                {@const on = picked.has(work.id)}
                {@const focused = resultFocus === work.id}
                {@const art = artOf(work)}
                <View width={RIGHT_WIDTH} height={ROW_HEIGHT} borderRadius={radius.m} color={focused ? color.light : color.clear}
                  alpha={!on && full && !focused ? 0.45 : 1} transition={richMotion() ? { color: motion.fast } : undefined}
                  announce={`${on ? "Remove" : "Add"} ${work.title}, ${lineOf(work)}`}
                  onFocusChanged={(has) => { if (has) resultFocus = work.id; else if (resultFocus === work.id) resultFocus = null; }}
                  onEnter={(event) => { if (!event?.repeat) toggle(work); return true; }}>
                  <view x={16} y={12} width={72} height={72} borderRadius={work.kind === "ARTIST" ? 36 : radius.xs} color={color.surface2} skipFocus>
                    {#if art}<view width={72} height={72} borderRadius={work.kind === "ARTIST" ? 36 : radius.xs} src={sized(art, 72, 72)} />
                    {:else}<Icon name={work.kind === "ARTIST" ? "user" : work.kind === "ALBUM" ? "disc" : "music-notes"} size={32} x={20} y={20} color={color.text3} />{/if}
                  </view>
                  <ScriptText x={112} y={14} width={RIGHT_WIDTH - 220} text={work.title} fontSize={type.caption} fontWeight={weight.semibold}
                    color={focused ? color.lightInk : color.text} marquee={focused} />
                  <text x={112} y={52} width={RIGHT_WIDTH - 220} contain="width" maxLines={1} fontSize={22} color={focused ? 0x0b0c0fb3 : color.text2}>{lineOf(work)}</text>
                  <view x={RIGHT_WIDTH - 76} y={26} width={44} height={44} borderRadius={22} color={on ? color.accent : focused ? 0x0b0c0f1a : color.surface2}
                    scale={on ? 1.06 : 1} transition={richMotion() ? { scale: motion.spring, color: motion.fast } : undefined} skipFocus>
                    <Icon name={on ? "check" : "plus"} size={24} x={10} y={10} color={on ? color.accentInk : focused ? color.lightInk : color.text2} />
                  </view>
                </View>
              {/each}
            </Column>
          {:else if searching}
            <Spinner x={0} y={8} size={40} />
          {:else}
            <text y={8} fontSize={type.caption} color={color.text3}>No artists, albums or tracks by that name.</text>
          {/if}
        {:else if showing === "preview" && mix.preview}
          {#if mix.preview.tracks.length}
            <view y={52} width={RIGHT_WIDTH} height={LIST_HEIGHT - 152} forwardFocus={0}>
              <Column width={RIGHT_WIDTH} height={LIST_HEIGHT - 152} gap={8} scroll="auto">
                {#each mix.preview.tracks as track (track.id)}
                  <TrackRow {track} width={RIGHT_WIDTH} art={coverOf(track)} onPlay={() => void play()} />
                {/each}
              </Column>
            </view>
          {:else}
            <text y={52} fontSize={type.caption} color={color.text3}>Nothing sounds like this yet. Sonic analysis may still be running.</text>
          {/if}
          <!-- After the list, so the wrapper's focus goes to the rows. -->
          <text width={RIGHT_WIDTH} height={36} lineHeight={36} fontSize={type.caption} fontWeight={weight.semibold} color={color.text3} skipFocus>
            {`Preview · ${mix.preview.title}`}
          </text>
        {/if}
      </View>
    </Column>
  </View>
</FocusScope>

{#if keeping}
  <Sheet title={keeping === "kinds" ? "Keep the mix to" : narrowings.find((group) => group.facet === keeping)?.title ?? ""}
    subtitle={keeping === "kinds" ? "One mood, genre, style or decade" : undefined} page={keeping}
    value={keeping === "kinds" ? mix.narrow?.facet ?? "" : mixValue(mix.narrow) ?? ""} choices={keepChoices}
    onPick={keep} onDismiss={() => { keeping = keeping === "kinds" ? null : "kinds"; }} />
{/if}
