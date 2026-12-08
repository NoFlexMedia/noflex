// SPDX-License-Identifier: AGPL-3.0-only
//
// Bringing a Google Takeout in, as the web's `TakeoutImport.svelte` and
// `takeout.svelte.ts`: the archives are named to `beginTakeoutImport`, each
// is sent as one `PUT` to its signed URL, carrying on from `HEAD`'s
// `Upload-Offset` after a drop, and the server imports once the last is
// whole. Sending outlives the sheet; the import outlives the app.

import 'dart:async';
import 'dart:convert';
import 'dart:io';

import 'package:file_picker/file_picker.dart';
import 'package:ferry/ferry.dart';
import 'package:material_ui/material_ui.dart';
import 'package:intl/intl.dart';
import 'package:path/path.dart' as p;
import 'package:phosphor_icons/phosphor_icons.dart';
import 'package:signals_flutter/signals_flutter.dart';

import '../../di.dart';
import '../../graphql/__generated__/schema.schema.gql.dart';
import '../../graphql/queries/__generated__/begin_takeout_import.req.gql.dart';
import '../../graphql/queries/__generated__/cancel_photo_import.req.gql.dart';
import '../../graphql/queries/__generated__/photo_imports.req.gql.dart';
import '../../graphql/queries/__generated__/photo_imports_live.req.gql.dart';
import '../../graphql/queries/fragments/__generated__/photo_import_fields.data.gql.dart';
import '../../graphql/query.dart';
import '../../services/graphql.dart';
import '../../services/nav_service.dart';
import '../../services/toast_service.dart';
import '../../services/tokens.dart';
import '../../theme.dart';
import '../../utils/format.dart';
import '../../widgets/nf_button.dart';
import '../../widgets/nf_state.dart';
import 'backup/photo_api.dart';
import 'photos_service.dart';

/// One archive being sent, and how far it's got.
class ArchiveProgress {
  const ArchiveProgress(this.name, this.size, {this.sent = 0});
  final String name;
  final int size;
  final int sent;
}

const _active = {
  GPhotoImportState.RECEIVING,
  GPhotoImportState.QUEUED,
  GPhotoImportState.RUNNING,
};

class TakeoutSender {
  final archives = signal<List<ArchiveProgress>>(const []);
  final sending = signal(false);
  final error = signal<String?>(null);
  final imports = signal<List<GPhotoImportFields>>(const []);

  /// Whether anything is under way: sending, or importing on the server.
  late final active = computed(
    () =>
        sending.value ||
        imports.value.any((import) => _active.contains(import.state)),
  );

  HttpClient? _client;
  var _cancelled = false;

  Future<void> refresh() async {
    final data = await getIt<GraphqlService>().run(
      GPhotoImportsReq((b) => b..fetchPolicy = FetchPolicy.NoCache),
    );
    imports.value = data.photoImports.toList();
  }

  Future<void> send(List<File> files) async {
    if (sending.value || files.isEmpty) return;
    _cancelled = false;
    batch(() {
      error.value = null;
      sending.value = true;
      archives.value = [
        for (final file in files)
          ArchiveProgress(p.basename(file.path), file.lengthSync()),
      ];
    });
    try {
      final data = await getIt<GraphqlService>().run(
        GBeginTakeoutImportReq(
          (b) => b.vars.archives.addAll([
            for (final archive in archives.value)
              GTakeoutArchiveInput(
                (b) => b
                  ..fileName = archive.name
                  ..sizeBytes = archive.size,
              ),
          ]),
        ),
      );
      final urls = data.beginTakeoutImport.uploadUrls;
      await refresh();
      for (final (index, file) in files.indexed) {
        await _sendOne(file, getIt<TokenStore>().absolute(urls[index]), index);
        if (_cancelled) return;
      }
    } on Exception catch (cause) {
      if (!_cancelled) error.value = cause.toString();
    } finally {
      sending.value = false;
      _client?.close(force: true);
      _client = null;
      unawaited(refresh().catchError((Object _) {}));
    }
  }

  /// Stop sending; the import itself is cancelled on the server.
  void stop() {
    _cancelled = true;
    _client?.close(force: true);
  }

  void _progress(int index, int sent) {
    final list = [...archives.value];
    final archive = list[index];
    list[index] = ArchiveProgress(archive.name, archive.size, sent: sent);
    archives.value = list;
  }

  Future<void> _sendOne(File file, String url, int index) async {
    final size = file.lengthSync();
    var offset = 0;
    for (var attempt = 0; ; attempt++) {
      final status = await _put(file, url, offset, size, index);
      if (status == HttpStatus.created || status == HttpStatus.ok) {
        _progress(index, size);
        return;
      }
      if (_cancelled) return;
      if (attempt >= 5 ||
          ![0, HttpStatus.accepted, HttpStatus.conflict].contains(status)) {
        throw HttpException(
          'The server refused ${p.basename(file.path)} ($status).',
        );
      }
      offset = await uploadOffset(url);
    }
  }

  /// One `PUT` from [offset]; the status, or 0 when the connection dropped.
  Future<int> _put(
    File file,
    String url,
    int offset,
    int size,
    int index,
  ) async {
    final client = _client ??= HttpClient();
    try {
      final request = await client.openUrl('PUT', Uri.parse(url));
      request.headers
        ..contentType = ContentType('application', 'zip')
        ..contentLength = size - offset;
      if (offset > 0) {
        request.headers.set(
          HttpHeaders.contentRangeHeader,
          'bytes $offset-*/$size',
        );
      }
      var sent = offset;
      var shown = DateTime.now();
      await request.addStream(
        file.openRead(offset).map((chunk) {
          sent += chunk.length;
          final now = DateTime.now();
          if (now.difference(shown).inMilliseconds > 200) {
            shown = now;
            _progress(index, sent);
          }
          return chunk;
        }),
      );
      final response = await request.close();
      await response.transform(utf8.decoder).join();
      return response.statusCode;
    } on IOException {
      return 0;
    }
  }
}

Future<void> openTakeoutImport() => getIt<NavService>().openSheet<void>(
  (context) => const _TakeoutSheet(),
  wide: true,
);

class _TakeoutSheet extends StatefulWidget {
  const _TakeoutSheet();

  @override
  State<_TakeoutSheet> createState() => _TakeoutSheetState();
}

class _TakeoutSheetState extends State<_TakeoutSheet> {
  final _chosen = signal<List<File>>(const []);
  void Function()? _stopFollow;

  TakeoutSender get _sender => getIt<PhotosService>().takeout;

  @override
  void initState() {
    super.initState();
    unawaited(_sender.refresh().catchError((Object _) {}));
    if (!getIt.isRegistered<GraphqlService>()) return;
    var previousImported = _sender.imports.peek().fold<int>(
      0,
      (sum, item) => sum + item.imported,
    );
    _stopFollow = followSubscription(
      getIt<GraphqlService>(),
      GPhotoImportsLiveReq(),
      onData: (data) {
        if (!mounted) return;
        final next = data.photoImports.toList();
        _sender.imports.value = next;
        final imported = next.fold<int>(0, (sum, item) => sum + item.imported);
        final stillRunning = next.any(
          (item) =>
              item.state == GPhotoImportState.QUEUED ||
              item.state == GPhotoImportState.RUNNING,
        );
        if (imported != previousImported || !stillRunning) {
          previousImported = imported;
          getIt<PhotosService>().landed();
        }
      },
      fallBack: () {
        if (!mounted || !_sender.active.peek()) return;
        unawaited(
          _sender
              .refresh()
              .then((_) => getIt<PhotosService>().landed())
              .catchError((Object _) {}),
        );
      },
      every: const Duration(seconds: 2),
    );
  }

  @override
  void dispose() {
    _stopFollow?.call();
    _stopFollow = null;
    super.dispose();
  }

  Future<void> _pick() async {
    final picked = await FilePicker.pickFiles(
      type: FileType.custom,
      allowedExtensions: const ['zip'],
      dialogTitle: 'Choose Takeout files',
    );
    _chosen.value = [
      for (final file in picked)
        if (file.path case final path? when path.toLowerCase().endsWith('.zip'))
          File(path),
    ];
  }

  Future<void> _start() async {
    final files = _chosen.value;
    _chosen.value = const [];
    await _sender.send(files);
  }

  Future<void> _cancel(String id) async {
    _sender.stop();
    await getIt<ToastService>().attempt(
      () => getIt<GraphqlService>().run(
        GCancelPhotoImportReq((b) => b.vars.importId = id),
      ),
    );
    await _sender.refresh().catchError((Object _) {});
  }

  static String _state(GPhotoImportState state) => switch (state) {
    GPhotoImportState.RECEIVING => 'Waiting for its archives',
    GPhotoImportState.QUEUED => 'Waiting its turn',
    GPhotoImportState.RUNNING => 'Importing',
    GPhotoImportState.DONE => 'Done',
    GPhotoImportState.FAILED => 'Stopped',
    GPhotoImportState.CANCELLED => 'Cancelled',
    _ => state.name,
  };

  @override
  Widget build(BuildContext context) => SingleChildScrollView(
    padding: const EdgeInsets.fromLTRB(22, 20, 22, 24),
    child: SignalBuilder(
      builder: (context) {
        final sender = _sender;
        final chosen = _chosen.value;
        final archives = sender.archives.value;
        final sent = archives.fold<int>(0, (sum, a) => sum + a.sent);
        final total = archives.fold<int>(0, (sum, a) => sum + a.size);
        final count = NumberFormat.decimalPattern();
        return Column(
          mainAxisSize: MainAxisSize.min,
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: [
            Text('Import from Google Takeout', style: NfType.sectionTitle),
            const SizedBox(height: 4),
            Text(
              'Bring your Google Photos library over, with its dates, places, '
              'favorites and albums.',
              style: NfType.small,
            ),
            const SizedBox(height: 14),
            Text(
              '1. At takeout.google.com, choose only Google Photos and export '
              'it as .zip files.\n'
              '2. Add every file of that export here at once: a photo’s '
              'details can be in a different file from the photo.',
              style: nfText(14, color: NfColors.text2, height: 1.5),
            ),
            const SizedBox(height: 16),
            if (sender.sending.value)
              _Card(
                children: [
                  _Line(
                    'Sending ${archives.length} '
                        '${archives.length == 1 ? 'archive' : 'archives'}',
                    '${bytes(sent)} of ${bytes(total)}',
                  ),
                  NfProgressBar(value: total == 0 ? 0 : sent / total),
                  Text(
                    'Keep NoFlex open until they’re sent. The import carries '
                    'on without it.',
                    style: NfType.caption,
                  ),
                ],
              )
            else if (chosen.isNotEmpty)
              _Card(
                children: [
                  for (final file in chosen)
                    _Line(p.basename(file.path), bytes(file.lengthSync())),
                  Row(
                    mainAxisAlignment: MainAxisAlignment.end,
                    children: [
                      NfButton(
                        label: 'Clear',
                        style: NfButtonStyle.ghost,
                        size: NfButtonSize.small,
                        onPressed: () => _chosen.value = const [],
                      ),
                      const SizedBox(width: 8),
                      NfButton(
                        label:
                            'Import ${chosen.length} '
                            '${chosen.length == 1 ? 'archive' : 'archives'}',
                        style: NfButtonStyle.primary,
                        size: NfButtonSize.small,
                        onPressed: () => unawaited(_start()),
                      ),
                    ],
                  ),
                ],
              )
            else
              Align(
                alignment: Alignment.centerLeft,
                child: NfButton(
                  label: 'Choose Takeout files…',
                  style: NfButtonStyle.primary,
                  icon: const Icon(PhosphorIconsRegular.fileZip),
                  onPressed: () => unawaited(_pick()),
                ),
              ),
            if (sender.error.value case final error?) ...[
              const SizedBox(height: 10),
              Text(error, style: nfText(13, color: NfColors.danger)),
            ],
            if (sender.imports.value.isNotEmpty) ...[
              const SizedBox(height: 22),
              Text('IMPORTS', style: NfType.eyebrow),
              const SizedBox(height: 10),
              for (final item in sender.imports.value)
                Padding(
                  padding: const EdgeInsets.only(bottom: 10),
                  child: _Card(
                    children: [
                      _Line(
                        item.source == GPhotoImportSource.TAKEOUT
                            ? 'Google Takeout'
                            : 'Server folder',
                        DateFormat.yMMMd().add_jm().format(
                          item.createdAt.toLocal(),
                        ),
                      ),
                      _Line(
                        _state(item.state),
                        item.total == null
                            ? ''
                            : '${count.format(item.imported + item.skipped + item.failed)} '
                                  'of ${count.format(item.total)}',
                        danger: item.state == GPhotoImportState.FAILED,
                      ),
                      if (item.state == GPhotoImportState.RUNNING &&
                          (item.total ?? 0) > 0)
                        NfProgressBar(
                          value:
                              (item.imported + item.skipped + item.failed) /
                              item.total!,
                        ),
                      if (item.total != null)
                        Text(
                          '${count.format(item.imported)} added · '
                          '${count.format(item.skipped)} already here'
                          '${item.failed > 0 ? ' · ${count.format(item.failed)} couldn’t be read' : ''}',
                          style: NfType.caption,
                        ),
                      if (item.error case final error?)
                        Text(error, style: nfText(12, color: NfColors.danger)),
                      if (_active.contains(item.state))
                        Align(
                          alignment: Alignment.centerLeft,
                          child: NfButton(
                            label: 'Cancel',
                            style: NfButtonStyle.ghost,
                            size: NfButtonSize.small,
                            onPressed: () => unawaited(_cancel(item.id)),
                          ),
                        ),
                    ],
                  ),
                ),
            ],
          ],
        );
      },
    ),
  );
}

class _Card extends StatelessWidget {
  const _Card({required this.children});
  final List<Widget> children;

  @override
  Widget build(BuildContext context) => Container(
    padding: const EdgeInsets.all(14),
    decoration: BoxDecoration(
      color: NfColors.surface,
      borderRadius: BorderRadius.circular(NfRadii.m),
      border: Border.all(color: NfColors.line),
    ),
    child: Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        for (final (index, child) in children.indexed) ...[
          if (index > 0) const SizedBox(height: 8),
          child,
        ],
      ],
    ),
  );
}

class _Line extends StatelessWidget {
  const _Line(this.start, this.end, {this.danger = false});
  final String start;
  final String end;
  final bool danger;

  @override
  Widget build(BuildContext context) => Row(
    children: [
      Expanded(
        child: Text(
          start,
          style: nfText(
            14,
            weight: 600,
            color: danger ? NfColors.danger : NfColors.text,
          ),
          overflow: TextOverflow.ellipsis,
        ),
      ),
      const SizedBox(width: 12),
      Text(end, style: NfType.caption),
    ],
  );
}
