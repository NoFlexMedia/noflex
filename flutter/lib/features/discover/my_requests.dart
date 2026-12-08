// SPDX-License-Identifier: AGPL-3.0-only
//
// Requests as their requester follows them, live: under You → Requests, and
// a page of their own from Discover. The card is administrators' too.

import 'dart:async';

import 'package:built_collection/built_collection.dart';
import 'package:ferry/ferry.dart';
import 'package:material_ui/material_ui.dart';
import 'package:phosphor_icons/phosphor_icons.dart';
import 'package:signals_flutter/signals_flutter.dart';

import '../../di.dart';
import '../../graphql/__generated__/schema.schema.gql.dart';
import '../../graphql/queries/__generated__/my_requests.req.gql.dart';
import '../../graphql/queries/fragments/__generated__/admin_request_fields.data.gql.dart';
import '../../graphql/queries/fragments/__generated__/request_fields.data.gql.dart';
import '../../graphql/query.dart';
import '../../layout/window.dart';
import '../../models/work.dart';
import '../../services/graphql.dart';
import '../../theme.dart';
import '../../utils/format.dart';
import '../../utils/images.dart';
import '../../widgets/artwork.dart';
import '../../widgets/nf_button.dart';
import '../../widgets/nf_chip.dart';
import '../../widgets/nf_state.dart';
import '../../widgets/rollout.dart';
import '../../widgets/user_avatar.dart';
import '../../widgets/work_card.dart';
import '../admin/admin_widgets.dart';
import '../browse/work_browser.dart';
import 'discover_screen.dart';
import 'discover_widgets.dart';
import 'requests.dart';

const _actions = {
  'created': 'Requested',
  'mirrored': 'Requested in the service',
  'approved': 'Approved',
  'rejected': 'Rejected',
  'submitted': 'Sent to the service',
  'status': 'Moved on',
  'cancelled': 'Withdrawn',
  'retried': 'Tried again',
  'joined': 'Someone else asked too',
  'left': 'Someone stopped asking',
  'merged': 'Joined an open request for it',
  'commented': 'Note added',
  'available': 'Ready to watch',
  'failed': 'Failed',
};

const _fields = {
  GRequestField.QUALITY: 'Quality',
  GRequestField.SEASONS: 'Seasons',
  GRequestField.MONITOR_FUTURE: 'Future seasons',
  GRequestField.SERVICE: 'Service',
  GRequestField.SEARCH_NOW: 'Search at once',
};

/// One line of what an edit changed: `Quality: Standard → 4K`. A service's
/// own option goes by what the service called it.
String changeLine(GRequestFields_history_changes change) =>
    '${_fields[change.field] ?? change.label ?? change.key ?? 'Option'}: '
    '${change.from ?? 'Default'} → ${change.to ?? 'Default'}';

/// Where a request is being fetched and how, as the service names its own
/// options; the plugin's name when nothing was chosen.
String acquisitionSummary(GAdminRequestFields_acquisition acquisition) {
  final chosen = [
    for (final option in acquisition.options)
      if (option.Gvalues.isNotEmpty)
        '${option.label}: '
            '${(option.labels.length == option.Gvalues.length ? option.labels : option.Gvalues).join(', ')}',
  ];
  return chosen.isEmpty
      ? acquisition.pluginName ?? acquisition.pluginId
      : chosen.join(' · ');
}

/// How the viewer came to follow a request, on its card.
String askedLabel({
  required bool mine,
  required bool onBehalf,
  required GRequestOrigin origin,
}) {
  if (!mine) return 'You asked too';
  if (onBehalf) return 'Requested for you by an administrator';
  if (origin == GRequestOrigin.WATCHLIST) return 'From your Watchlist';
  return 'You asked';
}

/// A `created` event by someone other than its requester: an administrator
/// who asked for them. Null for one the requester made themselves.
String? createdForLabel({
  required String? actor,
  required String? requester,
  required String? requesterName,
  Map<String, String> names = const {},
}) {
  if (actor == null || requester == null || actor == requester) return null;
  return 'Requested by ${names[actor] ?? 'an administrator'} '
      'for ${requesterName ?? names[requester] ?? 'someone'}';
}

String _eta(int? seconds) {
  if (seconds == null) return '';
  if (seconds < 90) return 'under 2 min left';
  if (seconds < 3600) return '${(seconds / 60).round()} min left';
  return '${(seconds / 360).round() / 10} h left';
}

/// One request as its requester or an administrator follows it. [admin]
/// shows who asked and where it's acquired; [actions] replaces Withdraw.
class RequestCard extends StatelessWidget {
  const RequestCard({
    super.key,
    required this.request,
    this.admin = false,
    this.focused = false,
    this.actions,
    this.names = const {},
  });

  final GRequestFields request;
  final bool admin;
  final bool focused;
  final List<Widget> Function(GRequestFields request)? actions;

  /// Users' names by id, for who acted on it.
  final Map<String, String> names;

  void _open() {
    final work = request.work;
    if (work != null) {
      openWorkById(work.id);
      return;
    }
    openDiscovered(
      Discovered(
        kind: request.kind,
        title: request.title,
        year: request.year,
        externalIds: externalIdsOf(request.externalIds),
        posterUrl: request.posterUrl,
      ),
    );
  }

  @override
  Widget build(BuildContext context) {
    final request = this.request;
    final requests = getIt<RequestsService>();
    final series = request.kind == GWorkKind.SERIES;
    final seasons = request.seasons.toList();
    final scope = !series
        ? ''
        : '${seasons.isEmpty
                  ? 'All seasons'
                  : seasons.length == 1
                  ? 'Season ${seasons.first}'
                  : 'Seasons ${seasons.join(', ')}'}'
              '${request.monitorFuture ? ', and seasons to come' : ''}';
    final downloads = [
      for (final download in request.downloads)
        if (!download.failed || request.status == GRequestStatus.FAILED)
          download,
    ];
    final showDownloads =
        downloads.isNotEmpty &&
        const {
          GRequestStatus.DOWNLOADING,
          GRequestStatus.QUEUED,
          GRequestStatus.IMPORTING,
          GRequestStatus.PARTIALLY_AVAILABLE,
        }.contains(request.status);
    final adminFields = request is GAdminRequestFields ? request : null;
    final who = adminFields?.requestedBy?.name ?? adminFields?.requestedByName;
    final madeBy =
        adminFields?.madeBy?.name ??
        (request.onBehalf ? 'An administrator' : null);
    final upstream = request.origin == GRequestOrigin.UPSTREAM;
    final watchlist = request.origin == GRequestOrigin.WATCHLIST;
    final message = request.message;
    final acquisition = adminFields?.acquisition;
    final compact = context.windowClass.isCompact;
    return AnimatedContainer(
      duration: MediaQuery.disableAnimationsOf(context)
          ? Duration.zero
          : NfMotion.slow,
      decoration: BoxDecoration(
        color: NfColors.surface,
        borderRadius: BorderRadius.circular(NfRadii.l),
        border: Border.all(color: focused ? NfColors.accent : NfColors.line),
      ),
      padding: const EdgeInsets.all(14),
      child: Row(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          InkWell(
            borderRadius: BorderRadius.circular(NfRadii.s),
            onTap: _open,
            child: SizedBox(
              width: compact ? 52 : 72,
              child: AspectRatio(
                aspectRatio: 2 / 3,
                child: Artwork(
                  work: WorkSummary(
                    id: 'request:${request.id}',
                    kind: request.kind.name,
                    libraryId: '',
                    title: request.title,
                    images: [
                      if (request.posterUrl case final url?)
                        ArtImage('PRIMARY', url),
                    ],
                  ),
                  radius: NfRadii.s,
                ),
              ),
            ),
          ),
          const SizedBox(width: 14),
          Expanded(
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [
                Wrap(
                  spacing: 10,
                  runSpacing: 6,
                  crossAxisAlignment: WrapCrossAlignment.center,
                  alignment: WrapAlignment.spaceBetween,
                  children: [
                    InkWell(
                      onTap: _open,
                      child: Text.rich(
                        TextSpan(
                          text: request.title,
                          style: nfText(15.5, weight: 650),
                          children: [
                            if (request.year != null)
                              TextSpan(
                                text: '  ${request.year}',
                                style: nfText(14, color: NfColors.text3),
                              ),
                          ],
                        ),
                      ),
                    ),
                    NfStatusChip.request(
                      request.status.name,
                      progress: request.progress,
                    ),
                  ],
                ),
                const SizedBox(height: 3),
                Text(
                  [
                    series ? 'Series' : 'Film',
                    if (request.quality == GRequestQuality.UHD) '4K',
                    if (scope.isNotEmpty) scope,
                  ].join(' · '),
                  style: NfType.caption,
                ),
                const SizedBox(height: 6),
                if (admin && (who != null || upstream))
                  Row(
                    children: [
                      if (adminFields?.requestedBy case final user?) ...[
                        UserAvatar(
                          name: user.name,
                          avatarUrl: user.avatarUrl,
                          size: 20,
                        ),
                        const SizedBox(width: 7),
                      ],
                      Expanded(
                        child: Text(
                          [
                            '${madeBy != null ? '$madeBy for ' : ''}'
                                '${who ?? 'Someone'}',
                            if (upstream)
                              'in the service'
                            else if (watchlist)
                              'from their Watchlist',
                            if (request.alsoRequestedBy > 0)
                              'and ${request.alsoRequestedBy} more',
                            ago(request.createdAt),
                          ].join(' · '),
                          style: NfType.small,
                        ),
                      ),
                    ],
                  )
                else
                  Text(
                    '${askedLabel(mine: request.mine, onBehalf: request.onBehalf, origin: request.origin)} ${ago(request.createdAt)}'
                    '${!admin && request.alsoRequestedBy > 0 ? ' · ${request.alsoRequestedBy} ${request.alsoRequestedBy == 1 ? 'other wants' : 'others want'} it too' : ''}',
                    style: NfType.caption,
                  ),
                if (request.comment case final comment?) ...[
                  const SizedBox(height: 8),
                  Row(
                    crossAxisAlignment: CrossAxisAlignment.start,
                    children: [
                      const Padding(
                        padding: EdgeInsets.only(top: 2),
                        child: Icon(
                          PhosphorIconsRegular.chatText,
                          size: 14,
                          color: NfColors.text3,
                        ),
                      ),
                      const SizedBox(width: 6),
                      Expanded(
                        child: Text(
                          '“$comment”',
                          style: nfText(
                            13,
                            color: NfColors.text2,
                            fontStyle: FontStyle.italic,
                          ),
                        ),
                      ),
                    ],
                  ),
                ],
                if (request.decisionNote case final note?) ...[
                  const SizedBox(height: 8),
                  Container(
                    width: double.infinity,
                    padding: const EdgeInsets.all(10),
                    decoration: BoxDecoration(
                      color: NfColors.surface2,
                      borderRadius: BorderRadius.circular(NfRadii.s),
                    ),
                    child: Text.rich(
                      TextSpan(
                        children: [
                          TextSpan(
                            text: request.status == GRequestStatus.REJECTED
                                ? 'Why it was turned down\n'
                                : 'From the administrator\n',
                            style: nfText(
                              12,
                              weight: 600,
                              color: NfColors.text3,
                            ),
                          ),
                          TextSpan(text: note, style: NfType.small),
                        ],
                      ),
                    ),
                  ),
                ],
                if (message != null &&
                    const {
                      GRequestStatus.FAILED,
                      GRequestStatus.AWAITING_RELEASE,
                      GRequestStatus.SEARCHING,
                    }.contains(request.status)) ...[
                  const SizedBox(height: 8),
                  Text(
                    message,
                    style: nfText(
                      13,
                      color: request.status == GRequestStatus.FAILED
                          ? NfColors.danger
                          : NfColors.text2,
                    ),
                  ),
                ],
                if (showDownloads) ...[
                  const SizedBox(height: 10),
                  for (final download in downloads.take(4))
                    Padding(
                      padding: const EdgeInsets.only(bottom: 8),
                      child: Column(
                        crossAxisAlignment: CrossAxisAlignment.start,
                        children: [
                          Text(
                            '${download.season != null ? 'S${download.season}${download.episode != null ? 'E${download.episode}' : ''} · ' : ''}${download.title}',
                            maxLines: 1,
                            overflow: TextOverflow.ellipsis,
                            style: nfText(12.5, color: NfColors.text2),
                          ),
                          const SizedBox(height: 4),
                          NfProgressBar(value: download.progress, height: 3),
                          const SizedBox(height: 3),
                          Text(
                            [
                              '${(download.progress * 100).round()}%'
                                  '${download.sizeBytes != null ? ' of ${bytes(download.sizeBytes)}' : ''}',
                              if (_eta(download.etaSeconds).isNotEmpty)
                                _eta(download.etaSeconds),
                            ].join(' · '),
                            style: NfType.caption,
                          ),
                        ],
                      ),
                    ),
                  if (downloads.length > 4)
                    Text(
                      'and ${downloads.length - 4} more',
                      style: NfType.caption,
                    ),
                ],
                if (acquisition != null) ...[
                  const SizedBox(height: 8),
                  Text(
                    [
                      acquisitionSummary(acquisition),
                      if (acquisition.attempts > 1)
                        '${acquisition.attempts} attempts',
                      if (acquisition.lastSyncedAt case final at?)
                        'synced ${ago(at)}',
                    ].join(' · '),
                    style: NfType.caption,
                  ),
                ],
                _History(
                  request: request,
                  admin: admin,
                  names: names,
                  open: focused,
                  trailing: [
                    if (actions != null)
                      ...actions!(request)
                    else ...[
                      if (request.work case final work?)
                        NfButton(
                          label: 'Watch',
                          size: NfButtonSize.small,
                          icon: const Icon(PhosphorIconsFill.play),
                          onPressed: () => openWorkById(work.id),
                        ),
                      if (request.canCancel)
                        NfButton(
                          label: 'Withdraw',
                          style: NfButtonStyle.ghost,
                          size: NfButtonSize.small,
                          onPressed: () => unawaited(requests.cancel(request)),
                        ),
                    ],
                  ],
                ),
              ],
            ),
          ),
        ],
      ),
    );
  }
}

/// What was done to a request, folded away until asked for, beside its
/// buttons.
class _History extends StatefulWidget {
  const _History({
    required this.request,
    required this.admin,
    required this.names,
    required this.open,
    required this.trailing,
  });

  final GRequestFields request;
  final bool admin;
  final Map<String, String> names;
  final bool open;
  final List<Widget> trailing;

  @override
  State<_History> createState() => _HistoryState();
}

class _HistoryState extends State<_History> {
  late final _open = signal(widget.open);

  @override
  Widget build(BuildContext context) => SignalBuilder(
    builder: (context) {
      final history = widget.request.history.toList();
      final request = widget.request;
      final requester = request is GAdminRequestFields
          ? request.requestedBy
          : null;
      final open = _open.value;
      final still = MediaQuery.disableAnimationsOf(context);
      return Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          const SizedBox(height: 8),
          Wrap(
            spacing: 8,
            runSpacing: 8,
            crossAxisAlignment: WrapCrossAlignment.center,
            children: [
              if (history.isNotEmpty)
                InkWell(
                  borderRadius: BorderRadius.circular(NfRadii.xs),
                  onTap: () => _open.value = !open,
                  child: Padding(
                    padding: const EdgeInsets.symmetric(vertical: 6),
                    child: Row(
                      mainAxisSize: MainAxisSize.min,
                      children: [
                        AnimatedRotation(
                          turns: open ? 0.25 : 0,
                          duration: still ? Duration.zero : NfMotion.base,
                          curve: NfMotion.easeOut,
                          child: const Icon(
                            PhosphorIconsRegular.caretRight,
                            size: 13,
                            color: NfColors.text2,
                          ),
                        ),
                        const SizedBox(width: 5),
                        Text(
                          'History',
                          style: nfText(13, weight: 600, color: NfColors.text2),
                        ),
                      ],
                    ),
                  ),
                ),
              ...widget.trailing,
            ],
          ),
          AnimatedSize(
            duration: still ? Duration.zero : NfMotion.base,
            curve: NfMotion.easeOut,
            alignment: Alignment.topCenter,
            child: !open
                ? const SizedBox(width: double.infinity)
                : Padding(
                    padding: const EdgeInsets.only(top: 4, left: 18),
                    child: Column(
                      crossAxisAlignment: CrossAxisAlignment.start,
                      children: [
                        for (final event in history)
                          _Event(
                            event: event,
                            admin: widget.admin,
                            actor: widget.names[event.actor],
                            forLabel: event.action == 'created' && widget.admin
                                ? createdForLabel(
                                    actor: event.actor,
                                    requester: requester?.id,
                                    requesterName: requester?.name,
                                    names: widget.names,
                                  )
                                : null,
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

/// One line of a request's history, and what an edit changed under it.
class _Event extends StatelessWidget {
  const _Event({
    required this.event,
    required this.admin,
    this.actor,
    this.forLabel,
  });

  final GRequestFields_history event;
  final bool admin;

  /// Who did it, when an administrator is looking.
  final String? actor;

  /// A request made for someone else, as [createdForLabel] names it.
  final String? forLabel;

  @override
  Widget build(BuildContext context) {
    final event = this.event;
    final actor = admin ? this.actor : null;
    final String label;
    var named = false;
    var detail = event.detail;
    switch (event.action) {
      case 'created' when forLabel != null:
        label = forLabel!;
        named = true;
      case 'status' when event.toStatus != null:
        label = statusName(event.toStatus!);
      case 'edited':
        label = 'Changed by ${actor ?? 'an administrator'}';
        named = true;
        // An administrator's detail repeats the changes listed below.
        if (event.changes.isNotEmpty) detail = null;
      case 'merged' when detail != null:
        // It names the quality of the request it joined.
        label = detail;
        detail = null;
      default:
        label = _actions[event.action] ?? event.action;
    }
    return Padding(
      padding: const EdgeInsets.symmetric(vertical: 3),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          Text.rich(
            TextSpan(
              style: NfType.small,
              children: [
                TextSpan(
                  text: '${formatDate(event.at, time: true)}  ',
                  style: NfType.caption,
                ),
                TextSpan(text: label),
                if (actor != null && !named) TextSpan(text: ' · $actor'),
                if (detail != null)
                  TextSpan(text: ' — $detail', style: NfType.caption),
              ],
            ),
          ),
          for (final change in event.changes)
            Padding(
              padding: const EdgeInsets.only(left: 14, top: 2),
              child: Text(changeLine(change), style: NfType.caption),
            ),
        ],
      ),
    );
  }
}

/// A list of request cards while they load.
class RequestSkeletons extends StatelessWidget {
  const RequestSkeletons({super.key});

  @override
  Widget build(BuildContext context) => Column(
    children: [
      for (var i = 0; i < 3; i++)
        Padding(
          padding: const EdgeInsets.only(bottom: 12),
          child: Container(
            padding: const EdgeInsets.all(14),
            decoration: BoxDecoration(
              color: NfColors.surface,
              borderRadius: BorderRadius.circular(NfRadii.l),
              border: Border.all(color: NfColors.line),
            ),
            child: const Row(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [
                NfSkeleton(width: 52, height: 78, radius: NfRadii.s),
                SizedBox(width: 14),
                Expanded(
                  child: Column(
                    crossAxisAlignment: CrossAxisAlignment.start,
                    children: [
                      NfSkeleton(width: 180, height: 15, radius: NfRadii.xs),
                      SizedBox(height: 10),
                      NfSkeleton(width: 120, height: 11, radius: NfRadii.xs),
                      SizedBox(height: 10),
                      NfSkeleton(width: 220, height: 11, radius: NfRadii.xs),
                    ],
                  ),
                ),
              ],
            ),
          ),
        ),
    ],
  );
}

enum _Show { open, all }

/// The viewer's requests and those they also asked for, newest first, kept
/// current by what the server pushes.
class MyRequestsList extends StatefulWidget {
  const MyRequestsList({super.key, this.focus});

  /// A request to bring into view and open, as a notification about it does.
  final String? focus;

  @override
  State<MyRequestsList> createState() => _MyRequestsListState();
}

class _MyRequestsListState extends State<MyRequestsList> {
  final _show = signal(_Show.open);
  late final Pager<GRequestFields> _pager;
  late final void Function() _stopFollowing;
  var _focusTried = false;

  @override
  void initState() {
    super.initState();
    _pager = Pager((after) async {
      final data = await getIt<GraphqlService>().run(
        GMyRequestsReq(
          (b) => b
            ..fetchPolicy = FetchPolicy.NetworkOnly
            ..vars.statuses = ListBuilder(
              _show.peek() == _Show.open ? openStatuses : const [],
            )
            ..vars.after = after,
        ),
      );
      final page = data.myRequests;
      return (
        List<GRequestFields>.of(page.nodes),
        page.pageInfo.hasNextPage ? page.pageInfo.endCursor : null,
      );
    });
    // Each push reads the list again: a request made on another device, or
    // one moving out of "on its way", shows as it is now.
    _stopFollowing = effect(() {
      getIt<RequestsService>().pushed.value;
      _show.value;
      untracked(() => unawaited(_pager.refresh()));
    });
  }

  @override
  void dispose() {
    _stopFollowing();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) => SignalBuilder(
    builder: (context) {
      final requests = getIt<RequestsService>();
      final items = _pager.items.value;
      final show = _show.value;
      final focus = widget.focus;
      if (focus != null &&
          !_focusTried &&
          !_pager.loading.value &&
          _pager.refreshes.value > 0) {
        _focusTried = true;
        if (!items.any((r) => r.id == focus) && show == _Show.open) {
          WidgetsBinding.instance.addPostFrameCallback(
            (_) => _show.value = _Show.all,
          );
        }
      }
      final head = Wrap(
        spacing: 10,
        runSpacing: 10,
        crossAxisAlignment: WrapCrossAlignment.center,
        alignment: WrapAlignment.spaceBetween,
        children: [
          AdminSegments<_Show>(
            items: const [(_Show.open, 'On their way'), (_Show.all, 'All')],
            value: show,
            onChanged: (value) => _show.value = value,
          ),
          if (requests.enabled.value)
            NfButton(
              label: 'Find more in Discover',
              style: NfButtonStyle.ghost,
              size: NfButtonSize.small,
              icon: const Icon(PhosphorIconsRegular.compass),
              onPressed: openDiscover,
            ),
        ],
      );
      Widget body;
      if (items.isEmpty &&
          (_pager.loading.value || _pager.refreshes.value == 0)) {
        body = const RequestSkeletons();
      } else if (items.isEmpty && _pager.error.value != null) {
        body = NfState.error(
          title: 'Your requests didn’t load',
          message: _pager.error.value.toString(),
          retry: () => unawaited(_pager.refresh()),
        );
      } else if (items.isEmpty) {
        body = NfPanel(
          child: NfState(
            icon: PhosphorIconsRegular.tray,
            title: show == _Show.open
                ? 'Nothing on its way'
                : 'You haven’t asked for anything yet',
            message: requests.enabled.value
                ? 'Request a film or series from its page in Discover or search, and you can follow it here until it’s ready to watch.'
                : 'Requests aren’t turned on for you on this server.',
            actionLabel: show == _Show.open ? 'Show all requests' : null,
            onAction: show == _Show.open ? () => _show.value = _Show.all : null,
          ),
        );
      } else {
        body = Rollout(
          key: ValueKey(show),
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: [
              for (final (index, request) in items.indexed)
                Padding(
                  padding: const EdgeInsets.only(bottom: 12),
                  child: RolloutItem(
                    index: index,
                    child: RequestCard(
                      key: ValueKey(request.id),
                      request: request,
                      focused: request.id == focus,
                    ),
                  ),
                ),
              if (_pager.hasMore.value)
                Center(
                  child: NfButton(
                    label: 'Show older',
                    size: NfButtonSize.small,
                    busy: _pager.loading.value,
                    onPressed: () => unawaited(_pager.loadMore()),
                  ),
                ),
            ],
          ),
        );
      }
      return Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [head, const SizedBox(height: 16), body],
      );
    },
  );
}

/// My requests as a page, reached from Discover and notifications.
class MyRequestsScreen extends StatelessWidget {
  const MyRequestsScreen({super.key, this.focus});
  final String? focus;

  @override
  Widget build(BuildContext context) => Scaffold(
    appBar: const NfPageBar(title: 'My requests'),
    body: SingleChildScrollView(
      padding: EdgeInsets.fromLTRB(context.gutter, 8, context.gutter, 40),
      child: Align(
        alignment: Alignment.topLeft,
        child: ConstrainedBox(
          constraints: const BoxConstraints(maxWidth: 820),
          child: MyRequestsList(focus: focus),
        ),
      ),
    ),
  );
}
