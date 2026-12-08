// SPDX-License-Identifier: AGPL-3.0-only
//
// A book's files: read fresh from the server, whose URLs last six hours, or
// from this device once downloaded. An audiobook downloaded here keeps its
// parts' lengths and chapters beside them, so it plays with no server at all.

import 'dart:convert';
import 'dart:io';

import 'package:ferry/ferry.dart';
import 'package:path/path.dart' as p;
import 'package:path_provider/path_provider.dart';

import '../../di.dart';
import '../../graphql/queries/__generated__/book_files.req.gql.dart';
import '../../graphql/queries/__generated__/work_detail.req.gql.dart';
import '../../models/work.dart';
import '../../services/graphql.dart';
import '../../services/tokens.dart';
import '../../services/toast_service.dart';
import '../downloads/downloads_service.dart';
import 'books.dart';

class BookFile {
  const BookFile({
    required this.id,
    required this.editionId,
    required this.path,
    required this.partIndex,
    required this.sizeBytes,
    required this.format,
    required this.durationMs,
    this.url,
  });

  final String id;
  final String editionId;
  final String path;
  final int partIndex;
  final int sizeBytes;

  /// `epub`, `pdf`, `m4b`…
  final String format;
  final int durationMs;

  /// Absolute, with its token; null once the server stops offering one.
  final String? url;

  String get name => p.basename(path);
}

String absoluteOn(String url, ServerRef? server) =>
    server != null && url.startsWith('/')
    ? '${server.origin}$url'
    : getIt<TokenStore>().absolute(url);

/// An edition's files, with URLs fresh enough to open now.
Future<List<BookFile>> fetchBookFiles(
  String editionId, {
  ServerRef? server,
}) async {
  final data = await getIt<GraphqlService>().run(
    GBookFilesReq(
      (b) => b
        ..fetchPolicy = FetchPolicy.NetworkOnly
        ..vars.edition = editionId,
    ),
    server: server,
  );
  return [
    for (final file in data.mediaFiles)
      BookFile(
        id: file.id,
        editionId: file.editionId,
        path: file.path,
        partIndex: file.partIndex,
        sizeBytes: file.sizeBytes,
        format: fileFormat(file.path, file.container),
        durationMs: partDuration(file.probe.value),
        url: file.fileUrl == null ? null : absoluteOn(file.fileUrl!, server),
      ),
  ];
}

/// The edition to read or play when the viewer hasn't picked one: the first
/// in the server's order.
Future<String?> firstEditionOf(WorkSummary work) async {
  final detail = await getIt<GraphqlService>().run(
    GWorkDetailReq(
      (b) => b
        ..fetchPolicy = FetchPolicy.CacheFirst
        ..vars.id = work.id,
    ),
    server: work.server,
  );
  final editions = detail.editions;
  return editions.isEmpty ? null : editions.first.id;
}

// ---- on this device ------------------------------------------------------------

/// What a downloaded book needs beyond its files, kept beside them.
class OfflineBook {
  const OfflineBook({
    required this.format,
    this.parts = const [],
    this.chapters = const [],
  });

  factory OfflineBook.fromJson(Map<String, dynamic> json) => OfflineBook(
    format: json['format'] as String? ?? '',
    parts: [
      for (final part in json['parts'] as List? ?? const [])
        (
          partIndex: (part as Map)['partIndex'] as int,
          durationMs: part['durationMs'] as int,
        ),
    ],
    chapters: [
      for (final chapter in json['chapters'] as List? ?? const [])
        BookChapter(
          (chapter as Map)['positionMs'] as int,
          chapter['title'] as String?,
        ),
    ],
  );

  final String format;
  final List<({int partIndex, int durationMs})> parts;
  final List<BookChapter> chapters;

  Map<String, dynamic> toJson() => {
    'format': format,
    'parts': [
      for (final part in parts)
        {'partIndex': part.partIndex, 'durationMs': part.durationMs},
    ],
    'chapters': [
      for (final chapter in chapters)
        {'positionMs': chapter.positionMs, 'title': chapter.title},
    ],
  };
}

Future<File?> _sidecar(String workId) async {
  final account = getIt<TokenStore>().activeId.peek();
  if (account == null) return null;
  final base = await getApplicationSupportDirectory();
  return File(
    p.join(base.path, offlineDirectory(account), '$workId.book.json'),
  );
}

Future<OfflineBook?> offlineBook(String workId) async {
  try {
    final file = await _sidecar(workId);
    if (file == null || !file.existsSync()) return null;
    return OfflineBook.fromJson(
      (jsonDecode(await file.readAsString()) as Map).cast<String, dynamic>(),
    );
  } on Exception {
    return null;
  }
}

/// The downloaded files of [workId], by part, once every part is here.
Future<Map<int, String>?> offlinePaths(String workId, {int parts = 1}) async {
  final downloads = getIt<DownloadsService>();
  final finished = {
    for (final item in downloads.itemsFor(workId))
      if (item.isFinished) item.partIndex: item,
  };
  if (finished.length < parts) return null;
  final paths = <int, String>{};
  for (final entry in finished.entries) {
    final path = await downloads.localPathOf(entry.value);
    if (path == null || !File(path).existsSync()) return null;
    paths[entry.key] = path;
  }
  return paths;
}

/// Keep [work] on this device: an ebook's file in the reader's best format
/// (or [fileId]), or every part of an audiobook.
Future<void> downloadBook(
  WorkSummary work, {
  String? editionId,
  String? fileId,
  List<BookChapter> chapters = const [],
}) async {
  await getIt<ToastService>().attempt(() async {
    final edition = editionId ?? await firstEditionOf(work);
    if (edition == null) {
      throw ApiError('“${work.title}” has no files to download yet.');
    }
    final files = await fetchBookFiles(edition, server: work.server);
    final audio = isAudiobookKind(work.kind);
    final chosen = audio
        ? _onePerPart(files)
        : [
            if (fileId != null)
              ...files.where((file) => file.id == fileId)
            else if (files.isNotEmpty)
              readingOrder(files, (file) => file.format).first,
          ];
    if (chosen.isEmpty || chosen.any((file) => file.url == null)) {
      throw ApiError('“${work.title}” has no files to download yet.');
    }
    // From a card there's no page to say which chapters the recording has.
    final marks = audio && chapters.isEmpty
        ? await _chaptersOf(work, edition)
        : chapters;
    final sidecar = await _sidecar(work.id);
    if (sidecar != null) {
      await sidecar.parent.create(recursive: true);
      await sidecar.writeAsString(
        jsonEncode(
          OfflineBook(
            format: chosen.first.format,
            parts: [
              for (final file in chosen)
                (partIndex: file.partIndex, durationMs: file.durationMs),
            ],
            chapters: marks,
          ).toJson(),
        ),
      );
    }
    await getIt<DownloadsService>().keepBook(work, [
      for (final file in chosen)
        (
          mediaId: file.id,
          partIndex: file.partIndex,
          extension: file.format.isEmpty ? 'bin' : file.format,
        ),
    ]);
  }, success: 'Downloading “${work.title}”');
}

Future<List<BookChapter>> _chaptersOf(WorkSummary work, String edition) async {
  final detail = await getIt<GraphqlService>().run(
    GWorkDetailReq(
      (b) => b
        ..fetchPolicy = FetchPolicy.CacheFirst
        ..vars.id = work.id,
    ),
    server: work.server,
  );
  return [
    for (final item in detail.editions)
      if (item.id == edition)
        for (final chapter in item.chapters)
          BookChapter(chapter.positionMs, chapter.title),
  ];
}

List<BookFile> _onePerPart(List<BookFile> files) {
  final byPart = <int, BookFile>{};
  for (final file in files) {
    byPart.putIfAbsent(file.partIndex, () => file);
  }
  return byPart.values.toList()
    ..sort((a, b) => a.partIndex.compareTo(b.partIndex));
}
