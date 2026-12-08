// SPDX-License-Identifier: AGPL-3.0-only
//
// The administration area's shared state: which section is open, the server's
// libraries, users and plugins, and the live host sample every diagnostic
// section draws from. Sections own whatever else they ask for, so it stops when
// they're closed.

import 'dart:async';
import 'dart:math' as math;

import 'package:ferry/ferry.dart';
import 'package:flutter/widgets.dart';
import 'package:phosphor_icons/phosphor_icons.dart';
import 'package:signals_flutter/signals_flutter.dart';

import '../../di.dart';
import '../../graphql/queries/__generated__/admin.req.gql.dart';
import '../../graphql/queries/__generated__/admin_status_updates.data.gql.dart';
import '../../graphql/queries/__generated__/admin_status_updates.req.gql.dart';
import '../../graphql/queries/__generated__/admin_status_updates.var.gql.dart';
import '../../graphql/queries/__generated__/admin_system_status.req.gql.dart';
import '../../graphql/queries/fragments/__generated__/system_status_fields.data.gql.dart';
import '../../graphql/query.dart';
import '../../services/graphql.dart';
import '../../services/session.dart';
import '../home/home_service.dart';

typedef SystemStatus = GSystemStatusFields;

/// Administration's sections grouped by what an administrator comes to do,
/// as the web's `GROUPS` (`AdminNav.svelte`): see what's going on, look after
/// the media, look after people, tune the machine.
enum AdminGroup {
  overview(null),
  watching('Watching'),
  media('Media'),
  people('People'),
  server('Server');

  const AdminGroup(this.label);

  /// Null for the group of Overview alone, which needs no heading.
  final String? label;

  List<AdminSection> get sections => [
    for (final section in AdminSection.values)
      if (section.group == this) section,
  ];
}

/// In the order the navigation lists them. Each name matches the web's
/// `?tab=` value, `server` being "General".
enum AdminSection {
  overview(
    AdminGroup.overview,
    'Overview',
    PhosphorIconsRegular.squaresFour,
    'What needs attention, and what’s happening now.',
  ),
  playback(
    AdminGroup.watching,
    'Now playing',
    PhosphorIconsRegular.monitorPlay,
    'Streams playing now, and where skip markers come from.',
  ),
  activity(
    AdminGroup.watching,
    'Activity',
    PhosphorIconsRegular.chartBar,
    'What’s been watched, by whom, over time.',
  ),
  reports(
    AdminGroup.watching,
    'Reports',
    PhosphorIconsRegular.flag,
    'Problems people have reported with titles.',
  ),
  libraries(
    AdminGroup.media,
    'Libraries',
    PhosphorIconsRegular.books,
    'Each library’s folders, scanning and metadata.',
  ),
  indexing(
    AdminGroup.media,
    'Scans and search',
    PhosphorIconsRegular.listMagnifyingGlass,
    'Scans, background work and the search index.',
  ),
  requests(
    AdminGroup.media,
    'Requests',
    PhosphorIconsRegular.handPointing,
    'Approvals, Discover, and the services requests go to.',
  ),
  plugins(
    AdminGroup.media,
    'Plugins',
    PhosphorIconsRegular.plug,
    'What each plugin does, its keys and connections.',
  ),
  users(
    AdminGroup.people,
    'Users',
    PhosphorIconsRegular.users,
    'Accounts, invites, restrictions and sign-ins.',
  ),
  photos(
    AdminGroup.people,
    'Photos',
    PhosphorIconsRegular.images,
    'Who keeps photos, how they’re stored, and the keys.',
  ),
  transcoding(
    AdminGroup.server,
    'Transcoding',
    PhosphorIconsRegular.filmStrip,
    'Converting video, its hardware, and optimized copies.',
  ),
  acceleration(
    AdminGroup.server,
    'Acceleration',
    PhosphorIconsRegular.graphicsCard,
    'Graphics hardware, accelerator packs, and where models run.',
  ),
  resources(
    AdminGroup.server,
    'Resources',
    PhosphorIconsRegular.gauge,
    'Load on the host, and what comes first when it’s busy.',
  ),
  server(
    AdminGroup.server,
    'General',
    PhosphorIconsRegular.gearSix,
    'Downloads, local network, storage and configuration.',
  ),
  logs(
    AdminGroup.server,
    'Logs',
    PhosphorIconsRegular.terminalWindow,
    'What the server has been saying.',
  );

  const AdminSection(this.group, this.label, this.icon, this.about);
  final AdminGroup group;
  final String label;
  final IconData icon;

  /// What it's for, under its title.
  final String about;
}

enum LiveMode {
  connecting('Connecting…', 'Waiting for the first sample.'),
  live('Live', 'Streaming over WebSocket, one sample every 2 s.'),
  polling(
    'Polling',
    'The live connection is unavailable; refreshing every 5 s.',
  ),
  offline('Offline', 'The server isn’t answering.');

  const LiveMode(this.label, this.detail);
  final String label;
  final String detail;
}

/// One reading for the sparklines.
class StatusPoint {
  const StatusPoint({
    required this.at,
    required this.cpuPercent,
    required this.memoryUsedBytes,
    required this.processCpuPercent,
    required this.serverCpuPercentOfHost,
    required this.rxBytesPerSec,
    required this.txBytesPerSec,
    required this.serverRxBytesPerSec,
    required this.serverTxBytesPerSec,
    required this.diskBytesPerSec,
    required this.serverDiskBytesPerSec,
  });

  final DateTime at;
  final double cpuPercent;
  final int memoryUsedBytes;
  final double processCpuPercent;

  /// NoFlex and its children as a share of the whole machine.
  final double serverCpuPercentOfHost;
  final double rxBytesPerSec;
  final double txBytesPerSec;

  /// NoFlex's own traffic: clients and plugins together.
  final double serverRxBytesPerSec;
  final double serverTxBytesPerSec;

  /// Reads and writes together: on the drives holding NoFlex's folders, and
  /// NoFlex's own.
  final double diskBytesPerSec;
  final double serverDiskBytesPerSec;
}

/// NoFlex and the processes it runs, as a share of the whole machine.
double serverCpuOfHost(SystemStatus status) =>
    status.process.cpuPercentOfHost +
    (status.process.childrenCpuPercent ?? 0) /
        math.max(1, status.cpu.logicalCores);

/// [history] with [point] added: in time order, and never longer than the
/// server's own window. A sample older than the newest is a duplicate delivery.
List<StatusPoint> withSample(
  List<StatusPoint> history,
  StatusPoint point, {
  int limit = 180,
}) {
  if (history.isNotEmpty && !history.last.at.isBefore(point.at)) return history;
  final kept = history.length >= limit
      ? history.sublist(history.length - limit + 1)
      : history;
  return [...kept, point];
}

/// The host sample, pushed by a subscription and, when that goes quiet behind a
/// proxy without WebSocket upgrades or a dropped socket, polled instead.
class LiveStatus {
  LiveStatus() {
    final client = getIt<GraphqlService>().client;
    _updates = Query(
      client,
      GAdminStatusUpdatesReq((b) => b..fetchPolicy = FetchPolicy.NoCache),
    );
    _stopUpdates = effect(() {
      final next = _updates.data.value?.systemStatusUpdates;
      if (next != null) untracked(() => _apply(next, LiveMode.live));
    });
    unawaited(_refresh());
    _poll = Timer.periodic(_pollEvery, (_) {
      if (DateTime.now().difference(_updatedAt) <= _staleAfter) return;
      if (mode.value == LiveMode.live) mode.value = LiveMode.polling;
      unawaited(_refresh());
    });
  }

  static const _pollEvery = Duration(seconds: 5);

  /// A pushed sample older than this means the socket has stopped delivering.
  static const _staleAfter = Duration(milliseconds: 6500);

  final status = signal<SystemStatus?>(null);
  final history = signal<List<StatusPoint>>(const []);
  final mode = signal(LiveMode.connecting);
  final error = signal<String?>(null);

  late final Query<GAdminStatusUpdatesData, GAdminStatusUpdatesVars> _updates;
  late final void Function() _stopUpdates;
  late final Timer _poll;
  var _updatedAt = DateTime.fromMillisecondsSinceEpoch(0);
  var _closed = false;

  void _apply(SystemStatus next, LiveMode via) {
    batch(() {
      status.value = next;
      mode.value = via;
      error.value = null;
      history.value = withSample(
        history.value,
        StatusPoint(
          at: next.sampledAt,
          cpuPercent: next.cpu.usagePercent,
          memoryUsedBytes: next.memory.usedBytes,
          processCpuPercent: next.process.cpuPercent,
          serverCpuPercentOfHost: serverCpuOfHost(next),
          rxBytesPerSec: next.networkTotal.rxBytesPerSec,
          txBytesPerSec: next.networkTotal.txBytesPerSec,
          serverRxBytesPerSec:
              next.serverTraffic.clients.rxBytesPerSec +
              next.serverTraffic.plugins.rxBytesPerSec,
          serverTxBytesPerSec:
              next.serverTraffic.clients.txBytesPerSec +
              next.serverTraffic.plugins.txBytesPerSec,
          diskBytesPerSec: next.diskActivity.devices.fold(
            0.0,
            (sum, d) => sum + d.readBytesPerSec + d.writeBytesPerSec,
          ),
          serverDiskBytesPerSec:
              (next.diskActivity.server?.readBytesPerSec ?? 0) +
              (next.diskActivity.server?.writeBytesPerSec ?? 0),
        ),
      );
    });
    _updatedAt = DateTime.now();
  }

  Future<void> _refresh() async {
    try {
      final data = await getIt<GraphqlService>().run(
        GAdminSystemStatusReq((b) => b..fetchPolicy = FetchPolicy.NoCache),
      );
      if (_closed) return;
      // The server's history is authoritative after a gap.
      history.value = [
        for (final sample in data.systemStatusHistory)
          StatusPoint(
            at: sample.at,
            cpuPercent: sample.cpuPercent,
            memoryUsedBytes: sample.memoryUsedBytes,
            processCpuPercent: sample.processCpuPercent,
            serverCpuPercentOfHost: sample.serverCpuPercentOfHost,
            rxBytesPerSec: sample.rxBytesPerSec,
            txBytesPerSec: sample.txBytesPerSec,
            serverRxBytesPerSec: sample.serverRxBytesPerSec,
            serverTxBytesPerSec: sample.serverTxBytesPerSec,
            diskBytesPerSec:
                sample.diskReadBytesPerSec + sample.diskWriteBytesPerSec,
            serverDiskBytesPerSec:
                sample.serverDiskReadBytesPerSec +
                sample.serverDiskWriteBytesPerSec,
          ),
      ];
      _apply(
        data.systemStatus,
        mode.value == LiveMode.live ? LiveMode.live : LiveMode.polling,
      );
    } on Exception catch (cause) {
      if (_closed) return;
      batch(() {
        error.value = cause.toString();
        if (status.value == null ||
            DateTime.now().difference(_updatedAt) > _staleAfter * 2) {
          mode.value = LiveMode.offline;
        }
      });
    }
  }

  void dispose() {
    _closed = true;
    _poll.cancel();
    _stopUpdates();
    _updates.dispose();
  }
}

class AdminController {
  final section = signal(AdminSection.overview);

  final admin = Query(
    getIt<GraphqlService>().client,
    GAdminReq((b) => b..fetchPolicy = FetchPolicy.NetworkOnly),
  );

  /// Made when a section first draws from it, as the setup guide's steps
  /// never do.
  LiveStatus get live => _live ??= LiveStatus();
  LiveStatus? _live;

  void open(AdminSection next) => section.value = next;

  /// A scan or a library change alters what every list holds.
  void libraryContentChanged() {
    unawaited(getIt<SessionService>().refreshLibraries());
    getIt<HomeService>().refresh();
  }

  void dispose() {
    admin.dispose();
    _live?.dispose();
  }
}
