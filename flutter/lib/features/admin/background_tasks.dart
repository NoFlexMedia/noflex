// SPDX-License-Identifier: AGPL-3.0-only
//
// Names for the server's background sweeps (`serverActivity.tasks`), shared by
// the status row and the Indexing section, as the web's
// `lib/backgroundTasks.ts`.

import 'package:intl/intl.dart';

const taskLabels = {
  'METADATA': 'Metadata',
  'EPISODE_THUMBNAILS': 'Episode thumbnails',
  'MOVIE_ART': 'Film artwork',
  'TRICKPLAY': 'Seek previews',
  'SEGMENTS': 'Intros and credits',
  'PHOTO_IMPORTS': 'Photo imports',
};

const taskAbout = {
  'METADATA': 'Matches new titles with metadata providers, then fills in artwork and ratings.',
  'EPISODE_THUMBNAILS':
      'Grabs a frame for episodes whose files bring no thumbnail.',
  'MOVIE_ART':
      'Makes a poster and backdrop for films nothing else has art for.',
  'TRICKPLAY': 'Renders the previews shown while seeking.',
  'SEGMENTS': 'Finds intros, recaps and credits so they can be skipped.',
  'PHOTO_IMPORTS':
      'Brings Google Takeouts and attached server folders into people’s '
      'Photos libraries.',
};

const stepLabels = {
  'MATCHING_TITLES': 'Matching films and series',
  'MATCHING_SEASONS': 'Matching seasons',
  'MATCHING_EPISODES': 'Matching episodes',
  'FETCHING_ARTWORK': 'Fetching artwork',
  'FETCHING_RATINGS': 'Fetching ratings',
  'EPISODE_THUMBNAILS': 'Making episode thumbnails',
  'MOVIE_ART': 'Making film artwork',
  'TRICKPLAY': 'Rendering seek previews',
  'AUDIO_PRINTS': 'Fingerprinting episode audio',
  'DETECTING_SEGMENTS': 'Comparing episodes',
  'READING_CREDITS': 'Reading credits from the picture',
  'LISTING_PHOTOS': 'Reading what an import holds',
  'IMPORTING_PHOTOS': 'Importing photos',
};

/// The title a run has in hand, as its label needs it.
typedef TaskWork = ({
  String kind,
  String title,
  int? year,
  String? seriesTitle,
  int? indexNumber,
  int? indexEnd,
  int? parentIndex,
});

/// A running sweep, as the status row and the Indexing section need it.
typedef TaskRun = ({
  String kind,
  String? step,
  int stepDone,
  int? stepTotal,
  int done,
  bool waiting,
  TaskWork? work,
});

final _episodeNumber = RegExp(r'^episode \d+$', caseSensitive: false);
final _count = NumberFormat.decimalPattern();

/// "Andor · S2 · E1, One Year Later" for an episode; a film is its title.
String workLabel(TaskWork work) {
  final series = work.seriesTitle;
  if (work.kind == 'EPISODE' && series != null) {
    final number = work.indexNumber;
    final episode = number == null
        ? ''
        : work.indexEnd != null
        ? 'E$number–${work.indexEnd}'
        : 'E$number';
    final code = work.parentIndex != null && episode.isNotEmpty
        ? 'S${work.parentIndex} · $episode'
        : episode;
    final title = _episodeNumber.hasMatch(work.title) ? '' : work.title;
    return [
      [series, code].where((part) => part.isNotEmpty).join(' · '),
      title,
    ].where((part) => part.isNotEmpty).join(', ');
  }
  if (work.kind == 'SEASON' && series != null) return '$series · ${work.title}';
  return work.year == null ? work.title : '${work.title} (${work.year})';
}

/// "412 of 7,930" when the step knows its size, else "412 done".
String stepProgress(int done, int? total) {
  if (total != null) return '${_count.format(done)} of ${_count.format(total)}';
  return done > 0 ? '${_count.format(done)} done' : '';
}

/// A run with something in hand, as opposed to a sweep checking and finding
/// nothing.
bool isWorking(TaskRun run) =>
    run.work != null || run.done > 0 || run.waiting || (run.stepTotal ?? 0) > 0;
