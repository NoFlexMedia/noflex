// SPDX-License-Identifier: AGPL-3.0-only
//
// The bell and what it lists: requests approved, turned down, ready to
// watch, titles the watchlist couldn't request, problem reports commented
// on, resolved or reopened, or, for an administrator, requests waiting for a
// decision and new reports. The count is pushed; the list is read
// when it's opened, and again as the count moves.

import 'dart:async';

import 'package:built_collection/built_collection.dart';
import 'package:ferry/ferry.dart';
import 'package:material_ui/material_ui.dart';
import 'package:phosphor_icons/phosphor_icons.dart';
import 'package:signals_flutter/signals_flutter.dart';

import '../../di.dart';
import '../../graphql/__generated__/schema.schema.gql.dart';
import '../../graphql/queries/__generated__/mark_notifications_read.req.gql.dart';
import '../../graphql/queries/__generated__/notifications.data.gql.dart';
import '../../graphql/queries/__generated__/notifications.req.gql.dart';
import '../../services/graphql.dart';
import '../../services/nav_service.dart';
import '../../services/session.dart';
import '../../services/toast_service.dart';
import '../../theme.dart';
import '../../utils/format.dart';
import '../../widgets/nf_button.dart';
import '../../widgets/nf_chip.dart';
import '../../widgets/nf_state.dart';
import '../../widgets/rollout.dart';
import '../../widgets/work_card.dart';
import '../admin/admin_controller.dart';
import '../admin/admin_screen.dart';
import '../admin/admin_widgets.dart';
import '../reports/report_view.dart';
import 'discover_screen.dart';
import 'my_requests.dart';
import 'requests.dart';

typedef _Note = GNotificationsData_notifications_nodes;

/// The bell, with how many are unread.
class NotificationBell extends SignalWidget {
  const NotificationBell({super.key, this.size = 40});
  final double size;

  @override
  Widget build(BuildContext context) {
    final count = getIt<RequestsService>().unread.data.value ?? 0;
    final still = MediaQuery.disableAnimationsOf(context);
    return Tooltip(
      message: 'Notifications',
      child: Semantics(
        button: true,
        label: count > 0 ? 'Notifications, $count unread' : 'Notifications',
        excludeSemantics: true,
        // The count sits outside the ink's circular clip, which would cut it.
        child: Stack(
          clipBehavior: Clip.none,
          children: [
            Material(
              color: Colors.transparent,
              shape: const CircleBorder(),
              clipBehavior: Clip.antiAlias,
              child: InkWell(
                onTap: () => unawaited(openNotifications()),
                child: SizedBox.square(
                  dimension: size,
                  child: Center(
                    child: Icon(
                      count > 0
                          ? PhosphorIconsFill.bell
                          : PhosphorIconsRegular.bell,
                      size: size * 0.5,
                      color: NfColors.text,
                    ),
                  ),
                ),
              ),
            ),
            if (count > 0)
              // From the icon's middle outward, so it sits on the bell's
              // shoulder and grows away from it.
              Positioned(
                left: size * 0.5 + 1,
                bottom: size * 0.5 + 1,
                child: IgnorePointer(
                  child: TweenAnimationBuilder<double>(
                    key: ValueKey(count),
                    tween: Tween(begin: still ? 1 : 0.4, end: 1),
                    duration: still ? Duration.zero : NfMotion.slow,
                    curve: NfMotion.spring,
                    builder: (_, scale, child) =>
                        Transform.scale(scale: scale, child: child),
                    child: NfBadge(count, label: '$count unread'),
                  ),
                ),
              ),
          ],
        ),
      ),
    );
  }
}

Future<void> openNotifications() =>
    getIt<NavService>().openSheet<void>((_) => const _NotificationsPanel());

class _NotificationsPanel extends StatefulWidget {
  const _NotificationsPanel();

  @override
  State<_NotificationsPanel> createState() => _NotificationsPanelState();
}

class _NotificationsPanelState extends State<_NotificationsPanel> {
  final _items = signal<List<_Note>?>(null);
  final _error = signal<String?>(null);
  final _read = signal<Set<String>>(const {});
  late final void Function() _stop;

  @override
  void initState() {
    super.initState();
    // Each change of the count while it's open reads the list again, so a new
    // one shows at once.
    _stop = effect(() {
      getIt<RequestsService>().unread.data.value;
      untracked(() => unawaited(_load()));
    });
  }

  @override
  void dispose() {
    _stop();
    super.dispose();
  }

  Future<void> _load() async {
    try {
      final data = await getIt<GraphqlService>().run(
        GNotificationsReq((b) => b..fetchPolicy = FetchPolicy.NetworkOnly),
      );
      if (!mounted) return;
      batch(() {
        _items.value = data.notifications.nodes.toList();
        _error.value = null;
      });
    } on Exception catch (cause) {
      if (mounted) _error.value = cause.toString();
    }
  }

  Future<void> _markRead(List<String> ids) async {
    _read.value = {
      ..._read.value,
      ...(ids.isEmpty ? (_items.value ?? []).map((n) => n.id) : ids),
    };
    final done = await getIt<ToastService>().attempt(
      () => getIt<GraphqlService>().run(
        GMarkNotificationsReadReq((b) => b.vars.ids = ListBuilder(ids)),
      ),
    );
    if (done != null) getIt<RequestsService>().unread.refetch();
  }

  /// Where a notification leads: the title once it plays, else the request.
  void _follow(_Note note) {
    if (note.readAt == null) unawaited(_markRead([note.id]));
    Navigator.of(context).pop();
    final nav = getIt<NavService>();
    final admin = getIt<SessionService>().viewer.value?.isAdmin ?? false;
    final ready =
        note.kind == GNotificationKind.REQUEST_AVAILABLE ||
        note.kind == GNotificationKind.REQUEST_PARTIALLY_AVAILABLE;
    if (note.workId case final work? when ready) {
      openWorkById(work);
    } else if (note.kind == GNotificationKind.REQUEST_PENDING && admin) {
      nav.open(
        NavPlace.administration,
        const AdminScreen(initial: AdminSection.requests),
        fresh: true,
      );
    } else if (note.reportId case final report?) {
      // An administrator works on it from Reports; anyone else follows its
      // thread.
      if (admin) {
        nav.open(
          NavPlace.administration,
          const AdminScreen(initial: AdminSection.reports),
          fresh: true,
        );
      }
      unawaited(openReportDetail(report));
    } else if (note.requestId case final request?) {
      unawaited(nav.push(MyRequestsScreen(focus: request)));
    } else if (note.kind == GNotificationKind.WATCHLIST_NOT_REQUESTED) {
      // It has no request; the title waits on the watchlist.
      unawaited(nav.push(const WatchlistScreen()));
    } else if (note.workId case final work?) {
      openWorkById(work);
    }
  }

  @override
  Widget build(BuildContext context) => SignalBuilder(
    builder: (context) {
      final items = _items.value;
      final read = _read.value;
      bool unread(_Note note) => note.readAt == null && !read.contains(note.id);
      final Widget body;
      if (items == null && _error.value != null) {
        body = Notice('Notifications didn’t load. ${_error.value}');
      } else if (items == null) {
        body = const NfSkeletonRows(count: 3, height: 52);
      } else if (items.isEmpty) {
        body = const NfState(
          icon: PhosphorIconsRegular.bellSimpleZ,
          title: 'Nothing yet',
          message: 'You’ll hear here when something you asked for is approved or ready to watch, or a problem you reported is looked at.',
        );
      } else {
        body = Rollout(
          child: Column(
            children: [
              for (final (index, note) in items.indexed)
                RolloutItem(
                  index: index,
                  child: _Row(
                    note: note,
                    unread: unread(note),
                    onTap: () => _follow(note),
                  ),
                ),
            ],
          ),
        );
      }
      return AdminSheet(
        title: 'Notifications',
        footer: [
          if (items?.any(unread) ?? false)
            NfButton(
              label: 'Mark all as read',
              style: NfButtonStyle.ghost,
              size: NfButtonSize.small,
              onPressed: () => unawaited(_markRead(const [])),
            ),
          NfButton(
            label: 'Done',
            size: NfButtonSize.small,
            onPressed: () => Navigator.of(context).pop(),
          ),
        ],
        child: body,
      );
    },
  );
}

class _Row extends StatelessWidget {
  const _Row({required this.note, required this.unread, required this.onTap});

  final _Note note;
  final bool unread;
  final VoidCallback onTap;

  @override
  Widget build(BuildContext context) {
    final (icon, tone) = switch (note.kind) {
      GNotificationKind.REQUEST_AVAILABLE ||
      GNotificationKind.REQUEST_PARTIALLY_AVAILABLE => (
        PhosphorIconsBold.checkCircle,
        ChipTone.success,
      ),
      GNotificationKind.REQUEST_APPROVED => (
        PhosphorIconsBold.checkCircle,
        ChipTone.progress,
      ),
      GNotificationKind.REQUEST_REJECTED => (
        PhosphorIconsBold.prohibit,
        ChipTone.danger,
      ),
      GNotificationKind.REQUEST_FAILED => (
        PhosphorIconsBold.warning,
        ChipTone.danger,
      ),
      GNotificationKind.REQUEST_PENDING => (
        PhosphorIconsBold.hourglass,
        ChipTone.warning,
      ),
      GNotificationKind.REQUEST_CHANGED => (
        PhosphorIconsBold.pencilSimple,
        ChipTone.progress,
      ),
      GNotificationKind.REPORT_CREATED => (
        PhosphorIconsBold.flag,
        ChipTone.warning,
      ),
      GNotificationKind.REPORT_COMMENTED => (
        PhosphorIconsBold.chatCircle,
        ChipTone.progress,
      ),
      GNotificationKind.REPORT_RESOLVED => (
        PhosphorIconsBold.checkCircle,
        ChipTone.success,
      ),
      GNotificationKind.REPORT_REOPENED => (
        PhosphorIconsBold.arrowCounterClockwise,
        ChipTone.warning,
      ),
      // Quiet: the title is still on the watchlist, nothing failed.
      GNotificationKind.WATCHLIST_NOT_REQUESTED => (
        PhosphorIconsBold.bookmarkSimple,
        ChipTone.neutral,
      ),
      _ => (PhosphorIconsBold.bell, ChipTone.neutral),
    };
    final color = switch (tone) {
      ChipTone.success => NfColors.success,
      ChipTone.progress => NfColors.accent,
      ChipTone.danger => NfColors.danger,
      ChipTone.warning => NfColors.warning,
      ChipTone.neutral => NfColors.text2,
    };
    return InkWell(
      borderRadius: BorderRadius.circular(NfRadii.m),
      onTap: onTap,
      child: Padding(
        padding: const EdgeInsets.symmetric(vertical: 10, horizontal: 4),
        child: Row(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            Container(
              width: 30,
              height: 30,
              decoration: BoxDecoration(
                color: color.withValues(alpha: 0.14),
                shape: BoxShape.circle,
              ),
              child: Icon(icon, size: 15, color: color),
            ),
            const SizedBox(width: 12),
            Expanded(
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.start,
                children: [
                  Text(
                    note.title,
                    style: nfText(
                      14,
                      weight: unread ? 650 : 500,
                      color: unread ? NfColors.text : NfColors.text2,
                    ),
                  ),
                  if (note.body case final body?)
                    Text(body, style: NfType.small),
                  const SizedBox(height: 2),
                  Text(ago(note.createdAt), style: NfType.caption),
                ],
              ),
            ),
            if (unread)
              Container(
                margin: const EdgeInsets.only(top: 6, left: 8),
                width: 8,
                height: 8,
                decoration: const BoxDecoration(
                  color: NfColors.accent,
                  shape: BoxShape.circle,
                ),
              ),
          ],
        ),
      ),
    );
  }
}
