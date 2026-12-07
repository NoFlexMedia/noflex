<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script>
  import { setContext } from "svelte";
  import { Config, View, useMouse } from "sveltetv";
  import { HashRouter } from "sveltetv/primitives/router";
  import Backdrop from "$components/Backdrop.svelte";
  import { BACKDROP_SOURCE } from "$components/catalogScene.js";
  import NavLayout from "$components/NavLayout.svelte";
  import Player from "$components/player/Player.svelte";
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
  import LiveTv from "$pages/LiveTv.svelte";
  import Title from "$pages/Title.svelte";
  import Account from "$pages/Account.svelte";
  import { app } from "$lib/session.svelte.js";
  import { closePlayer, player } from "$lib/playback.svelte.js";
  import { POSTER_FLIGHT, PosterFlight } from "$lib/posterFlight.svelte.js";
  import { host } from "$lib/host.js";
  import { startRemote } from "$lib/remote.js";
  import { startSetUpReceiver } from "$lib/setUp.svelte.js";
  import { color, radius, SCREEN, theater } from "./theme.js";

  /** @type {{originX: number, originY: number}} */
  let { originX, originY } = $props();
  /** @type {string | null | undefined} */
  let backdrop = $state();
  let backdropDim = $state(false);
  /** @type {import('$components/catalogScene.js').BackdropSource} */
  const setBackdrop = (src, dim = false) => { backdrop = src; backdropDim = dim; };
  setContext(BACKDROP_SOURCE, setBackdrop);
  const posters = setContext(POSTER_FLIGHT, new PosterFlight());
  const cover = /** @type {const} */ ({ resizeMode: { type: "cover" } });

  $effect(() => {
    if (player.current) posters.cancel();
  });
  $effect(() => {
    const preference = matchMedia('(prefers-reduced-motion: reduce)');
    const changed = () => {
      Config.animationsEnabled = !preference.matches;
      if (preference.matches) posters.cancel();
    };
    preference.addEventListener?.('change', changed);
    return () => preference.removeEventListener?.('change', changed);
  });

  /** @type {import("sveltetv/primitives/router").RouteDefinition[]} */
  const routes = [{ path: "/", component: NavLayout, children: [
    { path: "", component: Home },
    { path: "browse/:category", component: Browse },
    { path: "browse/:category/all", component: BrowseAll },
    { path: "libraries/:id", component: Library },
    { path: "collections", component: Collections },
    { path: "search", component: Search },
    { path: "live-tv", component: LiveTv },
    { path: "works/:id", component: Title },
    { path: "account", component: Account },
  ] }];

  startSetUpReceiver();
  if (__TARGET__ === "browser" || __TARGET__ === "webos") useMouse(undefined, 200, { respectClipping: true });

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
  onBack={() => { host.exit?.(); return true; }}>
  <View width={SCREEN.width} height={SCREEN.height} alpha={player.current ? 0 : 1}
    transition={Config.animationsEnabled && player.current ? { alpha: theater.dim } : undefined}>
    <Backdrop src={backdrop} dim={backdropDim} paused={posters.busy} />
    {#if app.phase === "app"}
      <HashRouter {routes}>
        {#snippet children(router)}
          {#if !player.current}
            <WorkMenu navigate={router.navigate} />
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
  {#if player.current}
    <Player />
  {/if}
  <View width={SCREEN.width} height={SCREEN.height} zIndex={130} color={color.black}
    alpha={player.veiled ? 1 : 0} skipFocus
    transition={Config.animationsEnabled ? { alpha: player.veiled ? theater.out : theater.up } : undefined} />
  <Toaster />
</View>
