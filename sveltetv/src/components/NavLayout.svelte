<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script lang="ts">
  import { getContext, onMount, setContext, tick, untrack } from "svelte";
  import { activeElement, isElementNode, onSceneSettled, View, type ElementNode } from "svelte-tv-native";
  import { getActiveFocusScope } from "svelte-tv-native/focusManager";
  import { player } from "$lib/playback.svelte.js";
  import { audiobook } from "$lib/audiobook.svelte.js";
  import { useRouter, type RouteProps } from "svelte-tv-native/primitives/router";
  import { POSTER_FLIGHT, type PosterFlight } from "$lib/posterFlight.svelte.js";
  import Clock from "./Clock.svelte";
  import MiniPlayer, { MINI_WIDTH } from "./music/MiniPlayer.svelte";
  import Nav from "./Nav.svelte";
  import { BACKDROP_SOURCE, CATALOG_SCENE, type BackdropSource, type CatalogScene } from "./catalogScene.js";
  import { GUTTER, SCREEN } from "$theme";

  let { children }: RouteProps = $props();
  const { beforeLeave, location, navigate } = useRouter();
  const posters = getContext<PosterFlight>(POSTER_FLIGHT);
  let shell: ElementNode;
  let nav: ElementNode;
  let page: ElementNode;
  let last: ElementNode | undefined;
  let navKey: string | undefined;
  let preview = $state.raw<{ key: string; src?: string | null }>();
  const routeKey = $derived(location().key);
  const path = $derived(location().pathname);
  const backdrop = $derived(preview?.key === routeKey ? preview?.src : undefined);
  const setBackdrop = getContext<BackdropSource>(BACKDROP_SOURCE);
  // A title's page has a lot to read over its art.
  $effect(() => { setBackdrop(backdrop, path.startsWith("/works/") || /^\/(discover\/(movie|series|person)|people|book-series)\//.test(path)); });
  $effect.pre(() => {
    const key = routeKey;
    untrack(() => posters.arrive(key));
  });
  onMount(() => {
    const stop = beforeLeave((to) => { if (!player.current) posters.beforeLeave(location(), to); });
    return () => { stop(); posters.reset(); setBackdrop(); };
  });

  function steer() { posters.cancel(); }

  /** Pages reached from another page rather than the navigation: Back returns to where they were opened. */
  const isDeep = (at: string) => at.startsWith("/works/") || at.endsWith("/all") || /^\/(discover\/|people\/|book-series\/|requests$|watchlist$)/.test(at);

  setContext<CatalogScene>(CATALOG_SCENE, {
    backdrop(key, src) { if (key === routeKey && (preview?.key !== key || preview.src !== src)) preview = { key, src }; },
    focusNav(key) {
      if (key !== routeKey || isDeep(path) && !path.startsWith("/works/") || player.current || getActiveFocusScope()) return;
      navKey = key;
      nav?.setFocus();
    },
  });

  const takesOK = (node: ElementNode) => typeof node.onEnter === "function" || typeof node.onEnterRelease === "function";

  function firstControl(node: ElementNode): ElementNode | undefined {
    if (node.skipFocus || node.destroyed || !node.alpha) return;
    if (takesOK(node)) return node;
    // Replacing a focused placeholder can strand focus until the virtual list settles.
    // Its first mounted card is in the buffer, not at the cursor.
    if ("cursor" in node && typeof node.selected === "number") {
      const selected = node.children[node.selected];
      if (isElementNode(selected)) {
        const control = firstControl(selected);
        if (control) return control;
      }
    }
    for (const child of node.children) {
      if (!isElementNode(child)) continue;
      const control = firstControl(child);
      if (control) return control;
    }
  }

  onMount(() => {
    let mounted = true;
    let played = false;
    let beforePlayback: ElementNode | undefined;
    // Give the router and modal scopes first refusal before recovering a stranded focus.
    const stop = onSceneSettled(() => queueMicrotask(() => {
      if (!mounted || !page) return;
      if (player.current || audiobook.current) { played = true; return; }
      if (getActiveFocusScope()) return;
      const focused = activeElement();
      if (inNav() && navKey !== routeKey) {
        // A route reached from an empty page can take focus once its controls arrive.
        const control = firstControl(page);
        if (control) { control.setFocus(); return; }
      }
      if (focused && !focused.destroyed && inside(focused, shell) && takesOK(focused)) {
        beforePlayback = focused;
        played = false;
        return;
      }
      if (played) {
        played = false;
        // The underlay was transparent, so the player's scope may not have kept its opener.
        if (beforePlayback && !beforePlayback.destroyed && inside(beforePlayback, shell)) {
          beforePlayback.setFocus();
          return;
        }
      }
      if (!inNav()) firstControl(page)?.setFocus();
    }));
    return () => { mounted = false; stop(); };
  });

  function inside(node: ElementNode | undefined, parent: ElementNode) {
    for (; node; node = node.parent) if (node === parent) return true;
    return false;
  }
  function inNav() { return nav?.states.has("$focus") ?? false; }

  function openNav() {
    if (inNav() || !nav) return false;
    posters.cancel();
    const current = activeElement();
    if (current && current !== page && inside(current, page)) last = current;
    navKey = routeKey;
    nav.setFocus();
    return true;
  }
  function focusPage(restore = false) {
    if (restore && last && !last.destroyed && inside(last, page)) { last.setFocus(); return; }
    const control = page && firstControl(page);
    if (control) control.setFocus();
    else if (!restore) shell.setFocus();
  }

  function pick(path: string) {
    if (location().pathname === path) focusPage(true);
    else {
      last = undefined;
      navigate(path);
      void tick().then(() => { if (inNav()) focusPage(); });
    }
  }

  function back() {
    const path = location().pathname;
    if (inNav()) {
      if (path === "/") return false;
      pick("/");
      return true;
    }
    if (!isDeep(path)) return openNav();
    if (navigate(-1) === false) pick("/");
    return true;
  }
</script>

<View ref={(node) => { shell = node; }} width={SCREEN.width} height={SCREEN.height} autofocus forwardFocus={0}
  onBack={back} onLeft={openNav}
  onCaptureLeft={steer} onCaptureRight={steer} onCaptureUp={steer} onCaptureDown={steer}
  onRight={() => { if (!inNav()) return false; focusPage(true); return true; }}>
  <View ref={(node) => { page = node; }} width={SCREEN.width} height={SCREEN.height} forwardFocus={0}>
    {@render children?.()}
  </View>
  <Clock shown={!player.current && !audiobook.current} />
  <!-- Beside the clock, clear of its longest time; Search's actions reach that far, so it stands aside there. -->
  <MiniPlayer x={SCREEN.width - GUTTER - 200 - MINI_WIDTH} y={36} shown={!player.current && !audiobook.current && path !== "/search"} />
  <Nav onNode={(node) => { nav = node; }} onPick={pick} />
</View>
