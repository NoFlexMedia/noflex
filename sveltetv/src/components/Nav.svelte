<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script lang="ts">
  import { Column, Text, View, type ElementNode } from "sveltetv";
  import { useLocation } from "sveltetv/primitives/router";
  import BrandMark from "./BrandMark.svelte";
  import Icon from "./Icon.svelte";
  import ServerStatus from "./ServerStatus.svelte";
  import { CATEGORIES } from "$lib/categories.js";
  import type { IconName } from "$lib/icons.generated.js";
  import { app, destinations, switchProfile } from "$lib/session.svelte.js";
  import { color, gradient, motion, NAV_FADE, NAV_OPEN_WIDTH, NAV_WIDTH, radius, SCREEN, toward, type, weight } from "$theme";

  interface Entry { href: string; label: string; icon: IconName; action?: () => void }
  let { onNode, onPick }: { onNode: (node: ElementNode) => void; onPick: (path: string) => void } = $props();
  const location = useLocation();
  const libraryIcon = Object.fromEntries(CATEGORIES.map((category) => [category.value, category.icon]));
  const width = NAV_OPEN_WIDTH - 40;
  const listHeight = SCREEN.height - 240;
  const ROW_MAX = 72;
  const ROW_MIN = 56;
  const gap = 6;
  const closedWidth = NAV_WIDTH + NAV_FADE;
  const solid = NAV_WIDTH / closedWidth;
  const fade = gradient([color.bg, color.bg, 0x07080bb8, 0x07080b48, 0x07080b00],
    toward.right, [0, solid, solid + (1 - solid) * 0.3, solid + (1 - solid) * 0.7, 1]);

  let open = $state(false);
  let focusedHref = $state<string>();
  let list: ElementNode;
  let entries: Entry[] = $derived([
    { href: "/", label: "Home", icon: "house" },
    { href: "/search", label: "Search", icon: "magnifying-glass" },
    ...destinations().map((category) => ({ href: `/browse/${category.slug}`, label: category.label, icon: category.icon })),
    { href: "/collections", label: "Collections", icon: "cards-three" },
    { href: "/live-tv", label: "Live TV", icon: "television" },
    ...(app.showLibraries ? app.libraries.map((library) => ({
      href: `/libraries/${library.id}`, label: library.name, icon: libraryIcon[library.kind] ?? "books",
    })) : []),
    { href: "/account", label: app.viewer?.name ?? "Account", icon: "user" },
    { href: "", label: "Switch profile", icon: "user-switch", action: () => void switchProfile() },
  ]);
  const rowHeight = $derived(Math.max(ROW_MIN, Math.min(ROW_MAX, Math.floor((listHeight - (entries.length - 1) * gap) / entries.length))));
  let pathname = $derived(location().pathname);
  const isCurrent = (href: string) => !!href && (pathname === href || href !== "/" && pathname.startsWith(href + "/"));

  function focusCurrent() {
    const index = entries.findIndex(({ href }) => isCurrent(href));
    if (!list) return false;
    list.selected = Math.max(index, 0);
    list.setFocus();
    return true;
  }
</script>

<View ref={onNode} width={open ? NAV_OPEN_WIDTH : closedWidth} height={SCREEN.height} zIndex={100}
  forwardFocus={focusCurrent} onFocusChanged={(focused) => { open = focused; }}
  transition={{ width: motion.out }}>
  <View width={open ? NAV_OPEN_WIDTH : closedWidth} height={SCREEN.height}
    color={open ? color.bgRaised : color.clear} linearGradient={open ? undefined : fade}
    transition={{ width: motion.out }} skipFocus />
  <View x={20} y={132} width={open ? width : 92} height={listHeight} clipping forwardFocus={0}>
    <Column ref={(node) => { list = node; }} {width} height={listHeight} {gap} scroll="auto">
      {#each entries as entry (entry.href)}
        {@const focused = focusedHref === entry.href}
        {@const ink = focused ? color.lightInk : isCurrent(entry.href) ? color.accent : color.text2}
        <View id={`nav:${entry.href}`} {width} height={rowHeight} borderRadius={radius.m}
          color={focused ? color.text : color.clear} transition={{ color: motion.fast }}
          onFocusChanged={(on) => { if (on) focusedHref = entry.href; else if (focusedHref === entry.href) focusedHref = undefined; }}
          onEnter={() => { if (entry.action) entry.action(); else onPick(entry.href); return true; }}>
          <View x={18} y={(rowHeight - 36) / 2} width={36} height={36} skipFocus>
            <Icon name={entry.icon} size={36} color={ink} />
          </View>
          {#if open}
            <Text x={76} width={width - 88} height={rowHeight} lineHeight={rowHeight} contain="width"
              maxLines={1} fontSize={type.caption} fontWeight={weight.semibold}
              color={ink} skipFocus>{entry.label}</Text>
          {/if}
        </View>
      {/each}
    </Column>
  </View>
  <View x={28} y={44} width={300} height={56} skipFocus>
    <BrandMark size={56} wordmark={open} />
  </View>
  <View x={28} y={SCREEN.height - 78} width={340} height={36} skipFocus>
    <ServerStatus {open} />
  </View>
</View>
