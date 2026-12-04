// SPDX-License-Identifier: AGPL-3.0-only
//
// The web's server status dot, for administrators: a dot for health, a ring per
// kind of work under way. The rings don't spin as they do on the web: anything
// moving keeps the renderer drawing every frame, which a TV pays for all evening.
// The server pushes activity when it changes, and only a change the dot shows
// reaches the renderer. While no pushes arrive (a proxy without WebSockets, a
// reconnect, tvOS) the query is polled instead, so "Can’t reach the server"
// means that failed, not that the socket blinked. Nothing changes under the player.

import { createEffect, createSignal, Index, onCleanup, Show, type Accessor } from "solid-js";
import type { NodeProps } from "@solidtv/solid";
import { SERVER_ACTIVITY, SERVER_ACTIVITY_UPDATES } from "$lib/graphql/documents.js";
import { request } from "$lib/graphql.js";
import { canSubscribe, subscribe } from "$lib/live.js";
import { player } from "$lib/playback.js";
import { app } from "$lib/session.js";
import { poll } from "$lib/ui.js";
import { color, motion, type } from "../theme.js";

const OPEN_MS = 5000;
const CLOSED_MS = 30_000;
const DOT = 16;
const RING_STEP = 12;

interface Activity {
  databaseHealthy: boolean;
  pluginsPaused: number;
  scans: { libraryId: string }[];
  streams: { id: string; transcoding: boolean }[];
  optimizing: { running: number };
  tasks: { run: { done: number; stepTotal: number | null; waitingSince: string | null; work: { id: string } | null } | null }[];
}

interface Summary { databaseHealthy: boolean; pluginsPaused: number; scans: number; transcoding: number; playing: number; optimizing: number; working: number }

// A sweep with something in hand, as opposed to one checking and finding nothing.
const working = ({ run }: Activity["tasks"][number]) => !!run && (!!run.work || run.done > 0 || !!run.waitingSince || (run.stepTotal ?? 0) > 0);

function summarize(activity: Activity): Summary {
  const transcoding = activity.streams.filter((stream) => stream.transcoding).length;
  return {
    databaseHealthy: activity.databaseHealthy,
    pluginsPaused: activity.pluginsPaused,
    scans: activity.scans.length,
    transcoding,
    playing: activity.streams.length - transcoding,
    optimizing: activity.optimizing.running,
    working: (activity.tasks ?? []).filter(working).length,
  };
}

// A push also comes for what the dot doesn't show, such as a scan's counts.
const same = (a: Summary | null, b: Summary | null) => !!a && !!b && (Object.keys(a) as (keyof Summary)[]).every((key) => a[key] === b[key]);

export default function ServerStatus(props: NodeProps & { open: Accessor<boolean> }) {
  const [status, setStatus] = createSignal<Summary | null>(null, { equals: same });
  const [unreachable, setUnreachable] = createSignal(false);
  const [live, setLive] = createSignal(false);
  const admin = () => !!app.viewer?.isAdmin;

  // Subscribed under the player too, as pushes are rare and resubscribing on every close
  // would poll while the socket reconnects; what arrives waits for the player to close.
  let held: Activity | null = null;
  const show = (activity: Activity) => {
    if (player.current) { held = activity; return; }
    setStatus(summarize(activity));
    setUnreachable(false);
  };
  createEffect(() => {
    if (player.current || !held) return;
    const activity = held;
    held = null;
    show(activity);
  });

  createEffect(() => {
    if (!admin() || !canSubscribe()) return;
    const stop = subscribe(SERVER_ACTIVITY_UPDATES, {}, (data) => show(data.serverActivity), setLive);
    onCleanup(() => { stop(); setLive(false); held = null; });
  });

  // An answer landing once pushes have resumed may be older than them.
  const tick = () => {
    if (player.current) return;
    request<{ serverActivity: Activity }>(SERVER_ACTIVITY).then(
      (data) => { if (!live()) show(data.serverActivity); },
      () => { if (!live() && !player.current) setUnreachable(true); },
    );
  };
  createEffect(() => {
    if (!admin() || live()) return;
    tick();
    onCleanup(poll(tick, props.open() ? OPEN_MS : CLOSED_MS));
  });

  const transcoding = () => status()?.transcoding ?? 0;
  const playing = () => status()?.playing ?? 0;
  const scans = () => status()?.scans ?? 0;
  const optimizing = () => status()?.optimizing ?? 0;
  const rings = () => {
    const active: { tone: number; label: string }[] = [];
    if (scans() > 0) active.push({ tone: color.focus, label: "Scanning" });
    if (transcoding() > 0) active.push({ tone: color.accent, label: `${transcoding()} transcoding` });
    if (playing() > 0) active.push({ tone: color.success, label: `${playing()} playing` });
    if (optimizing() > 0) active.push({ tone: color.text2, label: "Optimizing" });
    if ((status()?.working ?? 0) > 0) active.push({ tone: color.text3, label: "Working" });
    return active;
  };
  const problem = () => unreachable() ? "Can’t reach the server" : status()?.databaseHealthy === false ? "Database unhealthy" : (status()?.pluginsPaused ?? 0) > 0 ? "Plugin trouble" : "";
  const tone = () => (unreachable() || status()?.databaseHealthy === false ? color.danger : problem() ? color.warning : color.success);
  const summary = () => problem() || rings().map((ring) => ring.label).join(" · ") || `v${app.server?.version ?? ""}`;
  const CENTER = 36;

  return (
    <view {...props} width={360} height={72} skipFocus>
      <Show when={admin()}>
        <view x={CENTER - DOT / 2} y={CENTER - DOT / 2} width={DOT} height={DOT} borderRadius={DOT / 2} color={tone()} transition={{ color: motion.out }} />
        <Index each={rings()}>
          {(ring, index) => {
            const size = DOT + (index + 1) * RING_STEP;
            return <view x={CENTER - size / 2} y={CENTER - size / 2} width={size} height={size} borderRadius={size / 2} color={color.clear} border={{ width: 3, color: ring().tone }} />;
          }}
        </Index>
      </Show>
      <Show when={props.open()}>
        <text x={76} y={admin() ? 2 : 18} fontSize={type.caption} fontWeight={600} maxLines={1} contain="width" width={280}>{app.server?.name ?? "NoFlex"}</text>
        <Show when={admin()}>
          <text x={76} y={36} fontSize={22} color={color.text3} maxLines={1} contain="width" width={280}>{summary()}</text>
        </Show>
      </Show>
    </view>
  );
}

