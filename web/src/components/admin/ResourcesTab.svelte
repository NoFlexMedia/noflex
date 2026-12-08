<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script>
  import Broadcast from "phosphor-svelte/lib/Broadcast";
  import Gauge from "phosphor-svelte/lib/Gauge";
  import HardDrive from "phosphor-svelte/lib/HardDrive";
  import HardDrives from "phosphor-svelte/lib/HardDrives";
  import ListNumbers from "phosphor-svelte/lib/ListNumbers";
  import SquaresFour from "phosphor-svelte/lib/SquaresFour";
  import Stack from "phosphor-svelte/lib/Stack";
  import { ago } from "$components/account/relative.js";
  import Chip from "$components/ui/Chip.svelte";
  import BackgroundPriority from "./BackgroundPriority.svelte";
  import LiveBadge from "./status/LiveBadge.svelte";
  import Meter from "./status/Meter.svelte";
  import Num from "./status/Num.svelte";
  import Spark from "./status/Spark.svelte";
  import { chipTone, percent, rate, ratio, size, stamp, throughput, tone, uptime } from "./status/fmt.js";
  import { liveStatus, useLiveStatus } from "./status/live.svelte.js";

  $effect(() => useLiveStatus());

  let s = $derived(liveStatus.status);
  let history = $derived(liveStatus.history);
  let showAllNics = $state(false);
  /** Every thread's % in place of its number; hovering shows them too. */
  let pinCorePercents = $state(false);
  let nics = $derived((s?.network ?? []).filter((nic) => showAllNics || (!nic.loopback && (nic.state === "up" || nic.rxTotalBytes > 0 || nic.txTotalBytes > 0))));
  let hiddenNics = $derived((s?.network.length ?? 0) - nics.length);

  let traffic = $derived(s?.serverTraffic);
  /** NoFlex and the ffmpeg it runs, as a share of the whole machine. */
  let ownCpu = $derived(s ? s.process.cpuPercentOfHost + (s.process.childrenCpuPercent ?? 0) / Math.max(1, s.cpu.logicalCores) : 0);
  let busiest = $derived(s?.cpu.cores.reduce((top, core) => (!top || core.usagePercent > top.usagePercent ? core : top), null));
  let clocks = $derived((s?.cpu.cores ?? []).map((c) => c.frequencyMhz).filter((f) => f > 0));
  const ghz = (mhz) => (mhz / 1000).toFixed(1);
  const coreTitle = (core) => {
    const b = core.breakdown;
    const split = b ? ` (user ${percent(b.userPercent)}, system ${percent(b.systemPercent)}, I/O wait ${percent(b.iowaitPercent)})` : "";
    return `Thread ${core.index}: ${percent(core.usagePercent)}${split} at ${core.frequencyMhz} MHz`;
  };
  let disks = $derived(s?.diskActivity);
  let diskTotal = $derived((disks?.devices ?? []).reduce((sum, d) => sum + d.readBytesPerSec + d.writeBytesPerSec, 0));
  let ownDisk = $derived(disks?.server ? disks.server.readBytesPerSec + disks.server.writeBytesPerSec : null);

  /** The drive's other contents, then this folder's share of them, each as a percentage of the drive. */
  function drive(location) {
    const used = ratio(location.usedBytes, location.totalBytes);
    return { used, mine: Math.min(used, ratio(location.contentBytes, location.totalBytes)) };
  }
  const files = (n) => `${n.toLocaleString()} ${n === 1 ? "file" : "files"}`;

  /** Above normal, background work (plugin tasks, metadata and search indexing) waits. */
  const LEVEL = { NORMAL: { label: "Normal", tone: "ok" }, ELEVATED: { label: "Elevated", tone: "warn" }, CRITICAL: { label: "Critical", tone: "bad" } };
  let pressure = $derived(s?.pressure);
  let strained = $derived(pressure && pressure.overall !== "NORMAL");

  const RESOURCE = { CPU: "CPU", MEMORY: "Memory", DISK: "Disk", NETWORK: "Network" };
  const KIND = { DATA: "Data", CACHE: "Cache", TRANSCODE_CACHE: "Transcode cache", IMAGE_CACHE: "Image cache", EMBED_CACHE: "Embedding cache", RECORDINGS: "Recordings", LIBRARY_ROOT: "Library" };
  const memLimit = (m) => m.cgroupLimitBytes ?? m.totalBytes;
</script>

{#snippet level(value)}{#if value !== "NORMAL"} <Chip label={LEVEL[value].label} tone={chipTone(LEVEL[value].tone)} class="level" />{/if}{/snippet}

<div class="diag">
  <div class="diag-bar">
    <LiveBadge />
    {#if pressure && !strained}<Chip label="Pressure normal" tone="success" title="Background work runs: plugin tasks, metadata and search indexing." />{/if}
    {#if s}<span class="meta">{s.host.hostname} · {s.host.osVersion ?? s.host.osName} · kernel {s.host.kernelVersion ?? "?"} · {s.host.arch} · host up {uptime(s.host.uptimeSeconds)}</span>{/if}
  </div>

  <section class="panel dense">
    <header class="panel-head">
      <span class="panel-icon"><ListNumbers size={18} /></span>
      <div><h2>What comes first</h2><p>Playback, pages and uploads never wait. This is how long background work waits for a busy host before running anyway.</p></div>
    </header>
    <BackgroundPriority />
  </section>

  {#if !s}
    <div class="diag-cols">{#each Array(4) as _}<div class="panel skeleton tall"></div>{/each}</div>
  {:else}
    {#if strained}
      <section class="panel dense pressure {LEVEL[pressure.overall].tone}" aria-live="polite">
        <header class="panel-head">
          <span class="panel-icon"><Gauge size={18} /></span>
          <div class="grow">
            <h2>Pressure {LEVEL[pressure.overall].label.toLowerCase()}</h2>
            <p>Since {ago(pressure.since)}. Plugin tasks, metadata and search indexing wait for it to ease; playback, searches and sign-ins don't.</p>
          </div>
        </header>
        <ul class="reasons">
          {#each pressure.reasons as reason (reason.resource)}
            <li><Chip label="{RESOURCE[reason.resource]} · {LEVEL[reason.level].label.toLowerCase()}" tone={chipTone(LEVEL[reason.level].tone)} /><span>{reason.detail}</span></li>
          {/each}
        </ul>
      </section>
    {/if}
    <div class="diag-cols">
      <section class="panel dense">
        <header class="panel-head">
          <span class="panel-icon"><SquaresFour size={18} /></span>
          <div class="grow"><h2>CPU{@render level(pressure.cpu)}</h2><p class="ellipsis">{s.cpu.brand || "Processor"} · {s.cpu.physicalCores ?? "?"} cores / {s.cpu.logicalCores} threads</p></div>
          <span class="big tabular"><Num value={s.cpu.usagePercent} format={(n) => percent(n)} /></span>
        </header>
        <div class="spark-lg"><Spark values={history.map((h) => h.cpuPercent)} alt={history.map((h) => h.serverCpuPercentOfHost)} max={100} label="CPU usage (solid) and NoFlex's share of it (dashed)" /></div>
        {#if s.cpu.loadAverage}
          <dl class="kv load">
            <div><dt>Load 1 min</dt><dd><Num value={s.cpu.loadAverage.one} format={(n) => n.toFixed(2)} /></dd></div>
            <div><dt>5 min</dt><dd><Num value={s.cpu.loadAverage.five} format={(n) => n.toFixed(2)} /></dd></div>
            <div><dt>15 min</dt><dd><Num value={s.cpu.loadAverage.fifteen} format={(n) => n.toFixed(2)} /></dd></div>
          </dl>
        {/if}
        <button type="button" class="cores" class:pinned={pinCorePercents} aria-pressed={pinCorePercents} aria-label="Usage of each thread. Press to keep percentages shown." style:--cols={Math.min(16, Math.max(1, s.cpu.cores.length))} onclick={() => (pinCorePercents = !pinCorePercents)}>
          {#each s.cpu.cores as core (core.index)}
            <span class="core" title={coreTitle(core)}>
              {#if core.breakdown}
                {@const b = core.breakdown}
                <span class="bar stacked">
                  <span class="user" style:height="{b.userPercent}%"></span>
                  <span class="system" style:height="{b.systemPercent}%"></span>
                  <span class="iowait" style:height="{b.iowaitPercent}%"></span>
                </span>
              {:else}
                <span class="bar"><span style:height="{Math.max(2, core.usagePercent)}%" class:hot={core.usagePercent >= 85}></span></span>
              {/if}
              <small class="tabular"><span class="idx">{core.index}</span><span class="pct" class:hot={core.usagePercent >= 85}>{Math.round(core.usagePercent)}</span></small>
            </span>
          {/each}
        </button>
        <p class="legend cpu-legend">{#if s.cpu.breakdown}<span class="pair"><span class="swatch user"></span>user</span> <span class="pair"><span class="swatch system"></span>system</span> <span class="pair"><span class="swatch iowait"></span>I/O wait</span> <span class="pair"><span class="key own"></span>NoFlex</span>{/if}<span class="hint">{pinCorePercents ? "showing % · tap to show threads" : "hover or tap for each thread's %"}</span></p>
        <dl class="kv cpu-stats">
          <div><dt>NoFlex</dt><dd><Num value={ownCpu} format={(n) => percent(n, 1)} />{#if s.process.childProcesses}<small> · {s.process.childProcesses} {s.process.childProcesses === 1 ? "child" : "children"}</small>{/if}</dd></div>
          {#if busiest}<div><dt>Busiest thread</dt><dd>#{busiest.index} · {percent(busiest.usagePercent)}</dd></div>{/if}
          {#if s.cpu.breakdown}<div><dt>{s.cpu.breakdown.stealPercent >= 0.5 ? "I/O wait · steal" : "I/O wait"}</dt><dd>{percent(s.cpu.breakdown.iowaitPercent, 1)}{s.cpu.breakdown.stealPercent >= 0.5 ? ` · ${percent(s.cpu.breakdown.stealPercent, 1)}` : ""}</dd></div>{/if}
          {#if clocks.length}<div><dt>Clock avg / max</dt><dd>{ghz(clocks.reduce((a, b) => a + b, 0) / clocks.length)} / {ghz(Math.max(...clocks))} GHz</dd></div>{/if}
        </dl>
      </section>

      <section class="panel dense">
        <header class="panel-head">
          <span class="panel-icon"><Stack size={18} /></span>
          <div class="grow"><h2>Memory{@render level(pressure.memory)}</h2><p>{s.memory.cgroupLimitBytes ? `Container limit ${size(s.memory.cgroupLimitBytes)} (host ${size(s.memory.totalBytes)})` : `${size(s.memory.totalBytes)} installed`}</p></div>
          <span class="big tabular"><Num value={ratio(s.memory.usedBytes, memLimit(s.memory))} format={(n) => percent(n)} /></span>
        </header>
        <div class="spark-lg"><Spark values={history.map((h) => h.memoryUsedBytes)} max={memLimit(s.memory)} tone="blue" label="Memory used" /></div>
        <div class="bars">
          <div class="bar-row"><span>RAM</span><Meter pct={ratio(s.memory.usedBytes, memLimit(s.memory))} warn={85} bad={95} label="RAM used" /><span class="tabular"><Num value={s.memory.usedBytes} format={(n) => size(n)} /> / {size(memLimit(s.memory))}</span></div>
          <div class="bar-row"><span>Swap</span><Meter pct={ratio(s.memory.swapUsedBytes, s.memory.swapTotalBytes)} warn={50} bad={80} label="Swap used" /><span class="tabular">{s.memory.swapTotalBytes ? `${size(s.memory.swapUsedBytes)} / ${size(s.memory.swapTotalBytes)}` : "none"}</span></div>
        </div>
        <dl class="kv">
          <div><dt>Available</dt><dd><Num value={s.memory.availableBytes} format={(n) => size(n)} /></dd></div>
          <div><dt>NoFlex resident</dt><dd><Num value={s.process.rssBytes} format={(n) => size(n)} /></dd></div>
        </dl>
      </section>

      <section class="panel dense">
        <header class="panel-head">
          <span class="panel-icon"><HardDrives size={18} /></span>
          <div class="grow"><h2>NoFlex process</h2><p>pid {s.process.pid} · up {uptime(s.server.uptimeSeconds)} · started {ago(s.server.startedAt)}</p></div>
          <span class="big tabular"><Num value={s.process.cpuPercent} format={(n) => percent(n)} /></span>
        </header>
        <div class="spark-lg"><Spark values={history.map((h) => h.processCpuPercent)} tone="warn" label="Server process CPU" /></div>
        <dl class="kv">
          <div><dt>CPU of host</dt><dd><Num value={s.process.cpuPercentOfHost} format={(n) => percent(n, 1)} /></dd></div>
          <div><dt>Resident</dt><dd><Num value={s.process.rssBytes} format={(n) => size(n)} /></dd></div>
          <div><dt>Virtual</dt><dd>{size(s.process.virtualBytes)}</dd></div>
          <div><dt>Threads</dt><dd>{s.process.threads ?? "—"}</dd></div>
          <div><dt>Open files</dt><dd>{s.process.openFiles ?? "—"}{s.process.openFilesLimit ? ` / ${s.process.openFilesLimit}` : ""}</dd></div>
          <div><dt>Started</dt><dd>{stamp(s.server.startedAt)}</dd></div>
        </dl>
      </section>

      <section class="panel dense">
        <header class="panel-head">
          <span class="panel-icon"><Broadcast size={18} /></span>
          <div><h2>Network{@render level(pressure.network)}</h2><p>Non-loopback interfaces combined.</p></div>
          <span class="spacer"></span>
          <span class="big tabular small-big rates"><span>↓ <Num value={s.networkTotal.rxBytesPerSec} format={rate} /></span><span>↑ <Num value={s.networkTotal.txBytesPerSec} format={rate} /></span></span>
        </header>
        <div class="spark-lg"><Spark values={history.map((h) => h.rxBytesPerSec)} alt={history.map((h) => h.txBytesPerSec)} tone="green" label="Network receive (solid) and transmit (dashed)" /></div>
        <p class="legend"><span class="pair"><span class="key rx"></span>receive</span> <span class="pair"><span class="key tx"></span>transmit</span></p>
        <div class="sub-head own-head">
          <h3>NoFlex</h3>
          <span class="tabular own-rate">↓ <Num value={traffic.clients.rxBytesPerSec + traffic.plugins.rxBytesPerSec} format={rate} /> · ↑ <Num value={traffic.clients.txBytesPerSec + traffic.plugins.txBytesPerSec} format={rate} /></span>
        </div>
        <div class="spark-sm"><Spark values={history.map((h) => h.serverRxBytesPerSec)} alt={history.map((h) => h.serverTxBytesPerSec)} tone="green" label="NoFlex's own receive (solid) and transmit (dashed)" /></div>
        <dl class="kv own">
          <div><dt>To clients</dt><dd><Num value={traffic.clients.txBytesPerSec} format={rate} /></dd></div>
          <div><dt>From clients</dt><dd><Num value={traffic.clients.rxBytesPerSec} format={rate} /></dd></div>
          <div><dt>Plugins</dt><dd>↓ <Num value={traffic.plugins.rxBytesPerSec} format={rate} /></dd></div>
          <div><dt>Served since start</dt><dd>{size(traffic.clients.txTotalBytes)}</dd></div>
          <div><dt>Received</dt><dd>{size(traffic.clients.rxTotalBytes)}</dd></div>
          <div><dt>Plugins fetched</dt><dd>{size(traffic.plugins.rxTotalBytes)}</dd></div>
        </dl>
        <p class="note">Counted on NoFlex's own connections, so it includes clients on this machine, such as a reverse proxy, which the interfaces above don't. A live TV tuner's stream and network-mounted libraries aren't counted.</p>
      </section>
    </div>

    <section class="panel dense">
      <header class="panel-head">
        <span class="panel-icon"><Broadcast size={18} /></span>
        <div><h2>Interfaces</h2><p>Rates over the last sample interval; totals since the interface came up.</p></div>
        <span class="spacer"></span>
        <label class="check"><input type="checkbox" bind:checked={showAllNics} />Show all{hiddenNics && !showAllNics ? ` (+${hiddenNics})` : ""}</label>
      </header>
      <div class="dtable-wrap">
        <table class="dtable cards nics">
          <thead><tr><th scope="col">Interface</th><th scope="col">State</th><th scope="col">Addresses</th><th scope="col" class="num">↓ Receive</th><th scope="col" class="num">↑ Transmit</th><th scope="col" class="num">Total ↓ / ↑</th><th scope="col" class="num">Errors</th></tr></thead>
          <tbody>
            {#each nics as nic (nic.name)}
              <tr class:dim={nic.state === "down"}>
                <td class="strong mono span-2">{nic.name}{#if nic.loopback} <span class="faint">(loopback)</span>{/if}</td>
                <td class="end"><Chip label={nic.state} tone={nic.state === "up" ? "success" : "neutral"} /></td>
                <td class="mono addr span-all">{nic.addresses.slice(0, 2).join(", ") || "—"}{nic.addresses.length > 2 ? ` +${nic.addresses.length - 2}` : ""}</td>
                <td class="num" data-label="↓ Receive"><Num value={nic.rxBytesPerSec} format={rate} /></td>
                <td class="num" data-label="↑ Transmit"><Num value={nic.txBytesPerSec} format={rate} /></td>
                <td class="num span-2" data-label="Total ↓ / ↑">{size(nic.rxTotalBytes)} / {size(nic.txTotalBytes)}</td>
                <td class="num" data-label="Errors" class:warn-text={nic.rxErrorsTotal + nic.txErrorsTotal > 0}>{nic.rxErrorsTotal + nic.txErrorsTotal}</td>
              </tr>
            {:else}
              <tr><td colspan="7" class="faint span-all">No active interfaces.</td></tr>
            {/each}
          </tbody>
        </table>
      </div>
    </section>

    <section class="panel dense">
      <header class="panel-head">
        <span class="panel-icon"><HardDrive size={18} /></span>
        <div><h2>Disk activity{@render level(pressure.disk)}</h2><p>Reads and writes on the drives holding NoFlex's folders, and how much of it is NoFlex.</p></div>
        <span class="spacer"></span>
        {#if disks.devices.length}<span class="big tabular small-big"><Num value={diskTotal} format={throughput} /></span>{/if}
      </header>
      {#if !disks.devices.length && !disks.server}
        <p class="faint">Disk activity comes from Linux's block device counters, which this server's operating system doesn't have. Sizes and free space below still work.</p>
      {:else}
        <div class="spark-lg"><Spark values={history.map((h) => h.diskReadBytesPerSec + h.diskWriteBytesPerSec)} alt={history.map((h) => h.serverDiskReadBytesPerSec + h.serverDiskWriteBytesPerSec)} tone="blue" label="All reads and writes on these drives (solid) and NoFlex's (dashed)" /></div>
        <p class="legend"><span class="pair"><span class="key all"></span>everything on these drives</span> <span class="pair"><span class="key own"></span>NoFlex</span></p>
        {#if disks.server}
          <dl class="kv own disk-own">
            <div><dt>NoFlex reading</dt><dd><Num value={disks.server.readBytesPerSec} format={throughput} /></dd></div>
            <div><dt>NoFlex writing</dt><dd><Num value={disks.server.writeBytesPerSec} format={throughput} /></dd></div>
            <div><dt>Share of drive I/O</dt><dd>{diskTotal > 0 ? percent(ratio(ownDisk, diskTotal)) : "—"}</dd></div>
            <div><dt>Read since start</dt><dd>{size(disks.server.readTotalBytes)}</dd></div>
            <div><dt>Written since start</dt><dd>{size(disks.server.writeTotalBytes)}</dd></div>
          </dl>
        {/if}
        {#if disks.devices.length}
          <div class="dtable-wrap">
            <table class="dtable cards">
              <thead><tr><th scope="col">Device</th><th scope="col">Holds</th><th scope="col" class="num">Read</th><th scope="col" class="num">Write</th><th scope="col" class="usage-col">Busy</th></tr></thead>
              <tbody>
                {#each disks.devices as device (device.name)}
                  <tr>
                    <td class="strong mono nowrap">{device.name}</td>
                    <td class="mono wrap span-2 end">{device.mountPoints.join(", ")}</td>
                    <td class="num" data-label="Read"><Num value={device.readBytesPerSec} format={throughput} /></td>
                    <td class="num" data-label="Write"><Num value={device.writeBytesPerSec} format={throughput} /></td>
                    <td class="usage-col" data-label="Busy"><div class="usage"><Meter pct={device.busyPercent} thin warn={70} bad={90} label="{device.name} busy" /><span class="tabular">{percent(device.busyPercent)}</span></div></td>
                  </tr>
                {/each}
              </tbody>
            </table>
          </div>
        {/if}
        <p class="note">NoFlex's figures include the ffmpeg it runs, but not reads the OS answered from memory. Reads from a network share count for NoFlex but appear on no drive, so its share can pass 100%.</p>
      {/if}
    </section>

    <section class="panel dense">
      <header class="panel-head">
        <span class="panel-icon"><HardDrives size={18} /></span>
        <div class="grow"><h2>Disks & folders</h2><p>Each folder NoFlex depends on, how much it holds, and the drive it's on. Sizes refresh every minute, libraries every 15.</p></div>
      </header>
      <div class="dtable-wrap">
        <table class="dtable cards folders">
          <thead><tr><th scope="col">Folder</th><th scope="col" class="num">Size</th><th scope="col" class="drive-col">Drive</th></tr></thead>
          <tbody>
            {#each s.storage as location, index (`${location.kind}\0${location.path}\0${index}`)}
              {@const bar = drive(location)}
              <tr>
                <td class="folder">
                  <span><strong>{KIND[location.kind] ?? location.kind}</strong>{#if location.libraryName}<span class="faint">{` · ${location.libraryName}`}</span>{/if}</span>
                  <span class="mono path">{location.path}</span>
                </td>
                <td class="num size">
                  {#if location.contentBytes != null}
                    <span class="size-value" title={location.contentMeasuredAt ? `Measured ${stamp(location.contentMeasuredAt)}` : undefined}>{location.contentComplete ? "" : "≥ "}{size(location.contentBytes)}</span>
                    <small>{location.contentComplete ? files(location.contentFiles ?? 0) : `stopped at ${files(location.contentFiles ?? 0)}`}</small>
                  {:else if location.exists && !location.error}
                    <span class="faint">Measuring…</span>
                  {:else}
                    <span class="faint">—</span>
                  {/if}
                </td>
                <td class="drive-col span-all">
                  {#if location.error}
                    <Chip label={location.exists ? "Error" : location.kind === "LIBRARY_ROOT" ? "Missing" : "Not created"} tone={location.exists || location.kind === "LIBRARY_ROOT" ? "danger" : "neutral"} title={location.error} />
                  {:else if location.totalBytes}
                    <div class="drive-bar {tone(bar.used)}" role="meter" aria-valuemin="0" aria-valuemax="100" aria-valuenow={Math.round(bar.used)} aria-label="{location.mountPoint ?? location.path}: {percent(bar.used)} used, this folder {percent(bar.mine, 1)}">
                      <span class="other" style:width="{bar.used}%"></span>
                      <span class="mine" style:width="{bar.mine}%"></span>
                    </div>
                    <small class="drive-meta"><span class="mono">{location.mountPoint ?? "?"}</span> · {location.fileSystem ?? "?"} · {size(location.availableBytes)} free of {size(location.totalBytes)}</small>
                  {:else}
                    <span class="faint">—</span>
                  {/if}
                </td>
              </tr>
            {/each}
          </tbody>
        </table>
      </div>
      <p class="legend drive-legend"><span class="pair"><span class="swatch mine"></span>this folder</span> <span class="pair"><span class="swatch other"></span>everything else on the drive</span></p>
    </section>
  {/if}
</div>

<style>
  .tall { height: 240px; }
  .grow { flex: 1; min-width: 0; }
  .ellipsis { overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .big { font-size: 1.5rem; font-weight: 700; letter-spacing: -0.02em; white-space: nowrap; min-width: 4.5ch; text-align: right; }
  .small-big { font-size: 0.95rem; line-height: 1.35; min-width: 11ch; }
  .spark-lg { height: 54px; margin: -4px 0 14px; }
  .spark-lg :global(.spark) { height: 54px; }
  .load { margin-bottom: 14px; grid-template-columns: repeat(3, minmax(0, 1fr)); }
  /* Even rows: up to 16 bars per row, so 32 threads read as two clean rows. */
  .cores { display: grid; grid-template-columns: repeat(var(--cols, 16), minmax(0, 1fr)); gap: 4px 3px; width: 100%; padding: 0; border: 0; background: none; color: inherit; font: inherit; text-align: inherit; cursor: pointer; }
  .core small .pct { display: none; color: var(--text-2); }
  .core small .pct.hot { color: var(--warning); }
  .cores:hover .core small .idx, .cores.pinned .core small .idx { display: none; }
  .cores:hover .core small .pct, .cores.pinned .core small .pct { display: inline; }
  .cpu-legend .hint { margin-left: auto; font-size: 0.74rem; }
  .core { display: grid; gap: 3px; justify-items: center; min-width: 0; }
  .core .bar { position: relative; width: 100%; height: 44px; border-radius: 4px; background: rgb(255 255 255 / 0.06); overflow: hidden; }
  .core .bar span { position: absolute; inset: auto 0 0; background: var(--accent); border-radius: 3px; transition: height 600ms var(--ease-out); }
  .core .bar span.hot { background: var(--warning); }
  .core small { font-size: 0.6rem; color: var(--text-3); }
  .core .bar.stacked { display: flex; flex-direction: column-reverse; }
  .core .bar.stacked span { position: static; flex: none; border-radius: 0; }
  .core .bar.stacked .user, .swatch.user { background: var(--accent); }
  .core .bar.stacked .system, .swatch.system { background: var(--focus); }
  .core .bar.stacked .iowait, .swatch.iowait { background: var(--warning); }
  .cpu-legend { margin-top: 10px; }
  .cpu-stats { margin-top: 12px; grid-template-columns: repeat(4, minmax(0, 1fr)); gap: 10px 16px; }
  .cpu-stats dd small { color: var(--text-3); font-weight: 450; }
  .bars { display: grid; gap: 12px; margin-bottom: 16px; }
  .bar-row { display: grid; grid-template-columns: 44px 1fr auto; align-items: center; gap: 12px; font-size: 0.84rem; color: var(--text-2); }
  .bar-row > span:last-child { min-width: 15ch; text-align: right; color: var(--text-3); }
  .legend { display: flex; flex-wrap: wrap; align-items: center; gap: 4px 8px; font-size: 0.78rem; color: var(--text-3); }
  .pair { display: inline-flex; align-items: center; gap: 8px; white-space: nowrap; }
  .rates { display: grid; }
  .key { width: 16px; height: 0; border-top: 2px solid var(--success); }
  .key.tx { border-top: 2px dashed var(--focus); margin-left: 8px; }
  .addr { max-width: 280px; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .key.all { border-top: 2px solid var(--focus); }
  .key.own { border-top: 2px dashed var(--focus); margin-left: 8px; opacity: 0.7; }
  .disk-own { margin: 14px 0; grid-template-columns: repeat(auto-fill, minmax(min(100%, 150px), 1fr)); }
  .usage-col { min-width: 140px; }
  .usage { display: grid; grid-template-columns: 1fr 4ch; align-items: center; gap: 8px; }
  .usage span { text-align: right; font-size: 0.8rem; }
  .spark-sm { height: 32px; margin: 0 0 12px; }
  .spark-sm :global(.spark) { height: 32px; }
  .own-head { justify-content: space-between; margin-top: 16px; padding-top: 14px; border-top: 1px solid var(--line); }
  .own-rate { font-size: 0.84rem; color: var(--text-2); }
  .own { grid-template-columns: repeat(3, minmax(0, 1fr)); }
  .note { margin-top: 12px; font-size: 0.76rem; color: var(--text-3); }
  .folder { display: grid; gap: 2px; min-width: 200px; }
  .folder .path { color: var(--text-3); overflow-wrap: anywhere; }
  .size { width: 1%; }
  .size-value { display: block; color: var(--text); font-size: 0.95rem; font-weight: 650; }
  .size small, .drive-meta { display: block; font-size: 0.74rem; color: var(--text-3); }
  .drive-col { width: 34%; min-width: 220px; }
  .drive-bar { position: relative; height: 6px; margin-bottom: 6px; border-radius: 99px; background: rgb(255 255 255 / 0.08); overflow: hidden; }
  .drive-bar span { position: absolute; inset: 0 auto 0 0; border-radius: inherit; transition: width 600ms var(--ease-out), background var(--t); }
  .drive-bar .other, .swatch.other { background: rgb(255 255 255 / 0.24); }
  .drive-bar.warn .other { background: var(--warning); }
  .drive-bar.bad .other { background: var(--danger); }
  .drive-bar .mine, .swatch.mine { background: var(--accent); }
  .drive-meta { white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
  .drive-legend { margin-top: 10px; }
  .swatch { width: 10px; height: 10px; border-radius: 3px; }
  .swatch.other { margin-left: 8px; }
  .warn-text { color: var(--warning) !important; }
  .pressure.warn { border-color: rgb(255 193 100 / 0.35); }
  .pressure.bad { border-color: var(--danger); }
  .reasons { display: grid; gap: 8px; margin: 0; padding: 0; list-style: none; font-size: 0.84rem; color: var(--text-2); }
  .reasons li { display: flex; flex-wrap: wrap; align-items: center; gap: 6px 10px; }
  h2 :global(.level) { margin-left: 8px; vertical-align: 2px; }
  @media (max-width: 560px) { .bar-row { grid-template-columns: 40px 1fr; } .bar-row > span:last-child { grid-column: 2; text-align: left; } .own, .cpu-stats { grid-template-columns: repeat(2, minmax(0, 1fr)); } .folder, .size, .drive-col, .usage-col { min-width: 0; width: auto; } .dtable.cards.folders tr { grid-template-columns: minmax(0, 1fr) auto; } .dtable.cards.folders td.size { text-align: right; overflow-wrap: normal; } .dtable.cards.folders td.folder { display: grid; } .nics .addr { max-width: none; } .rates { display: flex; gap: 14px; } .spacer + .big { text-align: left; } }
</style>
