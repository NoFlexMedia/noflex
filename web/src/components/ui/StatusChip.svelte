<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script>
  import CalendarBlank from "phosphor-svelte/lib/CalendarBlank";
  import Check from "phosphor-svelte/lib/Check";
  import CheckCircle from "phosphor-svelte/lib/CheckCircle";
  import CircleDashed from "phosphor-svelte/lib/CircleDashed";
  import CircleHalf from "phosphor-svelte/lib/CircleHalf";
  import DownloadSimple from "phosphor-svelte/lib/DownloadSimple";
  import Flag from "phosphor-svelte/lib/Flag";
  import Hourglass from "phosphor-svelte/lib/Hourglass";
  import MagnifyingGlass from "phosphor-svelte/lib/MagnifyingGlass";
  import Prohibit from "phosphor-svelte/lib/Prohibit";
  import Queue from "phosphor-svelte/lib/Queue";
  import TrayArrowDown from "phosphor-svelte/lib/TrayArrowDown";
  import WarningCircle from "phosphor-svelte/lib/WarningCircle";
  import XCircle from "phosphor-svelte/lib/XCircle";
  import { reportChip, requestChip } from "$status";
  import Chip from "./Chip.svelte";

  /** The icons `$status` names. */
  const ICONS = {
    "calendar-blank": CalendarBlank, check: Check, "check-circle": CheckCircle, "circle-dashed": CircleDashed, "circle-half": CircleHalf,
    "download-simple": DownloadSimple, flag: Flag, hourglass: Hourglass, "magnifying-glass": MagnifyingGlass, prohibit: Prohibit,
    queue: Queue, "tray-arrow-down": TrayArrowDown, "warning-circle": WarningCircle, "x-circle": XCircle,
  };

  /**
   * Where a request (`request`) or a problem report (`report`, its status)
   * is, in the words every client uses. Compact shows the short label, with
   * the full one as its accessible name; `solid` sits over artwork.
   * @type {{ request?: { status: string, progress?: number | null }, report?: string, size?: "compact" | "regular", solid?: boolean, class?: string }}
   */
  let { request = undefined, report = undefined, size = "compact", solid = false, class: className = "" } = $props();
  let chip = $derived(request ? requestChip(request) : reportChip(report ?? ""));
</script>

<Chip label={size === "compact" ? chip.short : chip.label} fullLabel={chip.label} tone={chip.tone} icon={ICONS[chip.icon]}
  progress={chip.progress} {size} {solid} class={className} role="status" />
