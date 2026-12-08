<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script lang="ts">
  import { View } from "svelte-tv-native";
  import { SERVER_ACTIVITY, SERVER_ACTIVITY_UPDATES } from "$lib/graphql/documents.js";
  import { request } from "$lib/graphql.svelte.js";
  import type { ResultOf } from "$lib/graphql/document.js";
  import { canSubscribe, subscribe } from "$lib/live.js";
  import { player } from "$lib/playback.svelte.js";
  import { app } from "$lib/session.svelte.js";
  import { poll } from "$lib/ui.svelte.js";
  import { color, type, weight } from "$theme";

  let { open }: { open: boolean } = $props();
  type Activity = ResultOf<typeof SERVER_ACTIVITY>["serverActivity"];
  let status = $state.raw<Activity>();
  let unreachable = $state(false);
  let live = $state(false);
  let admin = $derived(!!app.viewer?.isAdmin);
  let held: Activity | undefined;

  function show(activity: Activity) {
    if (player.current) { held = activity; return; }
    status = activity;
    unreachable = false;
  }

  $effect(() => {
    if (player.current || !held) return;
    const activity = held;
    held = undefined;
    show(activity);
  });

  $effect(() => {
    if (!admin || !canSubscribe()) return;
    const stop = subscribe(SERVER_ACTIVITY_UPDATES, {}, (data) => show(data.serverActivity), (ready) => { live = ready; });
    return () => { stop(); live = false; held = undefined; };
  });

  $effect(() => {
    if (!admin || live) return;
    let active = true;
    const refresh = () => {
      if (player.current) return;
      void request(SERVER_ACTIVITY).then(
        (data) => { if (active && !live) show(data.serverActivity); },
        () => { if (active && !live && !player.current) unreachable = true; },
      );
    };
    refresh();
    const stop = poll(refresh, open ? 5000 : 30_000);
    return () => { active = false; stop(); };
  });

  let rings = $derived.by(() => {
    if (!status) return [];
    const transcoding = status.streams.filter((stream) => stream.transcoding).length;
    const playing = status.streams.length - transcoding;
    const tasks = status.tasks.some(({ run }) => run && (run.work || run.done || run.waitingSince || run.stepTotal));
    return [
      { id: "scans", active: status.scans.length, tone: color.focus, label: "Scanning" },
      { id: "transcoding", active: transcoding, tone: color.accent, label: `${transcoding} transcoding` },
      { id: "playing", active: playing, tone: color.success, label: `${playing} playing` },
      { id: "optimizing", active: status.optimizing.running, tone: color.text2, label: "Optimizing" },
      { id: "tasks", active: tasks, tone: color.text3, label: "Working" },
    ].filter(({ active }) => active);
  });
  let problem = $derived(unreachable ? "Can’t reach the server" : status?.databaseHealthy === false
    ? "Database unhealthy" : status?.pluginsPaused ? "Plugin trouble" : "");
  let tone = $derived(unreachable || status?.databaseHealthy === false ? color.danger : problem ? color.warning : color.success);
</script>

{#if admin}
  <View x={20} y={10} width={16} height={16} borderRadius={8} color={tone} skipFocus />
  {#each rings as ring, index (ring.id)}
    {@const size = 16 + (index + 1) * 12}
    <View x={28 - size / 2} y={18 - size / 2} width={size} height={size} color={color.clear}
      borderRadius={size / 2} border={{ width: 3, color: ring.tone }} skipFocus />
  {/each}
{/if}
{#if open}
  <text x={72} y={admin ? -16 : 0} width={260} contain="width" maxLines={1}
    fontSize={type.caption} fontWeight={weight.semibold} skipFocus>{app.server?.name ?? "NoFlex"}</text>
  {#if admin}
    <text x={72} y={15} width={260} contain="width" maxLines={1} fontSize={22} color={color.text3}
      skipFocus>{problem || rings.map(({ label }) => label).join(" · ") || `v${app.server?.version ?? ""}`}</text>
  {/if}
{/if}
