// SPDX-License-Identifier: AGPL-3.0-only
//
// Compare the server's ranked candidates and cleanup facts with local copies.
// The device alone knows what is already occupying its budget.

import 'download_models.dart';

class AutomaticCandidate {
  const AutomaticCandidate({
    required this.workId,
    this.subscriptionSeriesId,
    required this.files,
  });

  final String workId;
  final String? subscriptionSeriesId;

  /// In a snapshot, the full part set, or empty if any part isn't ready.
  final List<WantedFile> files;
}

class AutomaticHeldState {
  const AutomaticHeldState({
    required this.workId,
    this.playedAt,
    this.unsubscribed = false,
  });

  final String workId;
  final DateTime? playedAt;
  final bool unsubscribed;
}

class AutomaticSnapshot {
  const AutomaticSnapshot({
    required this.downloadsAllowed,
    required this.predictiveEnabled,
    required this.wifiOnly,
    this.budgetBytes,
    required this.candidates,
    required this.held,
  });

  final bool downloadsAllowed;
  final bool predictiveEnabled;
  final bool wifiOnly;
  final int? budgetBytes;
  final List<AutomaticCandidate> candidates;
  final List<AutomaticHeldState> held;
}

class AutomaticPlan {
  const AutomaticPlan({
    required this.additions,
    required this.evictions,
    required this.promotions,
  });

  /// In priority order, with only the parts that need a transfer.
  final List<AutomaticCandidate> additions;
  final List<OfflineItem> evictions;

  /// Replacement manifest entries, including demotions. No transfer changes.
  final List<OfflineItem> promotions;

  bool get isEmpty =>
      additions.isEmpty && evictions.isEmpty && promotions.isEmpty;
}

/// Plans for one account's manifest at the server's `asOf` time (`now`).
/// The caller applies the Wi-Fi policy when scheduling transfers.
AutomaticPlan planAutomaticDownloads({
  required AutomaticSnapshot snapshot,
  required List<OfflineItem> items,
  required DateTime now,
  Set<String> protectedWorkIds = const {},
}) {
  if (!snapshot.downloadsAllowed) {
    return const AutomaticPlan(additions: [], evictions: [], promotions: []);
  }

  final held = {for (final state in snapshot.held) state.workId: state};
  final home = <String, List<OfflineItem>>{};
  final linkedKeys = <String>{};
  var reserved = 0;
  for (final item in items) {
    if (item.serverId != null) {
      linkedKeys.add(item.key);
      continue;
    }
    (home[item.work.id] ??= []).add(item);
    reserved += _reservation(item);
  }

  final predictions = <String, AutomaticCandidate>{};
  final subscriptions = <String, AutomaticCandidate>{};
  final multipartOffers = <String>{};
  for (final candidate in snapshot.candidates) {
    if (candidate.files.any((file) => file.partIndex > 0)) {
      multipartOffers.add(candidate.workId);
    }
    if (candidate.subscriptionSeriesId != null) {
      subscriptions.putIfAbsent(candidate.workId, () => candidate);
    } else if (snapshot.predictiveEnabled) {
      predictions.putIfAbsent(candidate.workId, () => candidate);
    }
  }

  final removed = <String>{};
  final ownership = <String, (OfflineOrigin, String?)>{};
  final pinned = <String>{};
  void remove(String workId) {
    removed.add(workId);
    for (final item in home[workId]!) {
      reserved -= _reservation(item);
    }
  }

  for (final MapEntry(key: workId, value: parts) in home.entries) {
    if (parts.any((item) => item.origin == OfflineOrigin.manual)) {
      pinned.add(workId);
      continue;
    }
    final subscribed = parts.any(
      (item) => item.origin == OfflineOrigin.subscription,
    );
    final unsubscribed = subscribed && held[workId]?.unsubscribed == true;
    if (unsubscribed) subscriptions.remove(workId);
    if (protectedWorkIds.contains(workId)) continue;

    final playedAt = held[workId]?.playedAt;
    // Offline EOF can report a single part as completion of the whole work.
    final multipart =
        multipartOffers.contains(workId) ||
        parts.any((item) => item.partIndex > 0);
    if (!multipart &&
        playedAt != null &&
        now.difference(playedAt) >= const Duration(hours: 24)) {
      remove(workId);
    } else if (unsubscribed) {
      if (predictions.containsKey(workId) && playedAt == null) {
        ownership[workId] = (OfflineOrigin.smart, null);
      } else {
        remove(workId);
      }
    } else if (subscriptions[workId]?.subscriptionSeriesId case final series?) {
      ownership[workId] = (OfflineOrigin.subscription, series);
    }
  }

  final additions = <AutomaticCandidate>[];
  final budget = snapshot.budgetBytes;
  for (final candidate in [
    ...subscriptions.values,
    for (final prediction in predictions.values)
      if (!subscriptions.containsKey(prediction.workId)) prediction,
  ]) {
    final workId = candidate.workId;
    if (removed.contains(workId) ||
        protectedWorkIds.contains(workId) ||
        held[workId]?.playedAt != null) {
      continue;
    }
    final parts = home[workId] ?? const <OfflineItem>[];
    final missing = _missingParts(candidate, parts, linkedKeys);
    if (missing.isEmpty) continue;

    // A predictive offer can fill a gap without taking over a paused subscription.
    final series =
        candidate.subscriptionSeriesId ??
        (ownership.containsKey(workId)
            ? ownership[workId]!.$2
            : parts
                  .where((item) => item.origin == OfflineOrigin.subscription)
                  .firstOrNull
                  ?.subscriptionSeriesId);
    final needed = missing.fold(0, (bytes, file) => bytes + file.sizeBytes);
    if (budget != null && reserved + needed > budget) {
      var shortfall = reserved + needed - budget;
      final victims = <String>[];
      for (final MapEntry(key: id, value: copies) in home.entries) {
        final state = held[id];
        // Omission means the server couldn't confirm this copy was unwatched.
        if (state == null ||
            state.playedAt != null ||
            id == workId ||
            removed.contains(id) ||
            pinned.contains(id) ||
            protectedWorkIds.contains(id) ||
            subscriptions.containsKey(id) ||
            (candidate.subscriptionSeriesId == null &&
                predictions.containsKey(id)) ||
            !copies.every(_isUnusedPrediction)) {
          continue;
        }
        victims.add(id);
        for (final copy in copies) {
          shortfall -= _reservation(copy);
        }
        if (shortfall <= 0) break;
      }
      // Don't take anything back if the whole group still won't fit.
      if (shortfall > 0) continue;
      for (final victim in victims) {
        remove(victim);
      }
    }
    additions.add(
      AutomaticCandidate(
        workId: workId,
        subscriptionSeriesId: series,
        files: missing,
      ),
    );
    reserved += needed;
  }

  return AutomaticPlan(
    additions: additions,
    evictions: [for (final id in removed) ...home[id]!],
    promotions: [
      for (final MapEntry(key: id, value: (origin, series))
          in ownership.entries)
        if (!removed.contains(id))
          for (final item in home[id]!)
            if (item.origin != origin || item.subscriptionSeriesId != series)
              item.copyWith(origin: origin, subscriptionSeriesId: series),
    ],
  );
}

int _reservation(OfflineItem item) =>
    item.origin == OfflineOrigin.manual || item.status == OfflineStatus.failed
    ? 0
    : item.sizeBytes;

bool _isUnusedPrediction(OfflineItem item) =>
    item.origin == OfflineOrigin.smart &&
    item.isFinished &&
    !item.played &&
    item.positionMs == 0;

List<WantedFile> _missingParts(
  AutomaticCandidate candidate,
  List<OfflineItem> parts,
  Set<String> linkedKeys,
) {
  final offered = <String>{};
  for (final file in candidate.files) {
    if (file.work.id != candidate.workId ||
        file.work.server != null ||
        file.partIndex < 0 ||
        file.partIndex >= candidate.files.length ||
        file.sizeBytes <= 0 ||
        file.url.isEmpty ||
        linkedKeys.contains(file.key) ||
        !offered.add(file.key)) {
      return const [];
    }
  }
  final held = <String>{};
  for (final part in parts) {
    if (!offered.contains(part.key) ||
        (part.status == OfflineStatus.failed &&
            part.origin == OfflineOrigin.manual)) {
      return const [];
    }
    if (part.status != OfflineStatus.failed) held.add(part.key);
  }
  return [
    for (final file in candidate.files)
      if (!held.contains(file.key)) file,
  ];
}
