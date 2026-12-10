<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script>
  import { setContext } from "svelte";
  import { Config, View, useMouse } from "svelte-tv-native";
  import { HashRouter } from "svelte-tv-native/primitives/router";
  import Backdrop from "$components/Backdrop.svelte";
  import { BACKDROP_SOURCE } from "$components/catalogScene.js";
  import NavLayout from "$components/NavLayout.svelte";
  import Opening from "$components/Opening.svelte";
  import Player from "$components/player/Player.svelte";
  import AudiobookPlayer from "$components/player/AudiobookPlayer.svelte";
  import { audiobook, stop as stopListening } from "$lib/audiobook.svelte.js";
  import MixBuilder from "$components/music/MixBuilder.svelte";
  import NowPlaying from "$components/music/NowPlaying.svelte";
  import { applySettings as applyMusicSettings, music, next as nextTrack, previous as previousTrack, stopMusic, toggle as toggleMusic } from "$lib/music/engine.svelte.js";
  import { mix } from "$lib/music/mix.svelte.js";
  import { musicSettings } from "$lib/music/settings.svelte.js";
  import Toaster from "$components/Toaster.svelte";
  import WorkMenu from "$components/WorkMenu.svelte";
  import Connect from "$pages/Connect.svelte";
  import Login from "$pages/Login.svelte";
  import Profiles from "$pages/Profiles.svelte";
  import Home from "$pages/Home.svelte";
  import Browse from "$pages/Browse.svelte";
  import BrowseAll from "$pages/BrowseAll.svelte";
  import Library from "$pages/Library.svelte";
  import Collections from "$pages/Collections.svelte";
  import Search from "$pages/Search.svelte";
  import Title from "$pages/Title.svelte";
  import Account from "$pages/Account.svelte";
  import Discover from "$pages/discover/Discover.svelte";
  import DiscoverAll from "$pages/discover/DiscoverAll.svelte";
  import DiscoverTitle from "$pages/discover/DiscoverTitle.svelte";
  import Person from "$pages/discover/Person.svelte";
  import Requests from "$pages/discover/Requests.svelte";
  import Watchlist from "$pages/discover/Watchlist.svelte";
  import BookSeries from "$pages/books/BookSeries.svelte";
  import LibraryPerson from "$pages/books/LibraryPerson.svelte";
  import Playlist from "$pages/music/Playlist.svelte";
  import MusicBrowseValue from "$pages/music/BrowseValue.svelte";
  import MusicListening from "$pages/music/Listening.svelte";
  import ActionSheet from "$components/ActionSheet.svelte";
  import TextPrompt from "$components/TextPrompt.svelte";
  import NotificationsSheet from "$components/NotificationsSheet.svelte";
  import ReportSheet from "$components/ReportSheet.svelte";
  import RequestSheet from "$components/discover/RequestSheet.svelte";
  import { closeNotifications, notificationsSheet } from "$lib/notifications.svelte.js";
  import { loadReporting, reportSheet } from "$lib/reports.svelte.js";
  import { followViewer, requestDialog } from "$lib/requests.svelte.js";
  import { app } from "$lib/session.svelte.js";
  import { closePlayer, player } from "$lib/playback.svelte.js";
  import { POSTER_FLIGHT, PosterFlight } from "$lib/posterFlight.svelte.js";
  import { host } from "$lib/host.js";
  import { startRemote } from "$lib/remote.js";
  import { startSetUpReceiver } from "$lib/setUp.svelte.js";
  import { color, radius, SCREEN, theater } from "./theme.js";

  /** @type {{originX: number, originY: number, afterSceneDraw: (show: () => void) => void | (() => void)}} */
  let { originX, originY, afterSceneDraw } = $props();
  /** @type {string | null | undefined} */
  let backdrop = $state();
  let backdropDim = $state(false);
  /** @type {import('$components/catalogScene.js').BackdropSource} */
  const setBackdrop = (src, dim = false) => { backdrop = src; backdropDim = dim; };
  setContext(BACKDROP_SOURCE, setBackdrop);
  const posters = setContext(POSTER_FLIGHT, new PosterFlight());
  const cover = /** @type {const} */ ({ resizeMode: { type: "cover" } });

  $effect(() => {
    if (player.current || audiobook.current) posters.cancel();
  });
  // A book started over a film takes its place; a film over a book stops the book first.
  $effect(() => { if (audiobook.current && player.current) closePlayer(); });
  // Music gives way to a film or a book; starting music ends them itself.
  $effect(() => { if ((player.current || audiobook.current) && music.current) stopMusic(); });
  $effect(() => { if (!music.current) music.expanded = false; });
  $effect(() => {
    musicSettings.load(app.phase === "app" ? app.viewer?.id : undefined);
    applyMusicSettings();
  });

  /** The remote's media keys steer music wherever the listener is, as long as nothing else is playing. */
  /** @param {KeyboardEvent} event @param {string} [key] */
  function musicKeys(event, key) {
    if (!music.current || player.current || audiobook.current) return false;
    switch (key) {
      case "PlayPause": case "Play": case "Pause": if (!event.repeat) toggleMusic(); return true;
      case "Next": case "FastForward": nextTrack(); return true;
      case "Previous": case "Rewind": previousTrack(); return true;
      case "Stop": stopMusic(); return true;
      default: return false;
    }
  }
  $effect(() => {
    const preference = matchMedia('(prefers-reduced-motion: reduce)');
    const changed = () => {
      Config.animationsEnabled = !preference.matches;
      if (preference.matches) posters.cancel();
    };
    preference.addEventListener?.('change', changed);
    return () => preference.removeEventListener?.('change', changed);
  });

  /** @type {import("svelte-tv-native/primitives/router").RouteDefinition[]} */
  const routes = [{ path: "/", component: NavLayout, children: [
    { path: "", component: Home },
    { path: "browse/:category", component: Browse },
    { path: "browse/:category/all", component: BrowseAll },
    { path: "libraries/:id", component: Library },
    { path: "collections", component: Collections },
    { path: "search", component: Search },
    { path: "works/:id", component: Title },
    { path: "account", component: Account },
    { path: "discover", component: Discover },
    { path: "discover/all", component: DiscoverAll },
    { path: "discover/person/:id", component: Person },
    { path: "discover/:kind/:id", component: DiscoverTitle },
    { path: "requests", component: Requests },
    { path: "watchlist", component: Watchlist },
    { path: "book-series/:id", component: BookSeries },
    { path: "people/:id", component: LibraryPerson },
    { path: "playlists/:id", component: Playlist },
    { path: "music/browse/:key/:value", component: MusicBrowseValue },
    { path: "music/listening", component: MusicListening },
  ] }];

  startSetUpReceiver();
  if (__TARGET__ === "browser" || __TARGET__ === "webos") useMouse(undefined, 200, { respectClipping: true });

  // What's pushed for the viewer (requests, the bell) follows them, and stops for the next.
  $effect(() => {
    const viewer = app.phase === "app" ? app.viewer?.id : undefined;
    if (!viewer) return;
    let current = true;
    void loadReporting(() => current);
    const stop = followViewer();
    return () => { current = false; stop(); closeNotifications(); stopListening(); stopMusic(); };
  });
  // A mix being built is the viewer's: the next one starts with none.
  $effect(() => {
    const viewer = app.phase === "app" ? app.viewer?.id : undefined;
    return () => { if (viewer) { mix.open = false; mix.seeds = []; mix.narrow = null; } };
  });

  $effect(() => {
    if (app.phase === "app") return startRemote();
    if (app.phase === "profiles" || app.phase === "auth") {
      closePlayer();
      // The next viewer doesn't inherit routes or the current title.
      if (location.hash !== "#/") history.replaceState(null, "", "#/");
    }
  });
</script>

<View x={originX} y={originY} width={SCREEN.width} height={SCREEN.height}
  ref={(node) => { posters.root = node; }}
  onBack={() => { host.exit?.(); return true; }} onKeyPress={musicKeys}>
  <!-- Under an opaque screen (a player, Now playing, the mix builder) the pages aren't drawn at all:
       the TV's GPU pays for every layer of every frame, covered or not. -->
  <View width={SCREEN.width} height={SCREEN.height} alpha={player.current || audiobook.current || (app.phase === "app" && ((music.expanded && music.current) || mix.open)) ? 0 : 1}
    transition={Config.animationsEnabled && player.current ? { alpha: theater.dim } : undefined}>
    <Backdrop src={backdrop} dim={backdropDim} paused={posters.busy} />
    {#if app.phase === "app"}
      <HashRouter {routes}>
        {#snippet children(router)}
          {#if !player.current && !audiobook.current}
            <WorkMenu navigate={router.navigate} />
            <ActionSheet />
            <TextPrompt />
            {#if requestDialog.item}
              {#key requestDialog.item}
                <RequestSheet item={requestDialog.item} seasons={requestDialog.seasons} />
              {/key}
            {/if}
            {#if notificationsSheet.open}
              <NotificationsSheet />
            {/if}
            {#if reportSheet.target}
              {#key reportSheet.target}
                <ReportSheet target={reportSheet.target} />
              {/key}
            {/if}
          {/if}
        {/snippet}
        {#snippet fallback()}
          <view x={200} y={160} width={700} height={100} autofocus
            onEnter={() => { location.hash = "/"; return true; }}>
            <text>Screen not found. Return to Home</text>
          </view>
        {/snippet}
      </HashRouter>
      {#if posters.current}
        {@const flight = posters.current}
        {#key flight}
          <View id="poster-flight" x={flight.rect.x} y={flight.rect.y} width={flight.rect.w} height={flight.rect.h}
            texture={flight.texture} textureOptions={cover} pivot={0} borderRadius={radius.m} zIndex={10} skipFocus
            onCreate={(node) => posters.show(flight, node)} />
        {/key}
      {/if}
    {:else if app.phase === "profiles"}
      <Profiles />
    {:else if app.phase === "auth"}
      <Login />
    {:else}
      <Connect />
    {/if}
  </View>
  <Opening {afterSceneDraw} />
  {#if player.current}
    <Player />
  {:else if audiobook.current}
    <AudiobookPlayer />
  {:else if music.expanded && music.current && app.phase === "app"}
    <NowPlaying onClose={() => { music.expanded = false; }} />
  {:else if mix.open && app.phase === "app"}
    <MixBuilder />
  {/if}
  <View width={SCREEN.width} height={SCREEN.height} zIndex={130} color={color.black}
    alpha={player.veiled ? 1 : 0} skipFocus
    transition={Config.animationsEnabled ? { alpha: player.veiled ? theater.out : theater.up } : undefined} />
  <Toaster />
</View>
