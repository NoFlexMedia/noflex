// SPDX-License-Identifier: AGPL-3.0-only
//
// An audiobook recording's chapters in its admin sheet, each a title and a
// start, saved with `setEditionChapters`. It says where the chapters came
// from, adds one at the playhead while the book plays, checks starts are in
// order and within the recording, and hands chapters set by hand back to the
// files and providers.

import 'dart:async';

import 'package:built_collection/built_collection.dart';
import 'package:material_ui/material_ui.dart';
import 'package:phosphor_icons/phosphor_icons.dart';
import 'package:signals_flutter/signals_flutter.dart';

import '../../di.dart';
import '../../graphql/__generated__/schema.schema.gql.dart';
import '../../graphql/queries/__generated__/set_edition_chapters.req.gql.dart';
import '../../graphql/queries/fragments/__generated__/edition_full.data.gql.dart';
import '../../services/graphql.dart';
import '../../services/toast_service.dart';
import '../../theme.dart';
import '../../utils/format.dart';
import '../../widgets/nf_button.dart';
import '../../widgets/nf_overlays.dart';
import 'audiobook_service.dart';

/// "1:02:03" or "2:03" to milliseconds; null for anything else.
int? parseTimecode(String text) {
  final parts = text.trim().split(':');
  if (parts.length > 3) return null;
  var seconds = 0.0;
  for (final (index, part) in parts.indexed) {
    final value = double.tryParse(part);
    if (value == null || value < 0) return null;
    if (index > 0 && value >= 60) return null;
    // Only the seconds take a fraction.
    if (index < parts.length - 1 && value != value.truncateToDouble()) {
      return null;
    }
    seconds = seconds * 60 + value;
  }
  return (seconds * 1000).round();
}

/// What's wrong with [starts] for a recording of [runtimeMs], or null.
String? chapterProblem(List<int?> starts, int? runtimeMs) {
  int? previous;
  for (final (index, start) in starts.indexed) {
    if (start == null) return 'Chapter ${index + 1}’s start isn’t a time.';
    if (previous != null && start <= previous) {
      return 'Chapter ${index + 1} starts before the one above it.';
    }
    if (runtimeMs != null && runtimeMs > 0 && start >= runtimeMs) {
      return 'Chapter ${index + 1} starts after the recording ends.';
    }
    previous = start;
  }
  return null;
}

String chaptersSourceLabel(GChaptersSource source) => switch (source) {
  GChaptersSource.MANUAL => 'Set by hand. Scans and providers leave them be.',
  GChaptersSource.PROVIDER =>
    'From a metadata provider, timed for this recording.',
  _ => 'From the files.',
};

class ChapterEditor extends StatefulWidget {
  const ChapterEditor({super.key, required this.edition, required this.workId});

  final GEditionFull edition;
  final String workId;

  @override
  State<ChapterEditor> createState() => _ChapterEditorState();
}

class _Row {
  _Row(int ms, String? title)
    : start = TextEditingController(text: timecode(ms)),
      title = TextEditingController(text: title ?? '');
  final TextEditingController start;
  final TextEditingController title;

  void dispose() {
    start.dispose();
    title.dispose();
  }
}

class _ChapterEditorState extends State<ChapterEditor> {
  final _rows = signal<List<_Row>>(const []);
  final _busy = signal(false);
  final _problem = signal<String?>(null);

  @override
  void initState() {
    super.initState();
    _reset();
  }

  void _reset() {
    for (final row in _rows.peek()) {
      row.dispose();
    }
    _rows.value = [
      for (final chapter in [
        ...widget.edition.chapters,
      ]..sort((a, b) => a.positionMs.compareTo(b.positionMs)))
        _Row(chapter.positionMs, chapter.title),
    ];
    _problem.value = null;
  }

  @override
  void didUpdateWidget(ChapterEditor old) {
    super.didUpdateWidget(old);
    if (old.edition != widget.edition) _reset();
  }

  @override
  void dispose() {
    for (final row in _rows.peek()) {
      row.dispose();
    }
    super.dispose();
  }

  /// At the playhead while this book plays, else after the last.
  void _add() {
    final books = getIt<AudiobookService>();
    final playing = books.book.peek()?.work.id == widget.workId;
    final rows = _rows.peek();
    final last = rows.isEmpty ? null : parseTimecode(rows.last.start.text);
    final at = playing
        ? books.position.peek()
        : last == null
        ? 0
        : last + 60000;
    final next = [...rows, _Row(at, '')];
    next.sort(
      (a, b) => (parseTimecode(a.start.text) ?? 0).compareTo(
        parseTimecode(b.start.text) ?? 0,
      ),
    );
    _rows.value = next;
  }

  void _remove(_Row row) {
    _rows.value = [
      for (final other in _rows.peek())
        if (other != row) other,
    ];
    row.dispose();
  }

  Future<void> _save(List<({int ms, String title})>? chapters) async {
    final rows = _rows.peek();
    final list =
        chapters ??
        [
          for (final row in rows)
            (
              ms: parseTimecode(row.start.text) ?? -1,
              title: row.title.text.trim(),
            ),
        ];
    if (chapters == null) {
      final problem = chapterProblem([
        for (final row in rows) parseTimecode(row.start.text),
      ], widget.edition.runtimeMs);
      _problem.value = problem;
      if (problem != null) return;
    }
    _busy.value = true;
    final saved = await getIt<ToastService>().attempt(
      () => getIt<GraphqlService>().run(
        GSetEditionChaptersReq(
          (b) => b.vars
            ..edition = widget.edition.id
            ..chapters = ListBuilder([
              for (final chapter in list)
                GChapterInput(
                  (c) => c
                    ..positionMs = chapter.ms
                    ..title = chapter.title.isEmpty ? null : chapter.title,
                ),
            ]),
        ),
      ),
      success: chapters == null
          ? 'Chapters saved'
          : 'Chapters handed back to the files and providers',
    );
    if (mounted) _busy.value = false;
    if (saved != null && mounted && chapters != null) _reset();
  }

  @override
  Widget build(BuildContext context) => SignalBuilder(
    builder: (context) {
      final rows = _rows.value;
      final manual = widget.edition.chaptersSource == GChaptersSource.MANUAL;
      return Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          Text(
            chaptersSourceLabel(widget.edition.chaptersSource),
            style: NfType.small,
          ),
          const SizedBox(height: 10),
          if (rows.isEmpty) Text('No chapters yet.', style: NfType.caption),
          for (final (index, row) in rows.indexed)
            Padding(
              padding: const EdgeInsets.only(bottom: 6),
              child: Row(
                children: [
                  SizedBox(
                    width: 26,
                    child: Text(
                      '${index + 1}',
                      style: NfType.caption.copyWith(
                        fontFeatures: NfType.tabular,
                      ),
                    ),
                  ),
                  SizedBox(
                    width: 96,
                    child: _Input(
                      controller: row.start,
                      hint: '0:00',
                      mono: true,
                    ),
                  ),
                  const SizedBox(width: 8),
                  Expanded(
                    child: _Input(
                      controller: row.title,
                      hint: 'Chapter ${index + 1}',
                    ),
                  ),
                  NfIconButton(
                    icon: PhosphorIconsRegular.x,
                    iconSize: 16,
                    size: 36,
                    color: NfColors.text3,
                    label: 'Remove chapter ${index + 1}',
                    onPressed: () => _remove(row),
                  ),
                ],
              ),
            ),
          if (_problem.value case final problem?)
            Padding(
              padding: const EdgeInsets.only(top: 4),
              child: Text(problem, style: nfText(13, color: NfColors.danger)),
            ),
          const SizedBox(height: 8),
          Wrap(
            spacing: 8,
            runSpacing: 8,
            children: [
              NfButton(
                label: 'Add chapter',
                icon: const Icon(PhosphorIconsRegular.plus),
                size: NfButtonSize.small,
                onPressed: _add,
              ),
              NfButton(
                label: 'Save chapters',
                style: NfButtonStyle.primary,
                size: NfButtonSize.small,
                busy: _busy.value,
                onPressed: () => unawaited(_save(null)),
              ),
              if (manual)
                NfButton(
                  label: 'Use the files’ chapters',
                  style: NfButtonStyle.ghost,
                  size: NfButtonSize.small,
                  onPressed: () async {
                    final sure = await confirmAction(
                      title: 'Hand the chapters back?',
                      message: 'These chapters go, and the files’ or a provider’s take their place when the book next changes or is matched.',
                      confirmLabel: 'Hand back',
                      danger: true,
                    );
                    if (sure) await _save(const []);
                  },
                ),
            ],
          ),
        ],
      );
    },
  );
}

class _Input extends StatelessWidget {
  const _Input({
    required this.controller,
    required this.hint,
    this.mono = false,
  });

  final TextEditingController controller;
  final String hint;
  final bool mono;

  @override
  Widget build(BuildContext context) => TextField(
    controller: controller,
    style: nfText(13.5).copyWith(fontFeatures: mono ? NfType.tabular : null),
    decoration: InputDecoration(
      isDense: true,
      hintText: hint,
      hintStyle: nfText(13.5, color: NfColors.text3),
      filled: true,
      fillColor: NfColors.surface,
      contentPadding: const EdgeInsets.symmetric(horizontal: 10, vertical: 10),
      border: OutlineInputBorder(
        borderRadius: BorderRadius.circular(NfRadii.s),
        borderSide: BorderSide.none,
      ),
    ),
  );
}
