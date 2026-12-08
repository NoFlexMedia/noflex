// SPDX-License-Identifier: AGPL-3.0-only
//
// Titles outside the library: whether Discover shows, what a request's status
// reads as, the request sheet, and the watchlist. Every card, page and menu
// that shows such a title goes through here, so they all say the same thing;
// the web's `$lib/requests.svelte.ts`.

import 'dart:async';

import 'package:built_collection/built_collection.dart';
import 'package:ferry/ferry.dart';
import 'package:signals_flutter/signals_flutter.dart';

import '../../di.dart';
import '../../graphql/__generated__/schema.schema.gql.dart';
import '../../graphql/queries/__generated__/add_to_watchlist.req.gql.dart';
import '../../graphql/queries/__generated__/cancel_media_request.req.gql.dart';
import '../../graphql/queries/__generated__/discovery_status.data.gql.dart';
import '../../graphql/queries/__generated__/discovery_status.req.gql.dart';
import '../../graphql/queries/__generated__/media_request_updates.req.gql.dart';
import '../../graphql/queries/__generated__/my_requests.req.gql.dart';
import '../../graphql/queries/__generated__/remove_from_watchlist.req.gql.dart';
import '../../graphql/queries/__generated__/unread_notification_updates.req.gql.dart';
import '../../graphql/queries/__generated__/unread_notifications.req.gql.dart';
import '../../graphql/queries/__generated__/watchlist.req.gql.dart';
import '../../graphql/queries/fragments/__generated__/discover_item_fields.data.gql.dart';
import '../../graphql/queries/fragments/__generated__/request_chip_fields.data.gql.dart';
import '../../graphql/queries/fragments/__generated__/request_fields.data.gql.dart';
import '../../graphql/queries/fragments/__generated__/watchlist_item_fields.data.gql.dart';
import '../../graphql/query.dart';
import '../../models/work.dart';
import '../../services/graphql.dart';
import '../../services/nav_service.dart';
import '../../services/toast_service.dart';
import '../../utils/images.dart';
import '../../utils/status_chip.dart';
import '../../widgets/nf_overlays.dart';
import 'request_sheet.dart';

typedef Request = GRequestChipFields;

/// A title from a discovery provider, or a watchlist entry drawn as one. It
/// has no id of its own: its external ids name it.
class Discovered {
  const Discovered({
    required this.kind,
    required this.title,
    this.provider = '',
    this.externalIds = const [],
    this.originalTitle,
    this.year,
    this.overview,
    this.posterUrl,
    this.backdropUrl,
    this.rating,
    this.genres = const [],
    this.originalLanguage,
    this.credit,
    this.work,
    this.request,
    this.onWatchlist = false,
  });

  factory Discovered.from(GDiscoverItemFields item) => Discovered(
    kind: item.kind,
    title: item.title,
    provider: item.provider,
    externalIds: externalIdsOf(item.externalIds),
    originalTitle: item.originalTitle,
    year: item.year,
    overview: item.overview,
    posterUrl: item.posterUrl,
    backdropUrl: item.backdropUrl,
    rating: item.rating,
    genres: item.genres.toList(),
    originalLanguage: item.originalLanguage,
    credit: item.credit,
    work: switch (item.work) {
      final work? => WorkSummary.fromCard(work),
      null => null,
    },
    request: item.request,
    onWatchlist: item.onWatchlist,
  );

  factory Discovered.fromWatchlist(GWatchlistItemFields entry) => Discovered(
    kind: entry.kind,
    title: entry.title,
    year: entry.year,
    externalIds: externalIdsOf(entry.externalIds),
    posterUrl: entry.posterUrl,
    work: switch (entry.work) {
      final work? => WorkSummary.fromCard(work),
      null => null,
    },
    request: entry.request,
    onWatchlist: true,
  );

  final GWorkKind kind;
  final String title;

  /// The plugin that described it, whose credit its page carries.
  final String provider;

  /// Every id the provider knows it by; its page, the request and the
  /// watchlist hand them all back, and the server tries each.
  final List<ExternalId> externalIds;
  final String? originalTitle;
  final int? year;
  final String? overview;
  final String? posterUrl;
  final String? backdropUrl;

  /// Out of 10.
  final double? rating;
  final List<String> genres;
  final String? originalLanguage;

  /// A person's role in it, on their filmography.
  final String? credit;

  /// The library's work for it, once the viewer can play it.
  final WorkSummary? work;

  /// Its open request as it was read; [RequestsService.requestFor] has the
  /// newest.
  final Request? request;
  final bool onWatchlist;

  bool get isSeries => kind == GWorkKind.SERIES;

  /// It, known by [ids] too: a library series' page hands over the
  /// library's, so its seasons and requests carry every id it has.
  Discovered alsoKnownBy(Iterable<ExternalId> ids) => Discovered(
    kind: kind,
    title: title,
    provider: provider,
    externalIds: {...ids, ...externalIds}.toList(),
    originalTitle: originalTitle,
    year: year,
    overview: overview,
    posterUrl: posterUrl,
    backdropUrl: backdropUrl,
    rating: rating,
    genres: genres,
    originalLanguage: originalLanguage,
    credit: credit,
    work: work,
    request: request,
    onWatchlist: onWatchlist,
  );

  /// Unique among titles, for keys and poster flights.
  String get key =>
      '${kind.name}:${externalIds.map((id) => '${id.namespace}:${id.value}').join(',')}';

  /// The title as `Artwork` draws it. A backdrop asks for its full size, as a
  /// card-sized one is all the provider sends otherwise.
  WorkSummary get art => WorkSummary(
    id: 'discover:$key',
    kind: kind.name,
    libraryId: '',
    title: title,
    year: year,
    images: [
      if (posterUrl case final url?) ArtImage('PRIMARY', url),
      if (backdropUrl case final url?) ArtImage('BACKDROP', '$url?size=full'),
    ],
  );
}

// ---- status -----------------------------------------------------------------

/// Every status a request can be in, in the order an administrator's filter
/// lists them.
const _statuses = [
  GRequestStatus.PENDING,
  GRequestStatus.APPROVED,
  GRequestStatus.SUBMITTED,
  GRequestStatus.SEARCHING,
  GRequestStatus.AWAITING_RELEASE,
  GRequestStatus.QUEUED,
  GRequestStatus.DOWNLOADING,
  GRequestStatus.IMPORTING,
  GRequestStatus.PARTIALLY_AVAILABLE,
  GRequestStatus.AVAILABLE,
  GRequestStatus.FAILED,
  GRequestStatus.REJECTED,
  GRequestStatus.CANCELLED,
];

/// Still on its way: neither in the library nor given up on.
const openStatuses = [
  GRequestStatus.PENDING,
  GRequestStatus.APPROVED,
  GRequestStatus.SUBMITTED,
  GRequestStatus.SEARCHING,
  GRequestStatus.AWAITING_RELEASE,
  GRequestStatus.QUEUED,
  GRequestStatus.DOWNLOADING,
  GRequestStatus.IMPORTING,
  GRequestStatus.PARTIALLY_AVAILABLE,
];

/// Every status an administrator can filter by; Searching stands for both.
final requestStatuses = [
  for (final status in _statuses)
    if (status != GRequestStatus.SUBMITTED) status,
];

/// A status's whole name, from the table every client shares
/// (`utils/status_chip.dart`).
String statusName(GRequestStatus status) => requestChip(status.name).label;

/// Where a request is, with how far its download has got.
String statusLabel(Request request) =>
    requestChip(request.status.name, progress: request.progress).label;

/// A connection's error as the service put it, without the plugin's error
/// code in front.
String serviceError(String? error) =>
    (error ?? '').replaceFirst(RegExp(r'^[a-z_]+: '), '');

/// Every id a title is known by, as discovery and requests take them: the
/// server tries each in turn, so whichever providers are set up, one that
/// knows any of them answers.
ListBuilder<GExternalIdInput> idInputs(Iterable<ExternalId> ids) =>
    ListBuilder([
      for (final id in ids)
        GExternalIdInput(
          (b) => b
            ..namespace = id.namespace
            ..value = id.value,
        ),
    ]);

Iterable<String> _keysOf(GWorkKind kind, Iterable<ExternalId> ids) =>
    idKeys(kind.name, ids);

/// Only films and series a provider knows go on the watchlist, and only the
/// home server's.
bool watchable(WorkSummary work) =>
    (work.kind == 'MOVIE' || work.kind == 'SERIES') &&
    work.externalIds.isNotEmpty &&
    work.server == null;

class RequestsService {
  RequestsService() {
    unawaited(loadDiscovery());
    final graphql = getIt<GraphqlService>();
    // Pushed for as long as the viewer is signed in (every request, for an
    // administrator); while nothing can be pushed, their own open requests
    // are read instead.
    _live = LiveQuery(
      graphql,
      feeds: [
        LiveFeed.of(
          GMediaRequestUpdatesReq((b) => b..fetchPolicy = FetchPolicy.NoCache),
          (value, data) {
            final request = data.mediaRequestUpdates;
            return {...?value, request.id: request};
          },
        ),
      ],
      fetch: () async {
        final data = await graphql.run(
          GMyRequestsReq(
            (b) => b
              ..fetchPolicy = FetchPolicy.NetworkOnly
              ..vars.statuses = ListBuilder(openStatuses),
          ),
        );
        return {
          for (final request in data.myRequests.nodes) request.id: request,
        };
      },
      every: (_) => const Duration(seconds: 30),
    );
    // Pushed as notifications arrive and are read, on every device.
    unread = LiveQuery(
      graphql,
      feeds: [
        LiveFeed.of(
          GUnreadNotificationUpdatesReq(
            (b) => b..fetchPolicy = FetchPolicy.NoCache,
          ),
          (_, data) => data.unreadNotificationCount,
        ),
      ],
      fetch: () async => (await graphql.run(
        GUnreadNotificationsReq(
          (b) => b..fetchPolicy = FetchPolicy.NetworkOnly,
        ),
      )).unreadNotificationCount,
      every: (_) => const Duration(minutes: 1),
    );
  }

  /// How many of the viewer's notifications are unread.
  late final LiveQuery<int> unread;

  late final LiveQuery<Map<String, GRequestFields>> _live;

  /// What `discoveryStatus` says the viewer may do.
  final status = signal<GDiscoveryStatusData_discoveryStatus?>(null);

  /// Show Discover and titles outside the library.
  late final enabled = computed(() => status.value?.enabled ?? false);

  /// Requests as the server last pushed or read them, by id. Lists that show
  /// requests read themselves again whenever it changes.
  ReadonlySignal<Map<String, GRequestFields>?> get pushed => _live.data;

  late final _byKey = computed(() {
    final index = <String, GRequestFields>{};
    for (final request in (_live.data.value ?? const {}).values) {
      for (final key in _keysOf(
        request.kind,
        externalIdsOf(request.externalIds),
      )) {
        index[key] = request;
      }
    }
    return index;
  });

  /// Read it again: at sign-in, and after an administrator changes the
  /// settings.
  Future<void> loadDiscovery() async {
    try {
      final data = await getIt<GraphqlService>().run(
        GDiscoveryStatusReq((b) => b..fetchPolicy = FetchPolicy.NetworkOnly),
      );
      status.value = data.discoveryStatus;
    } on Exception {
      // A server that's away: Discover stays as it was, hidden at first.
    }
  }

  bool canRequest(GWorkKind kind) => switch (kind) {
    GWorkKind.SERIES => status.value?.canRequestSeries ?? false,
    _ => status.value?.canRequestMovies ?? false,
  };

  bool get canRequestAny =>
      canRequest(GWorkKind.MOVIE) || canRequest(GWorkKind.SERIES);

  /// The newest the viewer knows of a title's request: pushed, or as it was
  /// read. A withdrawn one is none.
  Request? requestFor(Discovered item) {
    final index = _byKey.value;
    final read = item.request;
    for (final key in _keysOf(item.kind, item.externalIds)) {
      final hit = index[key];
      if (hit == null) continue;
      if (read == null ||
          hit.id == read.id ||
          !hit.updatedAt.isBefore(read.updatedAt)) {
        return hit.status == GRequestStatus.CANCELLED ? null : hit;
      }
    }
    return read;
  }

  /// Remember a request the viewer just made or changed.
  void note(GRequestFields request) =>
      _live.data.value = {...?_live.data.peek(), request.id: request};

  /// Ask for [item], with [seasons] picked to start with.
  Future<void> openRequest(Discovered item, {List<int>? seasons}) async {
    await getIt<NavService>().openSheet<void>(
      (_) => RequestSheet(item: item, seasons: seasons),
    );
  }

  /// Withdraw the viewer's own request, asking first.
  Future<bool> cancel(Request request) async {
    final confirmed = await confirmAction(
      title: 'Withdraw your request for ${request.title}?',
      message: 'It stops being looked for. Anything already downloaded stays.',
      confirmLabel: 'Withdraw',
      cancelLabel: 'Keep it',
      danger: true,
    );
    if (!confirmed) return false;
    final data = await getIt<ToastService>().attempt(
      () => getIt<GraphqlService>().run(
        GCancelMediaRequestReq((b) => b.vars.id = request.id),
      ),
      success: 'Request withdrawn',
    );
    if (data != null) note(data.cancelMediaRequest);
    return data != null;
  }

  // ---- the watchlist ----------------------------------------------------------

  final watchlist = signal<List<GWatchlistItemFields>>(const []);
  final watchlistLoaded = signal(false);
  final watchlistError = signal<Exception?>(null);
  var _watchlistLoading = false;

  Future<void> loadWatchlist() async {
    _watchlistLoading = true;
    try {
      final data = await getIt<GraphqlService>().run(
        GWatchlistReq((b) => b..fetchPolicy = FetchPolicy.NetworkOnly),
      );
      batch(() {
        watchlist.value = data.watchlist.toList();
        watchlistLoaded.value = true;
        watchlistError.value = null;
      });
    } on Exception catch (cause) {
      watchlistError.value = cause;
    } finally {
      _watchlistLoading = false;
    }
  }

  /// Read once per session, by whatever first shows it.
  void ensureWatchlist() {
    if (!watchlistLoaded.peek() && !_watchlistLoading) {
      unawaited(loadWatchlist());
    }
  }

  GWatchlistItemFields? _entryFor(GWorkKind kind, List<ExternalId> ids) {
    final keys = _keysOf(kind, ids).toSet();
    for (final entry in watchlist.value) {
      final entryIds = externalIdsOf(entry.externalIds);
      if (_keysOf(entry.kind, entryIds).any(keys.contains)) return entry;
    }
    return null;
  }

  /// Whether a title is on the watchlist; until the list is read, as the
  /// title said.
  bool onWatchlist(
    GWorkKind kind,
    List<ExternalId> ids, {
    bool fallback = false,
  }) => watchlistLoaded.value ? _entryFor(kind, ids) != null : fallback;

  bool discoveredSaved(Discovered item) =>
      onWatchlist(item.kind, item.externalIds, fallback: item.onWatchlist);

  bool workSaved(WorkSummary work) =>
      onWatchlist(GWorkKind.valueOf(work.kind), work.externalIds);

  /// Put a title on the watchlist or take it off, with Undo for the latter.
  Future<void> toggleWatchlist({
    required GWorkKind kind,
    required String title,
    required List<ExternalId> ids,
    int? year,
    String? posterUrl,
  }) async {
    if (!watchlistLoaded.peek()) await loadWatchlist();
    final toasts = getIt<ToastService>();
    final graphql = getIt<GraphqlService>();
    final entry = _entryFor(kind, ids);
    if (entry != null) {
      watchlist.value = [
        for (final other in watchlist.peek())
          if (other.key != entry.key) other,
      ];
      final done = await toasts.attempt(
        () =>
            graphql.run(GRemoveFromWatchlistReq((b) => b.vars.key = entry.key)),
      );
      if (done == null) {
        watchlist.value = [entry, ...watchlist.peek()];
        return;
      }
      toasts.show(
        '$title is off your watchlist',
        actionLabel: 'Undo',
        action: () => unawaited(
          toggleWatchlist(
            kind: kind,
            title: title,
            ids: ids,
            year: year,
            posterUrl: posterUrl,
          ),
        ),
      );
      return;
    }
    final data = await toasts.attempt(
      () => graphql.run(
        GAddToWatchlistReq(
          (b) => b.vars.input
            ..kind = kind
            ..externalIds = idInputs(ids)
            ..title = title
            ..year = year
            ..posterUrl = posterUrl,
        ),
      ),
      success: '$title is on your watchlist',
    );
    if (data == null) return;
    final added = data.addToWatchlist;
    watchlist.value = [
      added,
      for (final other in watchlist.peek())
        if (other.key != added.key) other,
    ];
  }

  Future<void> toggleDiscovered(Discovered item) => toggleWatchlist(
    kind: item.kind,
    title: item.title,
    ids: item.externalIds,
    year: item.year,
    posterUrl: item.posterUrl,
  );

  Future<void> toggleWork(WorkSummary work) => toggleWatchlist(
    kind: GWorkKind.valueOf(work.kind),
    title: work.title,
    ids: work.externalIds,
    year: work.year,
  );

  void dispose() {
    _live.dispose();
    unread.dispose();
  }
}
