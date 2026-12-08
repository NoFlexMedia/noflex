// SPDX-License-Identifier: AGPL-3.0-only

import 'dart:math' as math;

import 'package:material_ui/material_ui.dart';
import 'package:intl/intl.dart';
import 'package:phosphor_icons/phosphor_icons.dart';
import 'package:signals_flutter/signals_flutter.dart';

import '../../graphql/__generated__/schema.schema.gql.dart';
import '../../graphql/queries/fragments/__generated__/system_status_fields.data.gql.dart';
import '../../theme.dart';
import '../../widgets/nf_chip.dart';
import '../../widgets/nf_state.dart';
import '../account/account_widgets.dart';
import 'admin_controller.dart';
import 'admin_format.dart';
import 'admin_overview.dart';
import 'admin_widgets.dart';
import 'background_priority.dart';

/// Above normal, background work (plugin tasks, metadata and search
/// indexing) waits.
const _levels = {
  GPressureLevel.NORMAL: ('Normal', ChipTone.success),
  GPressureLevel.ELEVATED: ('Elevated', ChipTone.warning),
  GPressureLevel.CRITICAL: ('Critical', ChipTone.danger),
};

/// A level this build doesn't know reads as its name.
(String, ChipTone) _level(GPressureLevel level) =>
    _levels[level] ?? (level.name, ChipTone.neutral);

const _resources = {
  GPressureResource.CPU: 'CPU',
  GPressureResource.MEMORY: 'Memory',
  GPressureResource.DISK: 'Disk',
  GPressureResource.NETWORK: 'Network',
};

const _storageKinds = {
  'DATA': 'Data',
  'CACHE': 'Cache',
  'TRANSCODE_CACHE': 'Transcode cache',
  'IMAGE_CACHE': 'Image cache',
  'EMBED_CACHE': 'Embedding cache',
  'RECORDINGS': 'Recordings',
  'LIBRARY_ROOT': 'Library',
};

class ResourcesSection extends StatefulWidget {
  const ResourcesSection({super.key, required this.live});
  final LiveStatus live;

  @override
  State<ResourcesSection> createState() => _ResourcesSectionState();
}

class _ResourcesSectionState extends State<ResourcesSection> {
  final _showAllNics = signal(false);

  @override
  Widget build(BuildContext context) => SignalBuilder(
    builder: (context) {
      final live = widget.live;
      final status = live.status.value;
      final history = live.history.value;
      if (status == null) {
        return Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            LiveIndicator(live: live),
            const NfSkeletonRows(),
          ],
        );
      }
      final memory = status.memory;
      final limit = memory.cgroupLimitBytes ?? memory.totalBytes;
      final host = status.host;
      final process = status.process;
      final load = status.cpu.loadAverage;
      final traffic = status.serverTraffic;
      final showAll = _showAllNics.value;
      final nics = [
        for (final nic in status.network)
          if (showAll ||
              (!nic.loopback &&
                  (nic.state == 'up' ||
                      nic.rxTotalBytes > 0 ||
                      nic.txTotalBytes > 0)))
            nic,
      ];
      final hidden = status.network.length - nics.length;
      return AdminStack(
        children: [
          Wrap(
            spacing: 12,
            runSpacing: 8,
            crossAxisAlignment: WrapCrossAlignment.center,
            children: [
              LiveIndicator(live: live),
              if (status.pressure.overall == GPressureLevel.NORMAL)
                const NfChip('Pressure normal', tone: ChipTone.success),
              Text(
                '${host.hostname} · ${host.osVersion ?? host.osName} · kernel ${host.kernelVersion ?? '?'} · ${host.arch} · host up ${uptime(host.uptimeSeconds)}',
                style: NfType.caption,
              ),
            ],
          ),
          if (status.pressure.overall != GPressureLevel.NORMAL)
            _pressure(status.pressure),
          const _WhatComesFirst(),
          AdminColumns(
            children: [
              AccountPanel(
                icon: PhosphorIconsRegular.squaresFour,
                title: 'CPU',
                detail:
                    '${status.cpu.brand.isEmpty ? 'Processor' : status.cpu.brand} · ${status.cpu.physicalCores ?? '?'} cores / ${status.cpu.logicalCores} threads',
                trailingFits: true,
                trailing: _Big(percent(status.cpu.usagePercent)),
                child: AdminStack(
                  children: [
                    Sparkline(
                      values: [for (final h in history) h.cpuPercent],
                      alt: [for (final h in history) h.serverCpuPercentOfHost],
                      max: 100,
                      height: 54,
                      label:
                          "CPU usage (solid) and NoFlex's share of it (dashed)",
                    ),
                    if (load != null)
                      Facts([
                        Fact('Load 1 min', load.one.toStringAsFixed(2)),
                        Fact('5 min', load.five.toStringAsFixed(2)),
                        Fact('15 min', load.fifteen.toStringAsFixed(2)),
                      ], minWidth: 64),
                    _Cores(cores: _coresOf(status)),
                    if (status.cpu.breakdown != null)
                      Wrap(
                        spacing: 8,
                        crossAxisAlignment: WrapCrossAlignment.center,
                        children: [
                          const _Swatch(NfColors.accent),
                          Text('user', style: NfType.caption),
                          const _Swatch(NfColors.focus),
                          Text('system', style: NfType.caption),
                          const _Swatch(NfColors.warning),
                          Text('I/O wait', style: NfType.caption),
                          Text('· dashed is NoFlex', style: NfType.caption),
                          Text(
                            "· tap the bars for each thread's %",
                            style: NfType.caption,
                          ),
                        ],
                      ),
                    _cpuStats(status),
                  ],
                ),
              ),
              AccountPanel(
                icon: PhosphorIconsRegular.stack,
                title: 'Memory',
                detail: memory.cgroupLimitBytes != null
                    ? 'Container limit ${size(memory.cgroupLimitBytes)} (host ${size(memory.totalBytes)})'
                    : '${size(memory.totalBytes)} installed',
                trailingFits: true,
                trailing: _Big(percent(ratio(memory.usedBytes, limit))),
                child: AdminStack(
                  children: [
                    Sparkline(
                      values: [
                        for (final h in history) h.memoryUsedBytes.toDouble(),
                      ],
                      max: limit.toDouble(),
                      color: NfColors.focus,
                      height: 54,
                      label: 'Memory used',
                    ),
                    _BarRow(
                      'RAM',
                      Meter(
                        pct: ratio(memory.usedBytes, limit),
                        warn: 85,
                        bad: 95,
                        label: 'RAM used',
                      ),
                      '${size(memory.usedBytes)} / ${size(limit)}',
                    ),
                    _BarRow(
                      'Swap',
                      Meter(
                        pct: ratio(memory.swapUsedBytes, memory.swapTotalBytes),
                        warn: 50,
                        bad: 80,
                        label: 'Swap used',
                      ),
                      memory.swapTotalBytes > 0
                          ? '${size(memory.swapUsedBytes)} / ${size(memory.swapTotalBytes)}'
                          : 'none',
                    ),
                    Facts([
                      Fact('Available', size(memory.availableBytes)),
                      Fact('NoFlex resident', size(process.rssBytes)),
                    ]),
                  ],
                ),
              ),
              AccountPanel(
                icon: PhosphorIconsRegular.hardDrives,
                title: 'NoFlex process',
                detail:
                    'pid ${process.pid} · up ${uptime(status.server.uptimeSeconds)} · started ${relative(status.server.startedAt)}',
                trailingFits: true,
                trailing: _Big(percent(process.cpuPercent)),
                child: AdminStack(
                  children: [
                    Sparkline(
                      values: [for (final h in history) h.processCpuPercent],
                      color: NfColors.warning,
                      height: 54,
                      label: 'Server process CPU',
                    ),
                    Facts([
                      Fact(
                        'CPU of host',
                        percent(process.cpuPercentOfHost, digits: 1),
                      ),
                      Fact('Resident', size(process.rssBytes)),
                      Fact('Virtual', size(process.virtualBytes)),
                      Fact('Threads', '${process.threads ?? '—'}'),
                      Fact(
                        'Open files',
                        '${process.openFiles ?? '—'}${process.openFilesLimit != null ? ' / ${process.openFilesLimit}' : ''}',
                      ),
                      Fact('Started', stamp(status.server.startedAt)),
                    ]),
                  ],
                ),
              ),
              AccountPanel(
                icon: PhosphorIconsRegular.broadcast,
                title: 'Network',
                detail: 'Non-loopback interfaces combined.',
                trailingFits: true,
                trailing: Text(
                  '↓ ${rate(status.networkTotal.rxBytesPerSec)}\n↑ ${rate(status.networkTotal.txBytesPerSec)}',
                  textAlign: TextAlign.right,
                  style: nfText(13, weight: 700, features: NfType.tabular),
                ),
                child: AdminStack(
                  children: [
                    Sparkline(
                      values: [for (final h in history) h.rxBytesPerSec],
                      alt: [for (final h in history) h.txBytesPerSec],
                      color: NfColors.success,
                      height: 54,
                      label: 'Network receive (solid) and transmit (dashed)',
                    ),
                    Text(
                      'Solid is receive; dashed is transmit.',
                      style: NfType.caption,
                    ),
                    const Divider(height: 1, color: NfColors.line),
                    Row(
                      children: [
                        Expanded(child: Text('NoFlex', style: NfType.label)),
                        Text(
                          '↓ ${rate(traffic.clients.rxBytesPerSec + traffic.plugins.rxBytesPerSec)} · ↑ ${rate(traffic.clients.txBytesPerSec + traffic.plugins.txBytesPerSec)}',
                          style: nfText(
                            13,
                            color: NfColors.text2,
                            features: NfType.tabular,
                          ),
                        ),
                      ],
                    ),
                    Sparkline(
                      values: [for (final h in history) h.serverRxBytesPerSec],
                      alt: [for (final h in history) h.serverTxBytesPerSec],
                      color: NfColors.success,
                      height: 32,
                      label:
                          "NoFlex's own receive (solid) and transmit (dashed)",
                    ),
                    Facts([
                      Fact('To clients', rate(traffic.clients.txBytesPerSec)),
                      Fact('From clients', rate(traffic.clients.rxBytesPerSec)),
                      Fact(
                        'Plugins',
                        '↓ ${rate(traffic.plugins.rxBytesPerSec)}',
                      ),
                      Fact(
                        'Served since start',
                        size(traffic.clients.txTotalBytes),
                      ),
                      Fact('Received', size(traffic.clients.rxTotalBytes)),
                      Fact(
                        'Plugins fetched',
                        size(traffic.plugins.rxTotalBytes),
                      ),
                    ]),
                    Text(
                      "Counted on NoFlex's own connections, so it includes clients on this machine, such as a reverse proxy, which the interfaces above don't. A live TV tuner's stream and network-mounted libraries aren't counted.",
                      style: NfType.caption,
                    ),
                  ],
                ),
              ),
            ],
          ),
          AccountPanel(
            icon: PhosphorIconsRegular.broadcast,
            title: 'Interfaces',
            detail: 'Rates over the last sample interval; totals since the interface came up.',
            child: AdminStack(
              children: [
                AdminCheck(
                  label:
                      'Show all${hidden > 0 && !showAll ? ' (+$hidden)' : ''}',
                  value: showAll,
                  onChanged: (value) => _showAllNics.value = value,
                ),
                AdminTable(
                  minWidth: 760,
                  empty: 'No active interfaces.',
                  columns: const [
                    AdminCol('Interface'),
                    AdminCol('State'),
                    AdminCol('Addresses', flex: true),
                    AdminCol('↓ Receive', numeric: true),
                    AdminCol('↑ Transmit', numeric: true),
                    AdminCol('Total ↓ / ↑', numeric: true),
                    AdminCol('Errors', numeric: true),
                  ],
                  rows: [
                    for (final nic in nics)
                      [
                        cellMono(
                          nic.loopback ? '${nic.name} (loopback)' : nic.name,
                        ),
                        NfChip(
                          nic.state,
                          tone: nic.state == 'up'
                              ? ChipTone.success
                              : ChipTone.neutral,
                        ),
                        cellMono(_addresses(nic.addresses.toList())),
                        cellText(rate(nic.rxBytesPerSec)),
                        cellText(rate(nic.txBytesPerSec)),
                        cellText(
                          '${size(nic.rxTotalBytes)} / ${size(nic.txTotalBytes)}',
                        ),
                        cellText(
                          '${nic.rxErrorsTotal + nic.txErrorsTotal}',
                          color: nic.rxErrorsTotal + nic.txErrorsTotal > 0
                              ? NfColors.warning
                              : null,
                        ),
                      ],
                  ],
                ),
              ],
            ),
          ),
          _diskActivity(status.diskActivity, history),
          AccountPanel(
            icon: PhosphorIconsRegular.hardDrives,
            title: 'Disks & folders',
            detail: "Each folder NoFlex depends on, how much it holds, and the drive it's on. Sizes refresh every minute, libraries every 15.",
            child: AdminStack(
              children: [
                AdminTable(
                  minWidth: 720,
                  columns: const [
                    AdminCol('Folder', flex: true),
                    AdminCol('Size', numeric: true),
                    AdminCol('Drive', wide: true),
                  ],
                  rows: [
                    for (final location in status.storage)
                      [_folder(location), _size(location), _drive(location)],
                  ],
                ),
                Wrap(
                  spacing: 8,
                  crossAxisAlignment: WrapCrossAlignment.center,
                  children: [
                    const _Swatch(NfColors.accent),
                    Text('this folder', style: NfType.caption),
                    const SizedBox(width: 4),
                    const _Swatch(DriveMeter.other),
                    Text('everything else on the drive', style: NfType.caption),
                  ],
                ),
              ],
            ),
          ),
        ],
      );
    },
  );

  Widget _cpuStats(SystemStatus status) {
    final cores = _coresOf(status);
    final busiest = cores.isEmpty
        ? null
        : cores.reduce((a, b) => b.usagePercent > a.usagePercent ? b : a);
    final clocks = [
      for (final c in cores)
        if (c.frequencyMhz > 0) c.frequencyMhz,
    ];
    String ghz(num mhz) => (mhz / 1000).toStringAsFixed(1);
    final children = status.process.childProcesses ?? 0;
    final breakdown = status.cpu.breakdown;
    final steal = (breakdown?.stealPercent ?? 0) >= 0.5;
    return Facts([
      Fact(
        'NoFlex',
        '${percent(serverCpuOfHost(status), digits: 1)}${children > 0 ? ' · ${plural(children, 'child', 'children')}' : ''}',
      ),
      if (busiest != null)
        Fact(
          'Busiest thread',
          '#${busiest.index} · ${percent(busiest.usagePercent)}',
        ),
      if (breakdown != null)
        Fact(
          steal ? 'I/O wait · steal' : 'I/O wait',
          '${percent(breakdown.iowaitPercent, digits: 1)}${steal ? ' · ${percent(breakdown.stealPercent, digits: 1)}' : ''}',
        ),
      if (clocks.isNotEmpty)
        Fact(
          'Clock avg / max',
          '${ghz(clocks.reduce((a, b) => a + b) / clocks.length)} / ${ghz(clocks.reduce(math.max))} GHz',
        ),
    ], minWidth: 110);
  }

  Widget _diskActivity(
    GSystemStatusFields_diskActivity disks,
    List<StatusPoint> history,
  ) {
    final own = disks.server;
    final devices = disks.devices.toList();
    final total = devices.fold(
      0.0,
      (sum, d) => sum + d.readBytesPerSec + d.writeBytesPerSec,
    );
    return AccountPanel(
      icon: PhosphorIconsRegular.hardDrive,
      title: 'Disk activity',
      detail: "Reads and writes on the drives holding NoFlex's folders, and how much of it is NoFlex.",
      trailingFits: true,
      trailing: devices.isEmpty ? null : _Big(throughput(total)),
      child: devices.isEmpty && own == null
          ? Text(
              "Disk activity comes from Linux's block device counters, which this server's operating system doesn't have. Sizes and free space below still work.",
              style: NfType.caption,
            )
          : AdminStack(
              children: [
                Sparkline(
                  values: [for (final h in history) h.diskBytesPerSec],
                  alt: [for (final h in history) h.serverDiskBytesPerSec],
                  color: NfColors.focus,
                  height: 54,
                  label: "All reads and writes on these drives (solid) and NoFlex's (dashed)",
                ),
                Text(
                  'Solid is everything on these drives; dashed is NoFlex.',
                  style: NfType.caption,
                ),
                if (own != null)
                  Facts([
                    Fact('NoFlex reading', throughput(own.readBytesPerSec)),
                    Fact('NoFlex writing', throughput(own.writeBytesPerSec)),
                    Fact(
                      'Share of drive I/O',
                      total > 0
                          ? percent(
                              ratio(
                                own.readBytesPerSec + own.writeBytesPerSec,
                                total,
                              ),
                            )
                          : '—',
                    ),
                    Fact('Read since start', size(own.readTotalBytes)),
                    Fact('Written since start', size(own.writeTotalBytes)),
                  ]),
                if (devices.isNotEmpty)
                  AdminTable(
                    minWidth: 620,
                    columns: const [
                      AdminCol('Device'),
                      AdminCol('Holds', flex: true),
                      AdminCol('Read', numeric: true),
                      AdminCol('Write', numeric: true),
                      AdminCol('Busy'),
                    ],
                    rows: [
                      for (final device in devices)
                        [
                          cellMono(device.name),
                          cellMono(device.mountPoints.join(', ')),
                          cellText(throughput(device.readBytesPerSec)),
                          cellText(throughput(device.writeBytesPerSec)),
                          SizedBox(
                            width: 130,
                            child: Row(
                              children: [
                                Expanded(
                                  child: Meter(
                                    pct: device.busyPercent,
                                    warn: 70,
                                    bad: 90,
                                    thin: true,
                                    label: '${device.name} busy',
                                  ),
                                ),
                                const SizedBox(width: 8),
                                cellText(percent(device.busyPercent)),
                              ],
                            ),
                          ),
                        ],
                    ],
                  ),
                Text(
                  "NoFlex's figures include the ffmpeg it runs, but not reads the OS answered from memory. Reads from a network share count for NoFlex but appear on no drive, so its share can pass 100%.",
                  style: NfType.caption,
                ),
              ],
            ),
    );
  }

  Widget _folder(GSystemStatusFields_storage location) => Column(
    crossAxisAlignment: CrossAxisAlignment.start,
    children: [
      cellText(
        '${_storageKinds[location.kind.name] ?? location.kind.name}${location.libraryName == null ? '' : ' · ${location.libraryName}'}',
        strong: true,
      ),
      const SizedBox(height: 2),
      SelectableText(
        location.path,
        style: NfType.mono.copyWith(fontSize: 12, color: NfColors.text3),
      ),
    ],
  );

  Widget _size(GSystemStatusFields_storage location) {
    final bytes = location.contentBytes;
    if (bytes == null) {
      return cellText(
        location.exists && location.error == null ? 'Measuring…' : '—',
        color: NfColors.text3,
      );
    }
    final count = location.contentFiles ?? 0;
    final files =
        '${NumberFormat.decimalPattern().format(count)} ${count == 1 ? 'file' : 'files'}';
    final value = Column(
      crossAxisAlignment: CrossAxisAlignment.end,
      children: [
        Text(
          '${location.contentComplete ? '' : '≥ '}${size(bytes)}',
          style: nfText(14, weight: 650, features: NfType.tabular),
        ),
        Text(
          location.contentComplete ? files : 'stopped at $files',
          style: NfType.caption,
        ),
      ],
    );
    final at = location.contentMeasuredAt;
    return at == null
        ? value
        : Tooltip(message: 'Measured ${stamp(at)}', child: value);
  }

  Widget _drive(GSystemStatusFields_storage location) {
    final error = location.error;
    if (error != null) {
      final library = location.kind == GStorageLocationKind.LIBRARY_ROOT;
      return Tooltip(
        message: error,
        child: NfChip(
          location.exists
              ? 'Error'
              : library
              ? 'Missing'
              : 'Not created',
          tone: location.exists || library ? ChipTone.danger : ChipTone.neutral,
        ),
      );
    }
    if ((location.totalBytes ?? 0) <= 0) {
      return cellText('—', color: NfColors.text3);
    }
    final used = ratio(location.usedBytes, location.totalBytes);
    final mine = ratio(location.contentBytes, location.totalBytes);
    return SizedBox(
      width: 240,
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          DriveMeter(
            used: used,
            mine: mine,
            label:
                '${location.mountPoint ?? location.path}: ${percent(used)} used, this folder ${percent(mine, digits: 1)}',
          ),
          const SizedBox(height: 6),
          Text(
            '${location.mountPoint ?? '?'} · ${location.fileSystem ?? '?'} · ${size(location.availableBytes)} free of ${size(location.totalBytes)}',
            maxLines: 1,
            overflow: TextOverflow.ellipsis,
            style: NfType.caption,
          ),
        ],
      ),
    );
  }

  String _addresses(List<String> addresses) {
    if (addresses.isEmpty) return '—';
    final shown = addresses.take(2).join(', ');
    return addresses.length > 2 ? '$shown +${addresses.length - 2}' : shown;
  }
}

/// How long background work waits for a busy host, chosen here.
class _WhatComesFirst extends StatelessWidget {
  const _WhatComesFirst();

  @override
  Widget build(BuildContext context) => const AccountPanel(
    icon: PhosphorIconsRegular.listNumbers,
    title: 'What comes first',
    detail: backgroundPriorityAbout,
    child: BackgroundPriority(),
  );
}

Widget _pressure(GSystemStatusFields_pressure pressure) => AccountPanel(
  icon: PhosphorIconsRegular.gauge,
  title: 'Pressure ${_level(pressure.overall).$1.toLowerCase()}',
  detail:
      "Since ${relative(pressure.since)}. Plugin tasks, metadata and search indexing wait for it to ease; playback, searches and sign-ins don't.",
  child: AdminStack(
    gap: 8,
    children: [
      for (final reason in pressure.reasons)
        Wrap(
          spacing: 10,
          runSpacing: 6,
          crossAxisAlignment: WrapCrossAlignment.center,
          children: [
            NfChip(
              '${_resources[reason.resource]} · ${_level(reason.level).$1.toLowerCase()}',
              tone: _level(reason.level).$2,
            ),
            Text(reason.detail, style: NfType.small),
          ],
        ),
    ],
  ),
);

class _Swatch extends StatelessWidget {
  const _Swatch(this.color);
  final Color color;

  @override
  Widget build(BuildContext context) => Container(
    width: 10,
    height: 10,
    decoration: BoxDecoration(
      color: color,
      borderRadius: BorderRadius.circular(3),
    ),
  );
}

class _Big extends StatelessWidget {
  const _Big(this.value);
  final String value;

  @override
  Widget build(BuildContext context) => Text(
    value,
    style: nfText(
      22,
      weight: 700,
      letterSpacing: -0.5,
      features: NfType.tabular,
    ),
  );
}

class _BarRow extends StatelessWidget {
  const _BarRow(this.label, this.meter, this.value);
  final String label;
  final Widget meter;
  final String value;

  @override
  Widget build(BuildContext context) => Row(
    children: [
      SizedBox(
        width: 44,
        child: Text(label, style: nfText(13, color: NfColors.text2)),
      ),
      Expanded(child: meter),
      const SizedBox(width: 12),
      Text(value, style: NfType.caption),
    ],
  );
}

/// Even rows: up to 16 bars per row, so 32 threads read as two clean rows.
String _coreTip(GSystemStatusFields_cpu_cores core) {
  final b = core.breakdown;
  final split = b == null
      ? ''
      : ' (user ${percent(b.userPercent)}, system ${percent(b.systemPercent)}, I/O wait ${percent(b.iowaitPercent)})';
  return 'Thread ${core.index}: ${percent(core.usagePercent)}$split at ${core.frequencyMhz} MHz';
}

/// A list typed as the fragment's, not as the operation's that filled it. Pushed
/// status reifies a subscription's subclass, whose `reduce` refuses a callback
/// typed for the fragment, and Resources drew only that error.
List<GSystemStatusFields_cpu_cores> _coresOf(SystemStatus status) =>
    List.of(status.cpu.cores);

/// One bar per thread, numbered. Hovering shows each one's % in place of its
/// number, and a tap keeps them shown.
class _Cores extends StatefulWidget {
  const _Cores({required this.cores});
  final List<GSystemStatusFields_cpu_cores> cores;

  @override
  State<_Cores> createState() => _CoresState();
}

class _CoresState extends State<_Cores> {
  final _hovered = signal(false);
  final _pinned = signal(false);

  @override
  Widget build(BuildContext context) => MouseRegion(
    onEnter: (_) => _hovered.value = true,
    onExit: (_) => _hovered.value = false,
    child: GestureDetector(
      behavior: HitTestBehavior.opaque,
      onTap: () => _pinned.value = !_pinned.value,
      child: SignalBuilder(
        builder: (context) => _bars(_hovered.value || _pinned.value),
      ),
    ),
  );

  Widget _bars(bool percents) => LayoutBuilder(
    builder: (context, constraints) {
      final cores = widget.cores;
      final perRow = cores.length.clamp(1, 16);
      const gap = 3.0;
      final width = (constraints.maxWidth - gap * (perRow - 1)) / perRow;
      return Wrap(
        spacing: gap,
        runSpacing: 4,
        children: [
          for (final core in cores)
            Tooltip(
              message: _coreTip(core),
              child: SizedBox(
                width: width,
                child: Column(
                  children: [
                    Container(
                      height: 44,
                      alignment: Alignment.bottomCenter,
                      decoration: BoxDecoration(
                        color: NfColors.surface2,
                        borderRadius: BorderRadius.circular(4),
                      ),
                      clipBehavior: Clip.antiAlias,
                      child: core.breakdown == null
                          ? FractionallySizedBox(
                              heightFactor:
                                  core.usagePercent.clamp(2, 100) / 100,
                              widthFactor: 1,
                              child: DecoratedBox(
                                decoration: BoxDecoration(
                                  color: core.usagePercent >= 85
                                      ? NfColors.warning
                                      : NfColors.accent,
                                  borderRadius: BorderRadius.circular(3),
                                ),
                              ),
                            )
                          : Column(
                              mainAxisAlignment: MainAxisAlignment.end,
                              children: [
                                for (final (pct, color) in [
                                  (
                                    core.breakdown!.iowaitPercent,
                                    NfColors.warning,
                                  ),
                                  (
                                    core.breakdown!.systemPercent,
                                    NfColors.focus,
                                  ),
                                  (
                                    core.breakdown!.userPercent,
                                    NfColors.accent,
                                  ),
                                ])
                                  Container(
                                    height: 44 * pct.clamp(0, 100) / 100,
                                    color: color,
                                  ),
                              ],
                            ),
                    ),
                    const SizedBox(height: 3),
                    Text(
                      percents
                          ? '${core.usagePercent.round()}'
                          : '${core.index}',
                      style: nfText(
                        9,
                        color: !percents
                            ? NfColors.text3
                            : core.usagePercent >= 85
                            ? NfColors.warning
                            : NfColors.text2,
                        features: NfType.tabular,
                      ),
                    ),
                  ],
                ),
              ),
            ),
        ],
      );
    },
  );
}
