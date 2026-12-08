<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script lang="ts">
  import { untrack } from "svelte";
  import { Column, Row } from "svelte-tv-native";
  import { useNavigate, type RouteProps } from "svelte-tv-native/primitives/router";
  import { confirm, showActions } from "$lib/actionSheet.svelte.js";
  import { titlePath } from "$lib/externalIds.js";
  import { ago } from "$lib/format.js";
  import { MY_REQUESTS } from "$lib/graphql/documents.js";
  import { request } from "$lib/graphql.svelte.js";
  import { sized } from "$lib/images.js";
  import { cancelRequest, discovery, loadRequestPrefs, requestPrefs, requestPushes, setWatchlistRequests, statusLabel } from "$lib/requests.svelte.js";
  import { mediaUrl } from "$lib/tokens.js";
  import type { MediaRequest } from "$lib/types.js";
  import Button from "$components/Button.svelte";
  import CatalogState from "$components/CatalogState.svelte";
  import StatusChip from "$components/StatusChip.svelte";
  import SettingsRow from "$components/SettingsRow.svelte";
  import ScriptText from "$components/ScriptText.svelte";
  import { chip, color, GUTTER, PAGE_WIDTH, PAGE_X, radius, SCREEN, type, weight } from "$theme";

  let {}: RouteProps = $props();
  const navigate = useNavigate();
  const OPEN = ["PENDING", "APPROVED", "SUBMITTED", "SEARCHING", "AWAITING_RELEASE", "QUEUED", "DOWNLOADING", "IMPORTING", "PARTIALLY_AVAILABLE"];
  const WIDTH = PAGE_WIDTH - GUTTER;
  const ROW = 150;
  let all = $state.raw<MediaRequest[] | null>(null);
  let error = $state("");
  let show = $state<"open" | "all">("open");
  let focusedId = $state<string | null>(null);
  const shown = $derived((all ?? []).filter((req) => show === "all" || OPEN.includes(req.status)));

  async function load() {
    try {
      all = (await request(MY_REQUESTS)).myRequests.edges.map((edge) => edge.node);
      error = "";
    } catch (cause) {
      error = cause instanceof Error ? cause.message : String(cause);
    }
  }
  // Pushed changes read the list again: a request made elsewhere, or one moving out of "open".
  $effect(() => { requestPushes(); untrack(() => void load()); });
  $effect(() => { void loadRequestPrefs(); });

  function line(req: MediaRequest) {
    const parts = [req.year, req.kind === "SERIES" ? (req.seasons.length ? `${req.seasons.length === 1 ? "Season" : "Seasons"} ${req.seasons.join(", ")}` : "All seasons") : "Film"];
    if (req.quality === "UHD") parts.push("4K");
    if (req.origin === "WATCHLIST") parts.push("From your Watchlist");
    if (!req.mine) parts.push("Someone else asked first");
    parts.push(`Asked ${ago(req.createdAt)}`);
    return parts.filter(Boolean).join(" · ");
  }

  // The administrator's word, labelled as the web and the app label it; else what the service said.
  function adminNote(req: MediaRequest) {
    if (req.decisionNote) return `${req.status === "REJECTED" ? "Why it was turned down" : "From the administrator"}: ${req.decisionNote}`;
    return req.message ?? "";
  }

  function options(req: MediaRequest) {
    const path = req.work ? `/works/${req.work.id}` : titlePath(req);
    const choices = [];
    if (path) choices.push({ value: "open", label: req.work ? "Watch in your library" : "Go to title" });
    if (req.canCancel) choices.push({ value: "withdraw", label: "Withdraw request" });
    if (!choices.length) return;
    showActions({ title: req.title, subtitle: statusLabel(req), choices, pick: (value) => {
      if (value === "open" && path) navigate(path);
      if (value === "withdraw") confirm("Withdraw your request?", `${req.title} stops being looked for. Anything already downloaded stays.`, "Withdraw", () => void cancelRequest(req));
    } });
  }
</script>

<view x={PAGE_X} width={PAGE_WIDTH} height={SCREEN.height} forwardFocus={0}>
  <text y={48} fontSize={type.heading} fontWeight={weight.bold}>My requests</text>
  <view x={-28} y={136} width={PAGE_WIDTH + 28} height={SCREEN.height - 136} clipping forwardFocus={0}>
    <Column x={28} y={28} width={WIDTH} height={SCREEN.height - 164} scroll="auto" gap={12}>
      {#if requestPrefs.watchlistAllowed}
        <SettingsRow id="requests-watchlist" width={WIDTH} label="Request what I add to my Watchlist"
          detail="Titles you add are requested for you, as if you’d asked. Taking one off withdraws its request while it still waits for approval."
          checked={requestPrefs.watchlist} onPress={() => void setWatchlistRequests(!requestPrefs.watchlist)} />
      {/if}
      <Row width={WIDTH} height={72} gap={18} scroll="none">
        <Button id="requests-open" label="On their way" primary={show === "open"} onPress={() => { show = "open"; }} />
        <Button id="requests-all" label="All" primary={show === "all"} onPress={() => { show = "all"; }} />
        {#if discovery.enabled}
          <Button id="requests-discover" label="Find more in Discover" icon="compass" onPress={() => navigate("/discover")} />
        {/if}
      </Row>
      {#if error && !all}
        <CatalogState error title="Your requests didn’t load" detail={error} action={() => void load()} />
      {:else if !all}
        {#each [0, 1, 2] as index (index)}
          <view width={WIDTH} height={ROW} borderRadius={radius.m} color={color.surface} skipFocus />
        {/each}
      {:else if !shown.length}
        <view width={WIDTH} height={260} skipFocus>
          <text y={40} width={WIDTH} contain="width" fontSize={type.title} fontWeight={weight.semibold}>{show === "open" ? "Nothing on its way" : "You haven’t asked for anything yet"}</text>
          <text y={104} width={1200} contain="width" maxLines={2} lineHeight={40} fontSize={type.body} color={color.text2}>{discovery.enabled ? "Request a film or series from its page in Discover or search, and you can follow it here until it’s ready to watch." : "Requests aren’t turned on for you on this server."}</text>
        </view>
      {:else}
        {#each shown as req (req.id)}
          {@const poster = req.posterUrl ? sized(mediaUrl(req.posterUrl), 80, 120) : undefined}
          {@const on = focusedId === req.id}
          <view id={`request-${req.id}`} width={WIDTH} height={ROW} borderRadius={radius.m} color={on ? color.light : color.surface}
            onEnter={() => { options(req); return true; }}
            onFocusChanged={(has: boolean) => { if (has) focusedId = req.id; else if (focusedId === req.id) focusedId = null; }}>
            <view x={16} y={15} width={80} height={120} borderRadius={radius.xs} color={color.surface2}>
              {#if poster}<view width={80} height={120} borderRadius={radius.xs} src={poster} />{/if}
            </view>
            <ScriptText x={124} y={20} width={WIDTH - 600} fontSize={type.lead} fontWeight={weight.semibold} color={on ? color.lightInk : color.text} text={req.title} />
            <text x={124} y={66} width={WIDTH - 600} contain="width" maxLines={1} fontSize={22} color={on ? 0x0b0c0fb3 : color.text3}>{line(req)}</text>
            {#if adminNote(req)}
              <text x={124} y={100} width={WIDTH - 600} contain="width" maxLines={1} fontSize={22} color={on ? 0x0b0c0fcc : color.text2}>{adminNote(req)}</text>
            {/if}
            <StatusChip request={req} x={WIDTH - 420} y={(ROW - chip.compact.line - 2 * chip.compact.insetY) / 2} maxWidth={400} onLight={on} />
          </view>
        {/each}
      {/if}
    </Column>
  </view>
</view>
