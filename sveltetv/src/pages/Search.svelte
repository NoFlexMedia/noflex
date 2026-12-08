<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script lang="ts">
  import { Column, hasFocus, View, type ElementNode } from "svelte-tv-native";
  import { useNavigate, type RouteProps } from "svelte-tv-native/primitives/router";
  import { DISCOVER_SEARCH, SEARCH } from "$lib/graphql/documents.js";
  import { discovery } from "$lib/requests.svelte.js";
  import type { DiscoverItem } from "$lib/types.js";
  import DiscoverRail from "$components/discover/DiscoverRail.svelte";
  import { cacheEpoch, request } from "$lib/graphql.svelte.js";
  import { host } from "$lib/host.js";
  import type { Work } from "$lib/types.js";
  import { toast } from "$lib/ui.svelte.js";
  import Button from "$components/Button.svelte";
  import Keyboard, { KEYBOARD_WIDTH } from "$components/keyboard/Keyboard.svelte";
  import TextField from "$components/keyboard/TextField.svelte";
  import WorkGrid from "$components/WorkGrid.svelte";
  import { color, COMPACT_POSTER, motion, PAGE_WIDTH, PAGE_X, richMotion, SCREEN, type, weight } from "$theme";

  let { location, isAlive }: RouteProps = $props();
  const navigate = useNavigate();
  const DEBOUNCE_MS = 300;
  const FIELD_HEIGHT = 88;
  const MIC = 76;
  const MIC_GAP = 16;
  const CAN_LISTEN = !!host.listen;
  const FIELD_WIDTH = KEYBOARD_WIDTH - (CAN_LISTEN ? MIC + MIC_GAP : 0);
  const RESULTS_WIDTH = PAGE_WIDTH - KEYBOARD_WIDTH - 48;
  const BODY_Y = 180;
  const GRID_GAP = 28;
  const CELL = COMPACT_POSTER.width + GRID_GAP;
  // Beside the keyboard while typing; the whole width under the field once browsing.
  const NARROW_COLUMNS = Math.floor((RESULTS_WIDTH + GRID_GAP) / CELL);
  const WIDE_WIDTH = PAGE_WIDTH - 48;
  const WIDE_COLUMNS = Math.floor((WIDE_WIDTH + GRID_GAP) / CELL);
  const ROW = COMPACT_POSTER.total + GRID_GAP;
  const slide = { x: motion.out, y: motion.out, alpha: motion.out };

  const text = $derived(location.query.text ?? location.query.q ?? "");
  const mode = $derived(text === location.query.q ? "LEXICAL" : "HYBRID");
  let caret = $state<number>();
  let keyboard: Keyboard | undefined;
  let mic: ElementNode | undefined;
  let panel: ElementNode | undefined;
  let results = $state.raw<Work[]>([]);
  /** What the discovery provider finds that the library doesn't hold. */
  let outside = $state.raw<DiscoverItem[]>([]);
  let error = $state("");
  let pending = $state(false);
  let retries = $state(0);
  let browsing = $state(false);
  const columns = $derived(browsing ? WIDE_COLUMNS : NARROW_COLUMNS);
  const panelWidth = $derived(browsing ? WIDE_WIDTH : RESULTS_WIDTH);
  const panelY = $derived(browsing ? BODY_Y : 56);
  const panelHeight = $derived(SCREEN.height - panelY);
  // With what's outside the library below, the library's own take two rows at most.
  const gridRows = $derived(Math.max(1, Math.min(2, Math.ceil(results.length / columns))));
  let destroyed = false;
  $effect(() => () => { destroyed = true; });

  function setText(value: string) {
    if (panel && hasFocus(panel)) keyboard?.focus();
    if (value === text) return;
    const query = new URLSearchParams(location.search);
    if (value === location.query.q || (!value && !query.has("q"))) query.delete("text");
    else query.set("text", value);
    const search = query.toString();
    navigate(`${location.pathname}${search ? `?${search}` : ""}${location.hash}`, { replace: true, state: location.state });
  }

  async function listen() {
    try {
      const words = await host.listen?.("Search NoFlex");
      if (words && !destroyed && isAlive()) setText(words);
    } catch (cause) {
      if (!destroyed && isAlive()) toast(cause instanceof Error ? cause.message : String(cause), "error");
    }
  }

  let previousInput: string | undefined;
  $effect(() => {
    const value = text;
    const searchMode = mode;
    const epoch = cacheEpoch();
    retries;
    const input = JSON.stringify([value, searchMode, epoch]);
    if (input !== previousInput) {
      results = [];
      error = "";
      previousInput = input;
    }
    pending = !!value.trim();
    if (!value.trim()) return;
    let active = true;
    // Guard the input too: a reply can arrive before the next effect has cleaned up.
    const current = () => active && value === text && searchMode === mode && epoch === cacheEpoch();
    const timer = setTimeout(async () => {
      try {
        const data = await request(SEARCH, { text: value, mode: searchMode });
        if (!current()) return;
        const works = new Map<string, Work>();
        for (const { node } of data.search.edges) {
          // Ebooks have no reader on the TV.
          if (node.work && node.work.kind !== "BOOK" && !works.has(node.work.id)) works.set(node.work.id, node.work);
        }
        // Only move focus if the retry control that owns it is about to disappear.
        if (error && panel && hasFocus(panel)) keyboard?.focus();
        results = [...works.values()];
        error = "";
      } catch (cause) {
        if (current()) error = cause instanceof Error ? cause.message : String(cause);
      } finally {
        if (current()) pending = false;
      }
    }, DEBOUNCE_MS);
    return () => { active = false; clearTimeout(timer); };
  });

  $effect(() => {
    const value = text.trim();
    const epoch = cacheEpoch();
    outside = [];
    if (!value || !discovery.enabled) return;
    let active = true;
    const timer = setTimeout(() => {
      void request(DISCOVER_SEARCH, { query: value }).then((data) => {
        if (!active || epoch !== cacheEpoch()) return;
        // Films and series by turns, as relevant as the provider ranked them; the library's own are above.
        const mixed: DiscoverItem[] = [];
        for (let index = 0; index < Math.max(data.movies.items.length, data.series.items.length); index++) {
          for (const item of [data.movies.items[index], data.series.items[index]]) if (item && !item.work) mixed.push(item);
        }
        outside = mixed.slice(0, 30);
      }, () => {});
    }, DEBOUNCE_MS);
    return () => { active = false; clearTimeout(timer); };
  });
</script>

<View x={PAGE_X} width={PAGE_WIDTH} height={SCREEN.height} forwardFocus={0}
  onUp={() => { if (mic) { mic.setFocus(); return true; } }}
  onCaptureKey={(event) => keyboard?.captureKey(event)}>
  <view id="search-typing" x={browsing ? -48 : 0} y={BODY_Y} width={KEYBOARD_WIDTH} height={SCREEN.height - BODY_Y} forwardFocus={0}
    alpha={browsing ? 0 : 1} transition={richMotion() ? slide : undefined}
    onRight={() => { if (!panel || panel.skipFocus) return false; panel.setFocus(); return true; }}>
    <Keyboard bind:this={keyboard} id="search-keys" value={text} onChange={setText} onCaret={(index) => { caret = index; }} />
  </view>
  <view id="search-results" x={browsing ? 0 : KEYBOARD_WIDTH + 48} y={panelY} width={panelWidth} height={panelHeight} forwardFocus={0}
    transition={richMotion() ? slide : undefined}
    ref={(node: ElementNode) => { panel = node; }} skipFocus={!results.length && !outside.length && !error}
    onFocusChanged={(has: boolean) => { browsing = has && results.length + outside.length > 0; }}
    onLeft={() => { keyboard?.focus(); return true; }}>
    {#if outside.length && !error}
      <Column y={results.length || browsing ? 0 : 124} width={panelWidth} height={panelHeight} scroll="auto" gap={0}>
        {#if results.length}
          <view width={panelWidth} height={gridRows * ROW + 24} forwardFocus={0}>
            <WorkGrid id="search-grid" items={results} compact gap={GRID_GAP} rows={gridRows} {columns} />
          </view>
        {/if}
        <DiscoverRail id="search-outside" title="Not in your library" items={outside} width={panelWidth + 64} />
      </Column>
    {:else if results.length}
      <WorkGrid id="search-grid" items={results} compact gap={GRID_GAP} rows={3} {columns} />
    {:else if error}
      <view y={180} width={RESULTS_WIDTH} height={76} forwardFocus={0}>
        <Button id="search-retry" label={pending ? "Retrying…" : "Try again"} onPress={() => { if (!pending) retries++; }} />
      </view>
      <text fontSize={type.lead} fontWeight={weight.semibold}>Search is out of reach</text>
      <text y={58} width={RESULTS_WIDTH} contain="width" maxLines={3} fontSize={type.caption} color={color.text2}>{error}</text>
    {:else}
      <text y={24} width={RESULTS_WIDTH} contain="width" maxLines={2} fontSize={type.lead} fontWeight={weight.semibold} color={color.text3}>
        {!text.trim() ? CAN_LISTEN ? "Results show up here as you type or speak." : "Results show up here as you type."
          : pending ? "Searching…" : `No titles match “${text}”.`}
      </text>
    {/if}
  </view>
  <TextField y={56} width={FIELD_WIDTH} height={FIELD_HEIGHT} icon="magnifying-glass" fontSize={type.lead}
    value={text} {caret} placeholder="Search titles, people, moods" active={!browsing} />
  {#if CAN_LISTEN}
    <view id="search-mic" x={KEYBOARD_WIDTH - MIC} y={62} width={MIC} height={MIC} forwardFocus={0}
      ref={(node: ElementNode) => { mic = node; }} onDown={() => { keyboard?.focus(); return true; }}>
      <Button width={MIC} height={MIC} icon="microphone" label="Voice search" iconOnly onPress={() => void listen()} />
    </view>
  {/if}
</View>
