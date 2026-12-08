<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script>
  import Chip from "$components/ui/Chip.svelte";
  import { liveStatus } from "./live.svelte.js";
  import { clock } from "./fmt.js";

  const LABEL = { connecting: "Connecting…", live: "Live", polling: "Polling", offline: "Offline" };
  const TONE = { connecting: "neutral", live: "success", polling: "warning", offline: "danger" };
  const DETAIL = {
    connecting: "Waiting for the first sample.",
    live: "Streaming over WebSocket, one sample every 2 s.",
    polling: "The live connection is unavailable; refreshing every 5 s.",
    offline: "The server isn’t answering.",
  };
</script>

<Chip label={LABEL[liveStatus.mode]} tone={TONE[liveStatus.mode]} size="regular" detail={liveStatus.status ? `· ${clock(liveStatus.status.sampledAt)}` : undefined}
  title={liveStatus.error || DETAIL[liveStatus.mode]} aria-live="polite">
  {#snippet leading()}{#if liveStatus.mode === "connecting"}<span class="spinner icon" aria-hidden="true"></span>{/if}{/snippet}
</Chip>
