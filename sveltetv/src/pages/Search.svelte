<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script lang="ts">
  import { Column, hasFocus, Row, View, type ElementNode } from "svelte-tv-native";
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
  import { color, PAGE_WIDTH, PAGE_X, POSTER, SCREEN, type, weight } from "$theme";

  let { location, isAlive }: RouteProps = $props();
  const navigate = useNavigate();
  const DEBOUNCE_MS = 300;
  const FIELD_HEIGHT = 88;
  const MIC = 76;
  const MIC_GAP = 16;
  const CAN_LISTEN = !!host.listen;
  const FIELD_WIDTH = KEYBOARD_WIDTH - (CAN_LISTEN ? MIC + MIC_GAP : 0);
  const RESULTS_WIDTH = PAGE_WIDTH - KEYBOARD_WIDTH - 48;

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
  <Row y={180} width={PAGE_WIDTH} height={SCREEN.height - 180} gap={48} scroll="none">
    <Keyboard bind:this={keyboard} id="search-keys" value={text} onChange={setText} onCaret={(index) => { caret = index; }} />
    <view id="search-results" y={-124} width={RESULTS_WIDTH} height={SCREEN.height - 56} forwardFocus={0}
      ref={(node: ElementNode) => { panel = node; }} skipFocus={!results.length && !outside.length && !error}>
      {#if outside.length && !error}
        <Column y={results.length ? 0 : 124} width={RESULTS_WIDTH} height={SCREEN.height - 56} scroll="none" gap={0}>
          {#if results.length}
            <view width={RESULTS_WIDTH} height={POSTER.total + 52} forwardFocus={0}>
              <WorkGrid id="search-grid" items={results} rows={1} columns={Math.floor(RESULTS_WIDTH / (POSTER.width + 36))} />
            </view>
          {/if}
          <DiscoverRail id="search-outside" title="Not in your library" items={outside} width={RESULTS_WIDTH + 64} />
        </Column>
      {:else if results.length}
        <WorkGrid id="search-grid" items={results} columns={Math.floor(RESULTS_WIDTH / (POSTER.width + 36))} />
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
  </Row>
  <TextField y={56} width={FIELD_WIDTH} height={FIELD_HEIGHT} icon="magnifying-glass" fontSize={type.lead}
    value={text} {caret} placeholder="Search titles, people, moods" active />
  {#if CAN_LISTEN}
    <view id="search-mic" x={KEYBOARD_WIDTH - MIC} y={62} width={MIC} height={MIC} forwardFocus={0}
      ref={(node: ElementNode) => { mic = node; }} onDown={() => { keyboard?.focus(); return true; }}>
      <Button width={MIC} height={MIC} icon="microphone" label="Voice search" iconOnly onPress={() => void listen()} />
    </view>
  {/if}
</View>
