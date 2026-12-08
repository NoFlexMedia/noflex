// SPDX-License-Identifier: AGPL-3.0-only
//
// The setup guide's steps in the order they teach, and how far an
// administrator has come, as the web's `$lib/setup.svelte.ts`. Progress is the
// `admin.setupGuide` preference in the web's shape, so a guide started in a
// browser carries on here and the other way round.

/// Preference key: the steps seen and whether the guide was finished.
const setupGuideKey = 'admin.setupGuide';

enum SetupChapter {
  basics('The basics'),
  media('Your media'),
  running('How it runs'),
  people('Your people');

  const SetupChapter(this.label);
  final String label;
}

/// Each step's [key] is the web's `?step=`, and what progress records. The
/// order is the lesson: what the server is, what it can do, where details
/// come from before media arrives, what it learns from that media, and only
/// then who it's for.
enum SetupStep {
  hello(SetupChapter.basics, 'Welcome'),
  hardware(SetupChapter.basics, 'This server'),
  sources(SetupChapter.media, 'Where details come from'),
  libraries(SetupChapter.media, 'Libraries'),
  smart(SetupChapter.media, 'Search and skipping'),
  photos(SetupChapter.media, 'Photos'),
  priorities(SetupChapter.running, 'Priorities'),
  keys(SetupChapter.running, 'Encryption keys'),
  requests(SetupChapter.people, 'Discover and requests'),
  sharing(SetupChapter.people, 'Sharing'),
  apps(SetupChapter.people, 'The apps'),
  done(SetupChapter.people, 'All set');

  const SetupStep(this.chapter, this.label);
  final SetupChapter chapter;
  final String label;

  String get key => name;

  static SetupStep? byKey(String key) {
    for (final step in values) {
      if (step.key == key) return step;
    }
    return null;
  }
}

/// The steps an administrator has seen, by key, and whether they finished.
class SetupProgress {
  const SetupProgress({this.seen = const [], this.finished = false});

  /// Read from the preference's value, forgiving anything malformed.
  factory SetupProgress.fromJson(Object? value) {
    if (value is! Map) return const SetupProgress();
    final seen = value['seen'];
    return SetupProgress(
      seen: seen is List
          ? [for (final key in seen) ?(key is String ? key : null)]
          : const [],
      finished: value['finished'] == true,
    );
  }

  static final all = SetupProgress(
    seen: [for (final step in SetupStep.values) step.key],
    finished: true,
  );

  /// In the order seen; keys this app doesn't know are kept for the web.
  final List<String> seen;
  final bool finished;

  bool saw(SetupStep step) => seen.contains(step.key);

  SetupProgress seeing(SetupStep step) => saw(step)
      ? this
      : SetupProgress(seen: [...seen, step.key], finished: finished);

  /// Steps not yet seen, for Administration's reminder; the summary at the
  /// end doesn't count.
  int get remaining => finished
      ? 0
      : SetupStep.values
            .take(SetupStep.values.length - 1)
            .where((step) => !saw(step))
            .length;

  /// Where a guide opened without a step lands: a fresh one at the start, one
  /// coming back at the first step not seen.
  SetupStep get landing => finished || seen.isEmpty
      ? SetupStep.hello
      : SetupStep.values.firstWhere(
          (step) => !saw(step),
          orElse: () => SetupStep.done,
        );

  Map<String, Object> toJson() => {'seen': seen, 'finished': finished};

  @override
  bool operator ==(Object other) =>
      other is SetupProgress &&
      other.finished == finished &&
      other.seen.length == seen.length &&
      other.seen.indexed.every((entry) => seen[entry.$1] == entry.$2);

  @override
  int get hashCode => Object.hash(finished, Object.hashAll(seen));
}
