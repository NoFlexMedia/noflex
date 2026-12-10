// SPDX-License-Identifier: AGPL-3.0-only

import '../../models/work.dart';
import '../books/books.dart';

/// What a download is kept for, in its kind's words: a film is watched, a
/// book read, an audiobook listened to. Downloads and offline copy word
/// themselves from here, never with "watch" for everything.
enum OfflineUse {
  watch('watch'),
  read('read'),
  listen('listen');

  const OfflineUse(this.verb);

  final String verb;

  static OfflineUse of(String kind) => isEbookKind(kind)
      ? read
      : isAudiobookKind(kind)
      ? listen
      : watch;

  /// "Ready to read": finished downloads, and what their notification says.
  String get ready => 'Ready to $verb';
}

enum OfflineStatus { queued, downloading, paused, complete, failed }

/// Who decided this title should be on the device. Manual copies stay until
/// the viewer removes them.
enum OfflineOrigin { smart, manual, subscription }

class OfflineSubtitle {
  const OfflineSubtitle({
    required this.index,
    required this.fileName,
    this.language,
    this.title,
    this.forced = false,
    this.isDefault = false,
    this.offsetMs = 0,
    this.shiftUnsaved = false,
  });

  factory OfflineSubtitle.fromJson(Map<String, dynamic> json) =>
      OfflineSubtitle(
        index: json['index'] as int,
        fileName: json['fileName'] as String,
        language: json['language'] as String?,
        title: json['title'] as String?,
        forced: json['forced'] as bool? ?? false,
        isDefault: json['default'] as bool? ?? false,
        offsetMs: json['offsetMs'] as int? ?? 0,
        shiftUnsaved: json['shiftUnsaved'] as bool? ?? false,
      );

  final int index;

  /// The track as the server sends it, unshifted.
  final String fileName;
  final String? language;
  final String? title;
  final bool forced;
  final bool isDefault;

  /// How far the viewer shifts it, later when positive: as the server had it
  /// when this was downloaded, or as they've moved it since.
  final int offsetMs;

  /// [offsetMs] was moved away from the server, which hasn't heard yet.
  final bool shiftUnsaved;

  OfflineSubtitle withShift(int offsetMs, {required bool unsaved}) =>
      OfflineSubtitle(
        index: index,
        fileName: fileName,
        language: language,
        title: title,
        forced: forced,
        isDefault: isDefault,
        offsetMs: offsetMs,
        shiftUnsaved: unsaved,
      );

  Map<String, dynamic> toJson() => {
    'index': index,
    'fileName': fileName,
    'language': language,
    'title': title,
    'forced': forced,
    'default': isDefault,
    'offsetMs': offsetMs,
    'shiftUnsaved': shiftUnsaved,
  };
}

/// One file held, or being fetched, for offline. Parts of a multi-file title are
/// separate entries.
class OfflineItem {
  const OfflineItem({
    required this.accountId,
    required this.work,
    required this.partIndex,
    required this.origin,
    required this.status,
    required this.sizeBytes,
    required this.fileName,
    required this.addedAt,
    this.directory,
    this.serverId,
    this.subscriptionSeriesId,
    this.mediaId,
    this.progress = 0,
    this.optimized = false,
    this.subtitles = const [],
    this.posterFile,
    this.positionMs = 0,
    this.played = false,
    this.error,
  });

  factory OfflineItem.fromJson(Map<String, dynamic> json) => OfflineItem(
    accountId: json['account'] as String,
    work: WorkSummary.fromJson((json['work'] as Map).cast<String, dynamic>()),
    partIndex: json['partIndex'] as int,
    origin: OfflineOrigin.values.byName(json['origin'] as String),
    status: OfflineStatus.values.byName(json['status'] as String),
    sizeBytes: json['sizeBytes'] as int,
    fileName: json['fileName'] as String,
    addedAt: DateTime.parse(json['addedAt'] as String),
    directory: json['directory'] as String?,
    serverId: json['serverId'] as String?,
    subscriptionSeriesId: json['subscriptionSeriesId'] as String?,
    mediaId: json['mediaId'] as String?,
    progress: (json['progress'] as num?)?.toDouble() ?? 0,
    optimized: json['optimized'] as bool? ?? false,
    subtitles: [
      for (final subtitle in json['subtitles'] as List? ?? const [])
        OfflineSubtitle.fromJson((subtitle as Map).cast<String, dynamic>()),
    ],
    posterFile: json['posterFile'] as String?,
    positionMs: json['positionMs'] as int? ?? 0,
    played: json['played'] as bool? ?? false,
    error: json['error'] as String?,
  );

  /// Whose download this is. Several people can be signed in on one device, and
  /// each keeps their own: the same title twice is two files and two transfers.
  final String accountId;
  final WorkSummary work;
  final int partIndex;
  final OfflineOrigin origin;
  final OfflineStatus status;
  final int sizeBytes;
  final String fileName;
  final DateTime addedAt;

  /// An absolute folder the viewer chose; null for the app's own storage, whose
  /// absolute path moves between launches on iOS and so is never stored.
  final String? directory;

  /// The linked server it came from; null for the home server.
  final String? serverId;

  /// The series responsible for a subscription copy, including while paused.
  final String? subscriptionSeriesId;

  /// The selected source, so a manual retry can ask for a fresh URL.
  final String? mediaId;
  final double progress;
  final bool optimized;
  final List<OfflineSubtitle> subtitles;
  final String? posterFile;
  final int positionMs;
  final bool played;
  final String? error;

  String get key => '${work.id}-$partIndex';

  /// The background downloader's id for this file's transfer. The downloader is
  /// one for the whole device, so the account is part of it.
  String get taskId => '$accountId-$key';

  bool get isFinished => status == OfflineStatus.complete;

  OfflineItem copyWith({
    OfflineOrigin? origin,
    String? subscriptionSeriesId,
    String? mediaId,
    OfflineStatus? status,
    int? sizeBytes,
    double? progress,
    bool? optimized,
    int? positionMs,
    bool? played,
    String? error,
    bool clearError = false,
    String? posterFile,
    List<OfflineSubtitle>? subtitles,
  }) => OfflineItem(
    accountId: accountId,
    work: work,
    partIndex: partIndex,
    origin: origin ?? this.origin,
    status: status ?? this.status,
    sizeBytes: sizeBytes ?? this.sizeBytes,
    fileName: fileName,
    addedAt: addedAt,
    directory: directory,
    serverId: serverId,
    subscriptionSeriesId: origin != null && origin != OfflineOrigin.subscription
        ? null
        : subscriptionSeriesId ?? this.subscriptionSeriesId,
    mediaId: mediaId ?? this.mediaId,
    progress: progress ?? this.progress,
    optimized: optimized ?? this.optimized,
    subtitles: subtitles ?? this.subtitles,
    posterFile: posterFile ?? this.posterFile,
    positionMs: positionMs ?? this.positionMs,
    played: played ?? this.played,
    error: clearError ? null : (error ?? this.error),
  );

  Map<String, dynamic> toJson() => {
    'account': accountId,
    'work': work.toJson(),
    'partIndex': partIndex,
    'origin': origin.name,
    'status': status.name,
    'sizeBytes': sizeBytes,
    'fileName': fileName,
    'addedAt': addedAt.toIso8601String(),
    'directory': directory,
    'serverId': serverId,
    if (subscriptionSeriesId != null)
      'subscriptionSeriesId': subscriptionSeriesId,
    'mediaId': mediaId,
    'progress': progress,
    'optimized': optimized,
    'subtitles': [for (final subtitle in subtitles) subtitle.toJson()],
    'posterFile': posterFile,
    'positionMs': positionMs,
    'played': played,
    'error': error,
  };
}

/// A position watched without the server, carried over once it's back.
class PendingReport {
  const PendingReport({
    required this.workId,
    required this.positionMs,
    this.played = false,
    this.serverId,
  });

  factory PendingReport.fromJson(Map<String, dynamic> json) => PendingReport(
    workId: json['workId'] as String,
    positionMs: json['positionMs'] as int,
    played: json['played'] as bool? ?? false,
    serverId: json['serverId'] as String?,
  );

  final String workId;
  final int positionMs;
  final bool played;
  final String? serverId;

  (String?, String) get target => (serverId, workId);

  Map<String, dynamic> toJson() => {
    'workId': workId,
    'positionMs': positionMs,
    'played': played,
    'serverId': serverId,
  };
}

/// A file the server wants this device to hold.
class WantedFile {
  const WantedFile({
    required this.work,
    required this.partIndex,
    required this.url,
    required this.sizeBytes,
    this.optimized = false,
    this.subtitles = const [],
    this.extension = 'mkv',
  });

  final WorkSummary work;
  final int partIndex;
  final String url;
  final int sizeBytes;
  final bool optimized;
  final List<WantedSubtitle> subtitles;

  /// The file's own, so a book keeps the format the reader and other apps
  /// know it by; a film's download is always Matroska.
  final String extension;

  String get key => '${work.id}-$partIndex';
}

class WantedSubtitle {
  const WantedSubtitle({
    required this.index,
    required this.url,
    this.language,
    this.title,
    this.forced = false,
    this.isDefault = false,
    this.offsetMs = 0,
  });

  final int index;
  final String url;
  final String? language;
  final String? title;
  final bool forced;
  final bool isDefault;
  final int offsetMs;
}
