<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script lang="ts">
  import { onDestroy, untrack } from "svelte";
  import { isElementNode, View } from "svelte-tv-native";
  import { FocusScope, Row } from "svelte-tv-native/primitives";
  import { timecode } from "$format";
  import { countdownLabel } from "$listening";
  import { MUSIC_SLEEP_MINUTES, sleepChoiceLabel } from "$music/sleep";
  import { CachePolicy } from "houdini/runtime";
  import type { ResultOf } from "$lib/graphql/document.js";
  import { MUSIC_CONNECT_DEVICES, TRACK_LYRICS } from "$lib/graphql/documents.js";
  import { request } from "$lib/graphql.svelte.js";
  import { setHidden, similarTracks } from "$lib/music/actions.js";
  import { saveQueueAsPlaylist } from "$lib/music/playlists.js";
  import { thisDeviceId } from "$lib/session.svelte.js";
  import { askText } from "$lib/textPrompt.svelte.js";
  import { toast } from "$lib/ui.svelte.js";
  import { showActions } from "$lib/actionSheet.svelte.js";
  import { host } from "$lib/host.js";
  import { sized } from "$lib/images.js";
  import { albumTitleOf, coverOf, cycleRepeat, music, next, previous, seek, sendQueueTo, setAutoplay, setDj, setShuffle, setSleep, stopMusic, toggle } from "$lib/music/engine.svelte.js";
  import { GUEST_DJS } from "$lib/music/types.js";
  import { setFavorite } from "$lib/actions.svelte.js";
  import { userDataOf } from "$lib/watch.svelte.js";
  import { openWorkMenu } from "$lib/workMenu.svelte.js";
  import Icon from "$components/Icon.svelte";
  import ScriptText from "$components/ScriptText.svelte";
  import TransportButton, { TRANSPORT_HEIGHT } from "$components/player/TransportButton.svelte";
  import { color, duration, ease, radius, richMotion, SCREEN, type, weight } from "$theme";
  import LyricsPane from "./LyricsPane.svelte";
  import Crossfade from "./Crossfade.svelte";
  import QueuePane from "./QueuePane.svelte";
  import WaveformBar, { WAVE_HEIGHT } from "./WaveformBar.svelte";
  import { nowPlayingLayout } from "./nowPlayingLayout";

  /**
   * Now playing, ten feet away (DESIGN.md Music): the art large over its
   * blurred copy, title, artist and album, the progress with elapsed and
   * remaining time, and shuffle, previous, play, next and repeat, play the
   * largest. Lyrics and the queue open in a pane beside the art. Autoplay,
   * the guest DJ and the sleep timer sit with them (what's left of a timer
   * beside the status), and the output line says what's really playing. More
   * holds the track's menu, Don't play this, similar tracks, keeping the queue
   * as a playlist and sending it to another device.
   *
   * Left alone while playing, the controls fade; after a minute the art and
   * words dim and drift slowly about the screen, so nothing stays lit in one
   * place on a panel that burns in. Any key brings everything back.
   */
  let { onClose }: { onClose: () => void } = $props();
  const track = $derived(music.current?.track ?? null);
  const cover = $derived(coverOf(track));
  let pane = $state<"queue" | "lyrics" | null>(null);
  let controls: import("svelte-tv-native").ElementNode | undefined;
  let root = $state.raw<import("svelte-tv-native").ElementNode>();
  let paneNode: import("svelte-tv-native").ElementNode | undefined;
  let seekBar: import("svelte-tv-native").ElementNode | undefined;

  const djLabel = $derived(GUEST_DJS.find((dj) => dj.value === music.queue?.dj)?.label);

  // Lyrics are asked for whatever the track says (DESIGN.md Music): the first ask
  // for a track without lyrics of its own has the server look online, and Lyrics
  // shows once some arrive. A miss is asked again the next time the track plays.
  let lyrics = $state.raw<ResultOf<typeof TRACK_LYRICS>["trackLyrics"] | undefined>(undefined);
  let lyricsFailed = $state(false);
  const lyricsFor = $derived(track?.id ?? null);
  $effect(() => {
    const id = lyricsFor;
    lyrics = undefined;
    lyricsFailed = false;
    if (!id) return;
    let stale = false;
    const known = !!untrack(() => track?.musicTrack?.hasLyrics);
    request(TRACK_LYRICS, { id }, { policy: known ? CachePolicy.CacheOrNetwork : CachePolicy.NetworkOnly }).then(
      (data) => { if (!stale) lyrics = data.trackLyrics ?? null; },
      () => { if (!stale) { lyrics = null; lyricsFailed = true; } },
    );
    return () => { stale = true; };
  });
  const hasLyrics = $derived(!!track?.musicTrack?.hasLyrics || !!lyrics?.lines.length);

  // Pane closed: the art and words side by side. Open: art and words to the left, the pane to the right,
  // the left as wide as the transport row, so the pane never covers its last buttons.
  const wide = $derived(!pane);
  const showsLyrics = $derived(hasLyrics || pane === "lyrics");
  // The row below: play, and shuffle, previous, next, repeat, (lyrics,) queue, autoplay, DJ, heart, sleep, more.
  const layout = $derived(nowPlayingLayout(!wide, { primary: 1, small: showsLyrics ? 12 : 11 }));
  const ART = $derived(layout.art);
  const ART_X = $derived(layout.artX);
  const ART_Y = $derived(layout.artY);
  const INFO_X = $derived(layout.infoX);
  const INFO_Y = $derived(layout.infoY);
  const INFO_WIDTH = $derived(layout.infoWidth);
  const PANE_X = $derived(layout.paneX);
  const PANE_WIDTH = $derived(layout.paneWidth);
  const BAR_Y = $derived(layout.barY);
  const ROW_Y = $derived(layout.rowY);

  // ---- idle: controls fade, then the screen drifts and dims ------------------------
  const CONTROLS_IDLE_MS = 8_000;
  const DRIFT_IDLE_MS = 60_000;
  const DRIFT_MS = 24_000;
  let quietSince = $state(Date.now());
  let now = $state(Date.now());
  const sleepLeft = $derived(music.sleep ? (music.sleep.kind === "minutes" ? countdownLabel(music.sleep.endsAt - now) : "end of track") : "");
  const status = $derived([music.waiting ? "LOADING…" : music.playing ? "NOW PLAYING" : "PAUSED", sleepLeft ? `SLEEP ${sleepLeft.toUpperCase()}` : ""].filter(Boolean).join("  ·  "));
  const clock = setInterval(() => { now = Date.now(); }, 1000);
  const controlsHidden = $derived(music.playing && now - quietSince > CONTROLS_IDLE_MS);
  const drifting = $derived(music.playing && now - quietSince > DRIFT_IDLE_MS);
  let drift = $state({ x: 0, y: 0 });
  $effect(() => {
    if (!drifting) { drift = { x: 0, y: 0 }; return; }
    const move = () => { drift = { x: Math.round((Math.random() - 0.5) * 260), y: Math.round((Math.random() - 0.5) * 160) }; };
    move();
    const timer = setInterval(move, DRIFT_MS);
    return () => clearInterval(timer);
  });
  const slow = { x: { duration: DRIFT_MS, easing: ease.inOut }, y: { duration: DRIFT_MS, easing: ease.inOut }, alpha: { duration: duration.slow * 4, easing: ease.inOut } };
  const fade = { alpha: { duration: duration.slow, easing: ease.out } };
  /** Any key wakes it; the first only wakes it when the controls were hidden. */
  function wake(): boolean {
    const hidden = controlsHidden;
    quietSince = Date.now();
    now = quietSince;
    return hidden;
  }
  // The screen stays on while music plays here and the drift keeps it safe; paused, the system's screensaver may come.
  $effect(() => { host.keepAwake?.(music.playing); });
  onDestroy(() => { clearInterval(clock); host.keepAwake?.(false); });

  function mediaKey(event: KeyboardEvent, key?: string): boolean {
    switch (key) {
      case "PlayPause": case "Play": case "Pause": if (!event.repeat) toggle(); return true;
      case "Stop": stopMusic(); return true;
      case "FastForward": seek(music.positionMs + 10_000); return true;
      case "Rewind": seek(music.positionMs - 10_000); return true;
      case "Next": next(); return true;
      case "Previous": previous(); return true;
      default: return false;
    }
  }

  function djMenu() {
    const current = music.queue?.dj ?? null;
    showActions({
      title: "Guest DJ", subtitle: "Someone to steer the queue as it goes",
      value: current ?? "off",
      choices: [{ value: "off", label: "Off", on: !current }, ...GUEST_DJS.map((dj) => ({ value: dj.value, label: dj.label, hint: dj.detail, on: dj.value === current }))],
      pick: (value) => setDj(value === "off" ? null : value as never),
    });
  }

  function sleepMenu() {
    const current = music.sleep;
    const value = !current ? "off" : current.kind === "track" ? "track" : String(current.minutes);
    showActions({
      title: "Sleep timer", subtitle: current ? `Pauses in ${sleepLeft}, fading out over the last few seconds` : "Fades the music out, then pauses it",
      value,
      choices: [
        { value: "off", label: "Off", on: !current },
        ...MUSIC_SLEEP_MINUTES.map((minutes) => ({ value: String(minutes), label: sleepChoiceLabel(minutes), on: value === String(minutes) })),
        { value: "track", label: "End of track", on: value === "track" },
      ],
      pick: (picked) => setSleep(picked === "off" ? null : picked === "track" ? "track" : { minutes: Number(picked) }),
    });
  }

  const said = (cause: unknown) => toast(cause instanceof Error ? cause.message : String(cause), "error");
  function saveQueue() {
    askText({ title: "Save queue as playlist", detail: "Everything in the queue, in its order.", placeholder: "Playlist name", value: music.queue?.title ?? "", done: (title) => {
      void saveQueueAsPlaylist(title).then(() => toast(`Saved as “${title}”`, "success"), said);
    } });
  }
  async function playOn() {
    let devices: { id: string; name: string; client: string | null }[];
    try {
      const self = thisDeviceId();
      devices = (await request(MUSIC_CONNECT_DEVICES)).connectDevices.filter((item) => item.online && item.device.id !== self).map((item) => item.device);
    } catch (cause) { said(cause); return; }
    if (!devices.length) { toast("None of your other devices are open to play on right now."); return; }
    showActions({ title: "Play on", subtitle: "The queue carries on there from here, and stops on this TV",
      choices: devices.map((device) => ({ value: device.id, label: device.name, hint: device.client ?? undefined })),
      pick: (id) => void sendQueueTo(id).then((sent) => { if (sent) toast(`Playing on ${devices.find((device) => device.id === id)?.name ?? "your device"}`, "success"); }) });
  }
  function moreMenu() {
    const target = track;
    if (!target) return;
    showActions({ title: target.title, subtitle: target.musicTrack?.artistCredit ?? "", choices: [
      { value: "track", label: "Track options", more: true },
      music.current?.hidden ? { value: "hide", label: "Play this again" } : { value: "hide", label: "Don’t play this", hint: "Radios, mixes and autoplay pass it by" },
      { value: "similar", label: "Similar tracks", more: true },
      { value: "save", label: "Save queue as playlist" },
      { value: "device", label: "Play on another device", more: true },
    ], pick: (value) => {
      if (value === "track") setTimeout(() => openWorkMenu(target as never));
      else if (value === "hide") void setHidden(target, !music.current?.hidden);
      else if (value === "similar") void similarTracks(target);
      // The action sheet hands focus back first, so the keyboard can hand it back to the same place.
      else if (value === "save") setTimeout(saveQueue);
      else void playOn();
    } });
  }

  /**
   * Back closes the pane. Focus inside it would go with it and leave the remote
   * with nothing to move, so it goes first to the button that opened the pane.
   */
  function closePane() {
    const opener = pane === "lyrics" ? "music-lyrics" : "music-queue";
    controls?.children.filter(isElementNode).find((child) => child.id === opener)?.setFocus();
    pane = null;
  }

  // The heart: favorite the playing track from here, as the menu does; filling it pops.
  const loved = $derived(!!userDataOf(track as never)?.favorite);
  let hearts = $state(0);
  function love() {
    const target = track;
    if (!target) return;
    const added = !loved;
    if (added) hearts++;
    void setFavorite(target as never, added);
  }

  /** The words of a new track fade in over where the last were. */
  let wordsShown = false;
  function fadeIn(node: import("svelte-tv-native").ElementNode) {
    if (!wordsShown) { wordsShown = true; return; }
    if (!richMotion() || !node.lng?.animate) return;
    node.alpha = 0;
    node.animate({ alpha: 1 }, { duration: duration.slow, easing: ease.out }).start();
  }

  const repeatIcon = $derived(music.queue?.repeat === "ONE" ? "repeat-once" : "repeat");
  const repeatLabel = $derived(music.queue?.repeat === "ALL" ? "Repeat all" : music.queue?.repeat === "ONE" ? "Repeat one" : "Repeat");
</script>

<FocusScope bind:ref={root} width={SCREEN.width} height={SCREEN.height} zIndex={115}
  onDismiss={() => { if (pane) { closePane(); return; } onClose(); }}
  onCaptureKey={() => wake()}
  onKeyPress={mediaKey}
  initialFocus={() => controls?.children.filter(isElementNode).find((child) => child.id === "music-play") ?? controls}>
  <view width={SCREEN.width} height={SCREEN.height} color={color.bg} skipFocus />
  <!-- The colour wash: the cover blown up from a thumbnail, crossfading to each new one. -->
  <View width={SCREEN.width} height={SCREEN.height} alpha={drifting ? 0.12 : 0.28} transition={richMotion() ? fade : undefined} skipFocus>
    <Crossfade src={cover ? sized(cover, 32, 18) : null} width={SCREEN.width} height={SCREEN.height} />
  </View>
  <View x={drift.x} y={drift.y} width={SCREEN.width} height={SCREEN.height} alpha={drifting ? 0.55 : 1}
    transition={richMotion() ? slow : undefined} skipFocus>
    <!-- Changing tracks crossfades the art and words, never a slide. -->
    <View x={ART_X} y={ART_Y} width={ART} height={ART} borderRadius={radius.l} color={color.surface2} skipFocus
      transition={richMotion() ? { width: { duration: duration.base, easing: ease.out }, height: { duration: duration.base, easing: ease.out } } : undefined}>
      {#if !cover}
        <Icon name="music-notes" size={140} x={(ART - 140) / 2} y={(ART - 140) / 2} color={color.text3} />
      {/if}
      <!-- The new cover settles in from slightly large as the last fades under it. -->
      <Crossfade src={cover ? sized(cover, 640, 640) : null} width={ART} height={ART} borderRadius={radius.l} settle />
    </View>
    <text x={INFO_X} y={INFO_Y} fontSize={22} fontWeight={weight.semibold} letterSpacing={3} color={color.text3} skipFocus>{status}</text>
    {#key track?.id}
    <view x={INFO_X} y={INFO_Y + 22 + (wide ? 14 : 8)} width={INFO_WIDTH} height={wide ? 400 : 220} display="flex" flexDirection="column" gap={wide ? 14 : 8} skipFocus
      onCreate={fadeIn}>
      {#if track}
        <ScriptText width={INFO_WIDTH} text={track.title} alternatives={[track.originalTitle]} maxLines={wide ? 2 : 1}
          lineHeight={wide ? 80 : 64} fontSize={wide ? 68 : 52} fontWeight={weight.bold} />
        <ScriptText width={INFO_WIDTH} text={track.musicTrack?.artistCredit ?? ""} fontSize={type.lead} color={color.text2} />
        <ScriptText width={INFO_WIDTH} text={albumTitleOf(track) || music.queue?.title || ""} fontSize={type.caption} color={color.text3} />
      {/if}
    </view>
    {/key}
    <View x={INFO_X} y={BAR_Y} width={INFO_WIDTH} height={WAVE_HEIGHT + 80} alpha={drifting ? 0 : 1} transition={richMotion() ? fade : undefined} forwardFocus={0}>
      <WaveformBar width={INFO_WIDTH} ref={(node) => { seekBar = node; }} onDown={() => { if (!controls) return false; controls.setFocus(); return true; }} />
      <text y={WAVE_HEIGHT + 10} fontSize={type.caption} fontWeight={weight.semibold} skipFocus>{timecode(music.positionMs)}</text>
      <text x={INFO_WIDTH - 300} y={WAVE_HEIGHT + 10} width={300} contain="width" textAlign="right" fontSize={type.caption} color={color.text2} skipFocus>
        {music.durationMs ? `−${timecode(Math.max(0, music.durationMs - music.positionMs))}` : ""}
      </text>
      {#if music.output}
        <text y={WAVE_HEIGHT + 46} width={INFO_WIDTH} contain="width" maxLines={1} fontSize={22} color={music.fading ? color.accent : color.text3} skipFocus>{music.output}</text>
      {/if}
    </View>
  </View>
  <View x={INFO_X - 6} y={ROW_Y} width={INFO_WIDTH + 12} height={TRANSPORT_HEIGHT + 80} alpha={controlsHidden ? 0 : 1}
    transition={richMotion() ? fade : undefined} forwardFocus={0}
    onUp={() => { if (!seekBar) return false; seekBar.setFocus(); return true; }}
    onRight={() => { if (!pane || !paneNode) return false; paneNode.setFocus(); return true; }}>
    <Row ref={(node) => { controls = node; }} x={6} width={INFO_WIDTH} height={TRANSPORT_HEIGHT} gap={layout.rowGap} scroll="none" selected={2}>
      <TransportButton id="music-shuffle" icon="shuffle" label="Shuffle" on={!!music.queue?.shuffle} onPress={() => setShuffle(!music.queue?.shuffle)} />
      <TransportButton id="music-previous" icon="skip-back" label="Previous" nudge={-1} onPress={previous} />
      <TransportButton id="music-play" icon={music.playing ? "pause" : "play"} label={music.playing ? "Pause" : "Play"} primary
        busy={music.waiting && !music.playing} onPress={toggle} />
      <TransportButton id="music-next" icon="skip-forward" label="Next" nudge={1} onPress={next} />
      <TransportButton id="music-repeat" icon={repeatIcon} label={repeatLabel} on={music.queue?.repeat !== "OFF"} onPress={cycleRepeat} />
      {#if showsLyrics}
        <TransportButton id="music-lyrics" icon="microphone-stage" label="Lyrics" open={pane === "lyrics"} on={pane === "lyrics"}
          onPress={() => { pane = pane === "lyrics" ? null : "lyrics"; }} />
      {/if}
      <TransportButton id="music-queue" icon="queue" label="Queue" open={pane === "queue"} on={pane === "queue"}
        onPress={() => { pane = pane === "queue" ? null : "queue"; }} />
      <TransportButton id="music-autoplay" icon="infinity" label={music.queue?.autoplay ? "Autoplay on" : "Autoplay off"} announce="Autoplay"
        on={!!music.queue?.autoplay} onPress={() => setAutoplay(!music.queue?.autoplay)} />
      <TransportButton id="music-dj" icon="vinyl-record" label={djLabel ? `DJ: ${djLabel}` : "Guest DJ"} announce="Guest DJ" on={!!djLabel} onPress={djMenu} />
      <TransportButton id="music-heart" icon={loved ? "heart-fill" : "heart"} label={loved ? "Favorite" : "Add to favorites"} announce="Favorite"
        on={loved} pop={hearts} onPress={love} />
      <TransportButton id="music-sleep" icon="moon" label={sleepLeft ? `Sleep: ${sleepLeft}` : "Sleep timer"} announce="Sleep timer" on={!!music.sleep} onPress={sleepMenu} />
      <TransportButton id="music-more" icon="dots-three" label="More" onPress={moreMenu} />
    </Row>
  </View>
  {#if pane}
    <view ref={(node) => { paneNode = node; }} x={PANE_X} y={96} width={PANE_WIDTH} height={SCREEN.height - 160} forwardFocus={1}
      onLeft={() => { controls?.setFocus(); return true; }}>
      <text fontSize={type.lead} fontWeight={weight.semibold} color={color.text2}>{pane === "queue" ? "Queue" : "Lyrics"}</text>
      <view y={72} width={PANE_WIDTH} height={SCREEN.height - 240} forwardFocus={0}>
        {#if pane === "queue"}
          <QueuePane width={PANE_WIDTH} height={SCREEN.height - 240} />
        {:else}
          <LyricsPane width={PANE_WIDTH} height={SCREEN.height - 240} {lyrics} failed={lyricsFailed} />
        {/if}
      </view>
    </view>
  {/if}
</FocusScope>
