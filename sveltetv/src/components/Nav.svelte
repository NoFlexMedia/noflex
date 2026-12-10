<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script lang="ts">
  import { Column, Text, View, type ElementNode } from "svelte-tv-native";
  import { useLocation } from "svelte-tv-native/primitives/router";
  import Badge from "./Badge.svelte";
  import BrandMark from "./BrandMark.svelte";
  import Icon from "./Icon.svelte";
  import ServerStatus from "./ServerStatus.svelte";
  import { CATEGORIES } from "$lib/categories.js";
  import type { IconName } from "$lib/icons.js";
  import { showActions } from "$lib/actionSheet.svelte.js";
  import { destinations } from "$lib/navigation.svelte.js";
  import { openNotifications } from "$lib/notifications.svelte.js";
  import { notifications } from "$lib/requests.svelte.js";
  import { app, switchProfile } from "$lib/session.svelte.js";
  import { coverOf, music } from "$lib/music/engine.svelte.js";
  import { sized } from "$lib/images.js";
  import EqGlyph from "./music/EqGlyph.svelte";
  import { color, gradient, motion, NAV_FADE, NAV_OPEN_WIDTH, NAV_WIDTH, radius, SCREEN, toward, type, weight } from "$theme";

  interface Entry { href: string; label: string; icon: IconName; action?: () => void; badge?: number }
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
  const hidden = $derived(destinations().filter((destination) => destination.hidden));
  // Hidden means out of the sidebar, not out of reach.
  function more() {
    showActions({ title: "More", subtitle: "What you’ve hidden from the navigation", choices: hidden.map((destination) => ({ value: destination.href, label: destination.label })), pick: onPick });
  }
  let entries: Entry[] = $derived([
    // Music playing is always a step away, whatever page is open.
    ...(music.current ? [{ href: "#now-playing", label: music.current.track?.title ? `Now playing: ${music.current.track.title}` : "Now playing", icon: "equalizer" as const, action: () => { music.expanded = true; } }] : []),
    ...destinations().filter((destination) => !destination.hidden).map(({ href, label, icon }) => ({ href, label, icon })),
    ...(hidden.length ? [{ href: "#more", label: "More", icon: "list-bullets" as const, action: more }] : []),
    // Ebooks have no reader here, so a library of only them would lead nowhere.
    ...(app.showLibraries ? app.libraries.filter((library) => library.kind !== "BOOKS").map((library) => ({
      href: `/libraries/${library.id}`, label: library.name, icon: libraryIcon[library.kind] ?? "books",
    })) : []),
    { href: "#notifications", label: notifications.unread ? `Notifications, ${notifications.unread} unread` : "Notifications", icon: "bell", action: openNotifications, badge: notifications.unread },
    { href: "/account", label: app.viewer?.name ?? "Account", icon: "user" },
    { href: "", label: "Switch profile", icon: "user-switch", action: () => void switchProfile() },
  ]);
  const rowHeight = $derived(Math.max(ROW_MIN, Math.min(ROW_MAX, Math.floor((listHeight - (entries.length - 1) * gap) / entries.length))));
  let pathname = $derived(location().pathname);
  const isAt = (href: string) => !!href && (pathname === href || href !== "/" && pathname.startsWith(href + "/"));
  // The playing track's cover stands in for Now playing's icon, with the equalizer bars over it.
  const nowCover = $derived(coverOf(music.current?.track));
  const isCurrent = (href: string) => href === "#more" ? hidden.some((destination) => isAt(destination.href)) : isAt(href);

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
          {#if entry.href === "#now-playing" && nowCover}
            <View x={14} y={(rowHeight - 44) / 2} width={44} height={44} borderRadius={radius.xs} color={color.surface2} skipFocus>
              <view width={44} height={44} borderRadius={radius.xs} src={sized(nowCover, 44, 44)} />
              <view width={44} height={44} borderRadius={radius.xs} color={0x00000080} />
              <!-- Still bars: anything moving here would redraw every page each frame for as long as music plays. -->
              <EqGlyph x={10} y={10} size={24} playing={false} />
            </View>
          {:else}
            <View x={18} y={(rowHeight - 36) / 2} width={36} height={36} skipFocus>
              <Icon name={entry.icon} size={36} color={ink} />
            </View>
          {/if}
          {#if entry.badge}
            <Badge count={entry.badge} x={40} y={(rowHeight - 36) / 2 - 10} />
          {/if}
          <!-- Mounted while closed: laying out every label as the nav opens held that key press. -->
          <Text x={76} width={width - 88} height={rowHeight} lineHeight={rowHeight} contain="width"
            maxLines={1} fontSize={type.caption} fontWeight={weight.semibold}
            color={ink} alpha={open ? 1 : 0} skipFocus>{entry.badge ? "Notifications" : entry.label}</Text>
        </View>
      {/each}
    </Column>
  </View>
  <View x={28} y={44} width={300} height={56} skipFocus>
    <BrandMark size={56} wordmark={open} spot="nav" />
  </View>
  <View x={28} y={SCREEN.height - 78} width={340} height={36} skipFocus>
    <ServerStatus {open} />
  </View>
</View>
