// SPDX-License-Identifier: AGPL-3.0-only

import 'package:flutter_test/flutter_test.dart';
import 'package:noflex/features/downloads/download_models.dart';
import 'package:noflex/features/downloads/smart_planner.dart';
import 'package:noflex/models/work.dart';

WorkSummary work(String id) =>
    WorkSummary(id: id, kind: 'EPISODE', libraryId: 'l', title: id);

WantedFile wanted(String id, {int part = 0, int bytes = 10}) => WantedFile(
  work: work(id),
  partIndex: part,
  url: '/stream/$id/$part',
  sizeBytes: bytes,
);

OfflineItem item(
  String id, {
  OfflineOrigin origin = OfflineOrigin.smart,
  OfflineStatus status = OfflineStatus.complete,
  String? series,
  String? serverId,
  int part = 0,
  int positionMs = 0,
}) => OfflineItem(
  accountId: 'viewer',
  work: work(id),
  partIndex: part,
  origin: origin,
  status: status,
  sizeBytes: 10,
  fileName: '$id.mkv',
  addedAt: DateTime(2026),
  subscriptionSeriesId: series,
  serverId: serverId,
  positionMs: positionMs,
);

AutomaticCandidate candidate(
  String id, {
  String? series,
  List<WantedFile>? files,
}) => AutomaticCandidate(
  workId: id,
  subscriptionSeriesId: series,
  files: files ?? [wanted(id)],
);

final now = DateTime.utc(2026, 2);

AutomaticPlan automatic({
  List<AutomaticCandidate> candidates = const [],
  List<OfflineItem> items = const [],
  List<AutomaticHeldState> held = const [],
  Set<String> protected = const {},
  int? budget,
  bool allowed = true,
  bool predictive = true,
}) => planAutomaticDownloads(
  snapshot: AutomaticSnapshot(
    downloadsAllowed: allowed,
    predictiveEnabled: predictive,
    wifiOnly: true,
    budgetBytes: budget,
    candidates: candidates,
    held: held,
  ),
  items: items,
  now: now,
  protectedWorkIds: protected,
);

void main() {
  group('automatic planning', () {
    test('an empty or unready offer is not a reason to evict', () {
      final paused = item(
        'paused',
        origin: OfflineOrigin.subscription,
        series: 'show',
      );
      final unseen = item('unseen');
      final watched = item('watched');
      final future = item('future');
      final plan = automatic(
        candidates: [candidate('unseen', files: [])],
        items: [paused, unseen, watched, future],
        held: [
          const AutomaticHeldState(workId: 'paused'),
          AutomaticHeldState(
            workId: 'watched',
            playedAt: now.subtract(const Duration(days: 2)),
          ),
          AutomaticHeldState(
            workId: 'future',
            playedAt: now.add(const Duration(hours: 1)),
          ),
        ],
      );
      expect(plan.evictions, [watched]);
      expect(plan.additions, isEmpty);
      expect(plan.promotions, isEmpty);
    });

    test('finish grace holds under the cap until exactly 24 hours', () {
      final finished = item('finished');
      for (final (age, expired) in [
        (const Duration(hours: 24) - const Duration(milliseconds: 1), false),
        (const Duration(hours: 24), true),
      ]) {
        final plan = automatic(
          items: [finished],
          candidates: [
            candidate('finished'),
            candidate('next', series: 'show'),
          ],
          budget: 10,
          held: [
            AutomaticHeldState(workId: 'finished', playedAt: now.subtract(age)),
          ],
        );
        expect(plan.evictions, expired ? [finished] : isEmpty);
        expect(
          plan.additions.map((entry) => entry.workId),
          expired ? ['next'] : isEmpty,
        );
      }
    });

    test(
      'explicit unsubscribe removes early or demotes a prediction in place',
      () {
        final gone = item(
          'gone',
          origin: OfflineOrigin.subscription,
          series: 'a',
        );
        final keep = item(
          'keep',
          origin: OfflineOrigin.subscription,
          series: 'b',
        );
        final plan = automatic(
          items: [gone, keep],
          candidates: [candidate('keep')],
          held: [
            AutomaticHeldState(
              workId: 'gone',
              unsubscribed: true,
              playedAt: now,
            ),
            const AutomaticHeldState(workId: 'keep', unsubscribed: true),
          ],
        );
        expect(plan.evictions, [gone]);
        expect(plan.additions, isEmpty);
        expect(plan.promotions.single.origin, OfflineOrigin.smart);
        expect(plan.promotions.single.subscriptionSeriesId, isNull);
        expect(plan.promotions.single.fileName, keep.fileName);
      },
    );

    test(
      'protects pinned works, linked copies and active or pending playback',
      () {
        final plan = automatic(
          items: [
            item('pin', origin: OfflineOrigin.manual),
            item('pin', part: 1),
            item('protected'),
            item('linked', serverId: 'other'),
            item('manual', origin: OfflineOrigin.manual),
          ],
          candidates: [candidate('next', series: 'show')],
          held: [
            for (final id in ['pin', 'protected', 'linked', 'manual'])
              AutomaticHeldState(
                workId: id,
                playedAt: now.subtract(const Duration(days: 2)),
              ),
          ],
          protected: {'protected'},
          budget: 30,
        );
        expect(plan.evictions, isEmpty);
        expect(plan.additions.single.workId, 'next');
      },
    );

    test(
      'shared offers promote all held parts without fetching them again',
      () {
        final heldParts = [item('episode'), item('episode', part: 1)];
        final files = [wanted('episode'), wanted('episode', part: 1)];
        final plan = automatic(
          items: heldParts,
          candidates: [
            candidate('episode', files: files),
            candidate('episode', series: 'show', files: files),
          ],
          budget: 20,
        );
        expect(plan.additions, isEmpty);
        expect(plan.evictions, isEmpty);
        expect(plan.promotions.map((part) => part.origin), [
          OfflineOrigin.subscription,
          OfflineOrigin.subscription,
        ]);
        expect(plan.promotions.map((part) => part.subscriptionSeriesId), [
          'show',
          'show',
        ]);
      },
    );

    test(
      'subscription priority only displaces whole unused groups for room',
      () {
        final parts = [item('old'), item('old', part: 1)];
        final resumed = item('resumed', positionMs: 1);
        for (final (budget, evicts) in [(30, true), (40, false)]) {
          final plan = automatic(
            items: [resumed, ...parts],
            candidates: [
              candidate('other'),
              candidate('old', files: []),
              candidate('next', series: 'show'),
            ],
            held: const [
              AutomaticHeldState(workId: 'resumed'),
              AutomaticHeldState(workId: 'old'),
            ],
            budget: budget,
          );
          expect(plan.evictions, evicts ? parts : isEmpty);
          expect(
            plan.additions.map((offer) => offer.workId),
            evicts ? ['next', 'other'] : ['next'],
          );
        }
      },
    );

    test('does not evict a victim when a multipart replacement cannot fit', () {
      final plan = automatic(
        items: [
          item('old'),
          item('paused', status: OfflineStatus.paused),
        ],
        held: const [
          AutomaticHeldState(workId: 'old'),
          AutomaticHeldState(workId: 'paused'),
        ],
        candidates: [
          candidate(
            'next',
            series: 'show',
            files: [wanted('next'), wanted('next', part: 1)],
          ),
        ],
        budget: 20,
      );
      expect(plan.isEmpty, isTrue);
    });

    test('multipart playback does not establish whole-work expiry', () {
      final parts = [item('episode'), item('episode', part: 1)];
      final partial = item('partial');
      final unsubscribed = item(
        'unsubscribed',
        part: 1,
        origin: OfflineOrigin.subscription,
        series: 'show',
      );
      final plan = automatic(
        items: [...parts, partial, unsubscribed],
        candidates: [
          candidate(
            'partial',
            files: [wanted('partial'), wanted('partial', part: 1)],
          ),
        ],
        held: [
          for (final id in ['episode', 'partial', 'unsubscribed'])
            AutomaticHeldState(
              workId: id,
              playedAt: now.subtract(const Duration(days: 2)),
              unsubscribed: id == 'unsubscribed',
            ),
        ],
      );
      expect(plan.evictions, [unsubscribed]);
    });

    test('an incomplete or unsized offer cannot displace a held copy', () {
      for (final files in [
        [wanted('next'), wanted('next', part: 2)],
        [wanted('next'), wanted('next', part: 1, bytes: 0)],
      ]) {
        final plan = automatic(
          items: [item('old')],
          held: const [AutomaticHeldState(workId: 'old')],
          candidates: [candidate('next', series: 'show', files: files)],
          budget: 10,
        );
        expect(plan.isEmpty, isTrue);
      }
    });

    test(
      'reserves queued, downloading and paused parts of an offered work',
      () {
        for (final status in [
          OfflineStatus.queued,
          OfflineStatus.downloading,
          OfflineStatus.paused,
        ]) {
          final files = [wanted('episode'), wanted('episode', part: 1)];
          final parts = [item('episode', status: status)];
          final candidates = [candidate('episode', files: files)];
          expect(
            automatic(items: parts, candidates: candidates, budget: 10).isEmpty,
            isTrue,
          );
          final plan = automatic(
            items: parts,
            candidates: candidates,
            budget: 20,
          );
          expect(plan.additions.single.files, [files.last]);
        }
      },
    );

    test('only a checked unwatched copy can be displaced for room', () {
      final copy = item('old');
      for (final series in [null, 'show']) {
        final candidates = [candidate('next', series: series)];
        expect(
          automatic(items: [copy], candidates: candidates, budget: 10).isEmpty,
          isTrue,
        );
        final plan = automatic(
          items: [copy],
          candidates: candidates,
          held: const [AutomaticHeldState(workId: 'old')],
          budget: 10,
        );
        expect(plan.evictions, [copy]);
        expect(plan.additions.single.workId, 'next');
      }
    });

    test('never takes over a failed manual part, but retries failed automatic parts', () {
      final plan = automatic(
        items: [
          item(
            'manual',
            origin: OfflineOrigin.manual,
            status: OfflineStatus.failed,
          ),
          item('automatic', status: OfflineStatus.failed),
        ],
        candidates: [
          candidate(
            'manual',
            series: 'show',
            files: [wanted('manual'), wanted('manual', part: 1)],
          ),
          candidate('automatic'),
        ],
        budget: 10,
      );
      expect(plan.additions.single.workId, 'automatic');
      expect(plan.evictions, isEmpty);
      expect(plan.promotions, isEmpty);
    });

    test('prediction and server settings gate new work independently', () {
      final candidates = [
        candidate('prediction'),
        candidate('subscription', series: 'show'),
      ];
      expect(automatic(candidates: candidates, allowed: false).isEmpty, isTrue);
      expect(
        automatic(
          candidates: candidates,
          predictive: false,
        ).additions.single.workId,
        'subscription',
      );
    });

    test('subscription ownership survives manifest round trips and pinning clears it', () {
      final original = item('episode');
      expect(
        OfflineItem.fromJson(original.toJson()).subscriptionSeriesId,
        isNull,
      );
      final subscribed = original.copyWith(
        origin: OfflineOrigin.subscription,
        subscriptionSeriesId: 'show',
      );
      final decoded = OfflineItem.fromJson(subscribed.toJson());
      expect(decoded.origin, OfflineOrigin.subscription);
      expect(decoded.subscriptionSeriesId, 'show');
      expect(
        decoded.copyWith(subscriptionSeriesId: 'new').subscriptionSeriesId,
        'new',
      );
      final pinned = decoded.copyWith(origin: OfflineOrigin.manual);
      expect(pinned.subscriptionSeriesId, isNull);
      expect(pinned.taskId, original.taskId);
      expect(pinned.fileName, original.fileName);
    });
  });
}
