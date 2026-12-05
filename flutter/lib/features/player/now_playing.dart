// SPDX-License-Identifier: AGPL-3.0-only
//
// What a phone held upright shows under the picture: the title's details, its
// cast, titles like it and, for an episode, the episodes around it.

import 'dart:async';

import 'package:ferry/ferry.dart';
import 'package:signals_flutter/signals_flutter.dart';

import '../../di.dart';
import '../../graphql/queries/__generated__/more_like_this.req.gql.dart';
import '../../graphql/queries/__generated__/work_crumb.req.gql.dart';
import '../../graphql/queries/__generated__/work_detail.data.gql.dart';
import '../../graphql/queries/__generated__/work_detail.req.gql.dart';
import '../../models/work.dart';
import '../../services/graphql.dart';
import 'playback_service.dart';

/// One per title playing: the next episode brings a new one.
class NowPlaying {
  NowPlaying(this.work) {
    unawaited(_loadDetail());
    unawaited(_loadSimilar());
    if (work.isEpisode && work.parentId != null) {
      unawaited(_loadEpisodes(work.parentId!));
    }
  }

  final WorkSummary work;

  final detail = signal<GWorkDetailData_work?>(null);
  final seasons = signal<List<WorkSummary>>(const []);
  final season = signal<WorkSummary?>(null);
  final episodes = signal<List<WorkSummary>>(const []);
  final loadingEpisodes = signal(false);

  /// Null until they've been asked for.
  final similar = signal<List<WorkSummary>?>(null);

  final _ownCredits = signal<List<Credit>>(const []);
  final _showCredits = signal<List<Credit>>(const []);

  /// The cast in billing order, then the crew by role. An episode's own come
  /// first, then its show's that it doesn't already name.
  late final credits = computed(() {
    final seen = <String>{};
    final all = [
      for (final credit in [..._ownCredits.value, ..._showCredits.value])
        if (seen.add('${credit.personId}/${credit.role}/${credit.character}'))
          credit,
    ];
    int rank(Credit credit) => crewRoles.indexOf(credit.role ?? '');
    return [
      ...all.where((credit) => rank(credit) < 0),
      for (final role in crewRoles) ...all.where((c) => c.role == role),
    ];
  });

  bool _disposed = false;

  GraphqlService get _graphql => getIt<GraphqlService>();

  Future<void> _loadDetail() async {
    try {
      final data = await _graphql.run(
        GWorkDetailReq(
          (b) => b
            ..fetchPolicy = FetchPolicy.CacheFirst
            ..vars.id = work.id,
        ),
        server: work.server,
      );
      if (_disposed) return;
      batch(() {
        detail.value = data.work;
        _ownCredits.value = data.work?.credits.toList() ?? const [];
      });
    } on Exception {
      // The card's own fields still say what's playing.
    }
  }

  Future<void> _loadShowCredits(String showId) async {
    try {
      final data = await _graphql.run(
        GWorkDetailReq(
          (b) => b
            ..fetchPolicy = FetchPolicy.CacheFirst
            ..vars.id = showId,
        ),
        server: work.server,
      );
      if (!_disposed) {
        _showCredits.value = data.work?.credits.toList() ?? const [];
      }
    } on Exception {
      // The episode's own still stand.
    }
  }

  Future<void> _loadSimilar() async {
    try {
      final data = await _graphql.run(
        GMoreLikeThisReq(
          (b) => b
            ..fetchPolicy = FetchPolicy.CacheFirst
            ..vars.id = work.id,
        ),
        server: work.server,
      );
      if (_disposed) return;
      similar.value = [
        for (final card in data.moreLikeThis.nodes)
          WorkSummary.fromCard(card, server: work.server),
      ];
    } on Exception {
      if (!_disposed) similar.value = const [];
    }
  }

  Future<void> _loadEpisodes(String parentId) async {
    loadingEpisodes.value = true;
    try {
      final parent = await _crumb(parentId);
      if (parent == null || _disposed) return;
      final playback = getIt<PlaybackService>();
      // An episode sits in a season, or straight under a show without them.
      final isSeason = parent.kind == 'SEASON';
      final show = isSeason ? parent.parentId : parent.id;
      if (show != null) unawaited(_loadShowCredits(show));
      final siblings = await playback.fetchChildren(
        work.libraryId,
        parent.id,
        server: work.server,
      );
      final shows = isSeason && parent.parentId != null
          ? await playback.fetchChildren(
              work.libraryId,
              parent.parentId!,
              server: work.server,
            )
          : const <WorkSummary>[];
      if (_disposed) return;
      batch(() {
        seasons.value = [
          for (final item in shows)
            if (item.kind == 'SEASON') item,
        ];
        season.value = isSeason ? parent : null;
        episodes.value = [
          for (final item in siblings)
            if (!item.isContainer) item,
        ];
      });
    } on Exception {
      // The details above still stand.
    } finally {
      if (!_disposed) loadingEpisodes.value = false;
    }
  }

  Future<void> chooseSeason(WorkSummary chosen) async {
    final was = season.value;
    if (was?.id == chosen.id) return;
    season.value = chosen;
    loadingEpisodes.value = true;
    try {
      final list = await getIt<PlaybackService>().fetchChildren(
        chosen.libraryId,
        chosen.id,
        server: work.server,
      );
      if (_disposed || season.value?.id != chosen.id) return;
      episodes.value = list;
    } on Exception {
      // Back to the season whose episodes are still showing.
      if (!_disposed && season.value?.id == chosen.id) season.value = was;
    } finally {
      if (!_disposed) loadingEpisodes.value = false;
    }
  }

  Future<WorkSummary?> _crumb(String id) async {
    final data = await _graphql.run(
      GWorkCrumbReq(
        (b) => b
          ..fetchPolicy = FetchPolicy.CacheFirst
          ..vars.id = id,
      ),
      server: work.server,
    );
    final card = data.work;
    return card == null
        ? null
        : WorkSummary.fromCard(
            card,
            seriesTitle: card.seriesTitle,
            server: work.server,
          );
  }

  void dispose() => _disposed = true;
}

typedef Credit = GWorkDetailData_work_credits;

/// Crew in the order a title's credits list them, after its cast.
const crewRoles = ['Director', 'Writer', 'Producer', 'Composer'];
