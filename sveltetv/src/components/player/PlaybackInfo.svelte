<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script lang="ts">
  import { onMount, untrack } from "svelte";
  import { codecName, levelName, profileName } from "$format";
  import { PLAN_LABELS } from "$player";
  import type { Playback } from "$lib/playback.svelte.js";
  import type { PlayerStats } from "$lib/player/types.js";
  import type { StreamSummary } from "$lib/types.js";
  import { poll } from "$lib/ui.svelte.js";
  import { color, radius, type, weight } from "../../theme.js";

  interface Props { x: number; y: number; playback: Playback; quality?: string; stats: () => PlayerStats | null; buffered: () => number; live: boolean }
  let { x, y, playback, quality, stats, buffered, live }: Props = $props();

  const WIDTH = 860;
  const LABEL = 170;
  const PAD = 32;
  const LINE = 36;
  const VALUE_CHARS = 54;

  let engine = $state.raw(untrack(() => stats()));
  let ahead = $state(0);
  onMount(() => poll(() => { engine = stats(); ahead = buffered(); }, 1000));

  const rate = (bps?: number | null) => bps ? `${(bps / 1e6).toFixed(1)} Mb/s` : "";
  const flow = (from: string, to: string) => from === to ? from : `${from} → ${to}`;
  const videoText = (stream: StreamSummary) => !stream.videoCodec ? "none" : [codecName(stream.videoCodec), profileName(stream.videoProfile), levelName(stream.videoCodec, stream.videoLevel), stream.width && `${stream.width}×${stream.height}`, stream.bitDepth && `${stream.bitDepth}-bit`, stream.videoRange && stream.videoRange !== "SDR" && stream.videoRange.replace(/_/g, " ")].filter(Boolean).join(" · ");
  const audioText = (stream: StreamSummary) => !stream.audioCodec ? "none" : [stream.audioCodec.toUpperCase(), stream.audioChannels && `${stream.audioChannels} ch`].filter(Boolean).join(" · ");

  const rows = $derived.by(() => {
    const decision = playback.decision;
    const list: [string, string][] = [["Mode", decision ? PLAN_LABELS[decision.plan] ?? decision.plan : live ? "Live transcode" : "—"]];
    if (decision) {
      decision.reasons.forEach((reason, index) => list.push([index ? "" : "Why", reason.description]));
      list.push(["Container", flow(decision.source.container ?? "?", decision.target.container ?? "?")]);
      list.push(["Video", flow(videoText(decision.source), videoText(decision.target))]);
      list.push(["Audio", flow(audioText(decision.source), audioText(decision.target))]);
      if (decision.encoder) list.push(["Encoder", [`${decision.encoder}${decision.hardware ? " (hardware)" : ""}`, decision.audioEncoder && `audio ${decision.audioEncoder}`, decision.tonemap && "HDR → SDR tonemap"].filter(Boolean).join(" · ")]);
      if (decision.target.bitrateBps) list.push(["Bitrate", rate(decision.target.bitrateBps)]);
    }
    if (quality) list.push(["Quality", quality]);
    if (engine) {
      list.push(["Decoded", engine.width ? `${engine.width}×${engine.height}` : "—"]);
      if (engine.decoder) list.push(["Decoder", [engine.decoder, engine.codec].filter(Boolean).join(" · ")]);
      if (engine.droppedFrames != null) list.push(["Dropped", `${engine.droppedFrames}${engine.totalFrames != null ? ` / ${engine.totalFrames}` : ""}`]);
      list.push(["Buffer", `${ahead.toFixed(1)} s`]);
      if (engine.bandwidthBps) list.push(["Bandwidth", `${rate(engine.bandwidthBps)}${engine.streamBitrateBps ? ` (stream ${rate(engine.streamBitrateBps)})` : ""}`]);
    }
    let rowY = PAD + 58;
    return list.map(([label, value]) => {
      const lines = Math.max(1, Math.min(3, Math.ceil(value.length / VALUE_CHARS)));
      const row = { label, value, lines, y: rowY };
      rowY += lines * LINE + 6;
      return row;
    });
  });
  const height = $derived.by(() => {
    const last = rows[rows.length - 1];
    return last ? last.y + last.lines * LINE + PAD - 6 : PAD * 2;
  });
</script>

<view {x} {y} width={WIDTH} {height} zIndex={2} borderRadius={radius.l} color={0x0c0e12e6} border={{ width: 2, color: color.lineStrong }} skipFocus>
  <text x={PAD} y={PAD} fontSize={type.body} fontWeight={weight.semibold}>Playback info</text>
  {#each rows as row}
    <text x={PAD} y={row.y} lineHeight={LINE} fontSize={22} color={color.text3}>{row.label}</text>
    <text x={PAD + LABEL} y={row.y} width={WIDTH - PAD * 2 - LABEL} contain="width" maxLines={row.lines} lineHeight={LINE} fontSize={22} color={color.text}>{row.value}</text>
  {/each}
</view>
