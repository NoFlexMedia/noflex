// SPDX-License-Identifier: AGPL-3.0-only
//
// Carrying a file to its signed URL: in process, where `Content-Range` can
// carry on from an offset, or as a system background transfer on a phone,
// which keeps going with the app suspended but always sends the whole file.

import 'dart:async';
import 'dart:convert';
import 'dart:io';

import 'package:background_downloader/background_downloader.dart';

import 'upload_queue.dart';

/// The downloader's group for photo uploads, apart from media downloads.
const photoUploadGroup = 'photoUploads';

SendResult _fromStatus(int status, String body) {
  if (status == HttpStatus.created || status == HttpStatus.ok) {
    return SendResult(SendOutcome.landed, workId: _workIdOf(body));
  }
  if (status == HttpStatus.conflict && body.contains('already has')) {
    return const SendResult(SendOutcome.alreadyHas);
  }
  if (status == HttpStatus.accepted || status == HttpStatus.conflict) {
    return const SendResult(SendOutcome.stoppedShort);
  }
  if (status == HttpStatus.unsupportedMediaType) {
    return const SendResult(SendOutcome.unreadable);
  }
  return SendResult(
    SendOutcome.refused,
    message: body.isNotEmpty ? body : 'The server refused it ($status).',
  );
}

/// The photo a finished upload became, from the server's `{"workId"}`.
String? _workIdOf(String body) {
  try {
    final json = jsonDecode(body);
    return json is Map && json['workId'] is String
        ? json['workId'] as String
        : null;
  } on FormatException {
    return null;
  }
}

/// One `PUT` from the app itself.
class HttpTransport implements UploadTransport {
  HttpTransport({HttpClient? client}) : _client = client ?? HttpClient();

  final HttpClient _client;

  @override
  int get concurrency => 3;

  @override
  Future<SendResult> send({
    required String key,
    required String url,
    required String path,
    required int size,
    required int offset,
    required void Function(int sent) onProgress,
  }) async {
    try {
      final request = await _client.openUrl('PUT', Uri.parse(url));
      request.headers
        ..contentType = ContentType('application', 'octet-stream')
        ..contentLength = size - offset;
      if (offset > 0) {
        request.headers.set(
          HttpHeaders.contentRangeHeader,
          'bytes $offset-*/$size',
        );
      }
      var sent = offset;
      await request.addStream(
        File(path).openRead(offset).map((chunk) {
          sent += chunk.length;
          onProgress(sent);
          return chunk;
        }),
      );
      final response = await request.close();
      final body = await response.transform(utf8.decoder).join();
      return _fromStatus(response.statusCode, body.trim());
    } on IOException catch (cause) {
      return SendResult(
        SendOutcome.stoppedShort,
        message: 'The connection dropped: $cause',
      );
    }
  }
}

/// A system background transfer for a fresh upload, which the system
/// finishes with the app suspended; carrying on from an offset goes in
/// process, since a background upload can only send a whole file.
class BackgroundTransport implements UploadTransport {
  BackgroundTransport({
    required this.account,
    required this.wifiOnly,
    HttpTransport? fallback,
  }) : _fallback = fallback ?? HttpTransport();

  /// Whose library this sends to. The downloader's records outlive the app
  /// and are shared by every profile on the phone, so each task names it.
  final String account;
  final bool Function() wifiOnly;
  final HttpTransport _fallback;
  final _waiting = <String, Completer<SendResult>>{};
  final _progress = <String, void Function(int sent)>{};
  final _sizes = <String, int>{};

  @override
  int get concurrency => 4;

  /// The downloader's task for [key], sent to [account]'s library.
  static String taskIdOf(String account, String key) => 'photo:$account:$key';

  /// The key of [taskId] when it's one of [account]'s; null for another
  /// profile's.
  static String? keyOf(String account, String taskId) {
    final prefix = 'photo:$account:';
    return taskId.startsWith(prefix) ? taskId.substring(prefix.length) : null;
  }

  /// Status from the downloader, for the group this owns.
  void onStatus(TaskStatusUpdate update) {
    final waiting = _waiting[update.task.taskId];
    if (waiting == null) return;
    final result = resultOf(
      update.status,
      update.exception,
      update.responseStatusCode,
      update.responseBody,
    );
    if (result == null) return;
    _waiting.remove(update.task.taskId);
    _progress.remove(update.task.taskId);
    _sizes.remove(update.task.taskId);
    waiting.complete(result);
  }

  void onProgress(TaskProgressUpdate update) {
    final size = _sizes[update.task.taskId];
    if (size == null || update.progress < 0) return;
    _progress[update.task.taskId]?.call((update.progress * size).round());
  }

  /// What a finished transfer means; null while it's still going.
  static SendResult? resultOf(
    TaskStatus status,
    TaskException? exception,
    int? code,
    String? body,
  ) {
    switch (status) {
      case TaskStatus.complete:
        // The downloader calls any 2xx complete, and the server answers an
        // upload that stopped short with 202: without the code, it's only
        // where the server stands that says.
        return code == null
            ? const SendResult(
                SendOutcome.stoppedShort,
                message: 'The server didn’t say whether all of it arrived.',
              )
            : _fromStatus(code, body ?? '');
      case TaskStatus.failed:
      case TaskStatus.notFound:
        final httpCode =
            code ??
            (exception is TaskHttpException
                ? exception.httpResponseCode
                : null);
        if (httpCode != null && httpCode > 0) {
          return _fromStatus(httpCode, body ?? exception?.description ?? '');
        }
        return SendResult(
          SendOutcome.stoppedShort,
          message: exception?.description ?? 'The upload stopped.',
        );
      case TaskStatus.canceled:
        return const SendResult(SendOutcome.refused, message: 'Cancelled');
      case TaskStatus.enqueued:
      case TaskStatus.running:
      case TaskStatus.waitingToRetry:
      case TaskStatus.paused:
        return null;
    }
  }

  @override
  Future<SendResult> send({
    required String key,
    required String url,
    required String path,
    required int size,
    required int offset,
    required void Function(int sent) onProgress,
  }) async {
    if (offset > 0) {
      return _fallback.send(
        key: key,
        url: url,
        path: path,
        size: size,
        offset: offset,
        onProgress: onProgress,
      );
    }
    final id = taskIdOf(account, key);
    final done = Completer<SendResult>();
    _waiting[id] = done;
    _progress[id] = onProgress;
    _sizes[id] = size;
    final enqueued = await FileDownloader().enqueue(
      photoUploadTask(id: id, url: url, path: path, wifiOnly: wifiOnly()),
    );
    if (!enqueued) {
      _waiting.remove(id);
      return const SendResult(
        SendOutcome.stoppedShort,
        message: 'Couldn’t start the upload.',
      );
    }
    return done.future;
  }
}

UploadTask photoUploadTask({
  required String id,
  required String url,
  required String path,
  required bool wifiOnly,
}) => UploadTask.fromFile(
  file: File(path),
  taskId: id,
  url: url,
  httpRequestMethod: 'PUT',
  post: 'binary',
  mimeType: 'application/octet-stream',
  group: photoUploadGroup,
  updates: Updates.statusAndProgress,
  requiresWiFi: wifiOnly,
  retries: 2,
);

/// What the downloader's records say of [account]'s uploads: the keys still
/// going, which mustn't be sent twice, and the finished tasks, whose records
/// can go. Other profiles' records are left for them. A finished record says
/// nothing of whether the file landed: it keeps no HTTP status, and the
/// server answers 202 to an upload cut short. Asking the library by
/// checksum decides that.
({Set<String> going, List<String> finished}) uploadRecordsOf(
  String account,
  Iterable<({String taskId, TaskStatus status})> records,
) {
  final going = <String>{};
  final finished = <String>[];
  for (final record in records) {
    final key = BackgroundTransport.keyOf(account, record.taskId);
    if (key == null) continue;
    if (record.status.isFinalState) {
      finished.add(record.taskId);
    } else {
      going.add(key);
    }
  }
  return (going: going, finished: finished);
}

/// [uploadRecordsOf] the downloader's own records, removing the finished.
Future<Set<String>> reconcileUploadRecords(String account) async {
  final database = FileDownloader().database;
  final records = await database.allRecords(group: photoUploadGroup);
  final (:going, :finished) = uploadRecordsOf(account, [
    for (final record in records)
      (taskId: record.taskId, status: record.status),
  ]);
  for (final taskId in finished) {
    await database.deleteRecordWithId(taskId);
  }
  return going;
}
