// SPDX-License-Identifier: AGPL-3.0-only
//
// Searching the viewer's photos, as the web's `/photos/search`: by what
// they show in any language, the text in them, where they were taken, who
// and which pet is in them, the month or year, and the camera.

import 'dart:async';

import 'package:ferry/ferry.dart';
import 'package:flutter/material.dart';
import 'package:phosphor_icons/phosphor_icons.dart';
import 'package:signals_flutter/signals_flutter.dart';

import '../../../di.dart';
import '../../../graphql/queries/__generated__/photo_search.req.gql.dart';
import '../../../layout/window.dart';
import '../../../services/graphql.dart';
import '../../../theme.dart';
import '../../../widgets/nf_state.dart';
import '../../browse/work_browser.dart';
import '../photo_models.dart';
import 'analysis_note.dart';
import 'photo_grid.dart';

/// Why a photo matched, from its strongest reason.
const _why = {
  'person': 'Who’s in it',
  'pet': 'The pet in it',
  'place': 'Where it was taken',
  'label': 'What’s in it',
  'text': 'Its text',
  'camera': 'Its camera',
  'date': 'When it was taken',
  'meaning': 'What it shows',
};

typedef SearchHit = ({RemotePhoto photo, String why});

/// One search as it's typed and answered.
class PhotoSearch {
  final query = signal('');
  final hits = signal<List<SearchHit>?>(null);
  final error = signal<String?>(null);
  final loading = signal(false);
  late final photos = computed<List<PhotoItem>>(
    () => [for (final hit in hits.value ?? const <SearchHit>[]) hit.photo],
  );
  var _ticket = 0;

  Future<void> run(String text) async {
    final q = text.trim();
    query.value = q;
    if (q.isEmpty) {
      batch(() {
        hits.value = null;
        error.value = null;
      });
      return;
    }
    final ticket = ++_ticket;
    loading.value = true;
    try {
      final data = await getIt<GraphqlService>().run(
        GPhotoSearchReq(
          (b) => b
            ..fetchPolicy = FetchPolicy.NetworkOnly
            ..vars.query = q,
        ),
      );
      if (ticket != _ticket) return;
      batch(() {
        hits.value = [
          for (final hit in data.photoSearch)
            (
              photo: RemotePhoto.fromTile(hit.asset),
              why: hit.matchedFields.isEmpty
                  ? ''
                  : _why[hit.matchedFields.first] ?? '',
            ),
        ];
        error.value = null;
      });
    } on Exception catch (cause) {
      if (ticket == _ticket) error.value = cause.toString();
    } finally {
      if (ticket == _ticket) loading.value = false;
    }
  }
}

/// The box searches are typed in.
class PhotoSearchField extends StatefulWidget {
  const PhotoSearchField({
    super.key,
    required this.onSubmitted,
    this.initial = '',
    this.autofocus = false,
  });

  final ValueChanged<String> onSubmitted;
  final String initial;
  final bool autofocus;

  @override
  State<PhotoSearchField> createState() => _PhotoSearchFieldState();
}

class _PhotoSearchFieldState extends State<PhotoSearchField> {
  late final _text = TextEditingController(text: widget.initial);

  @override
  void dispose() {
    _text.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) => Container(
    height: 44,
    padding: const EdgeInsets.symmetric(horizontal: 14),
    decoration: BoxDecoration(
      color: NfColors.surface,
      borderRadius: BorderRadius.circular(NfRadii.pill),
      border: Border.all(color: NfColors.line),
    ),
    child: Row(
      children: [
        const Icon(
          PhosphorIconsRegular.magnifyingGlass,
          size: 18,
          color: NfColors.text3,
        ),
        const SizedBox(width: 8),
        Expanded(
          child: TextField(
            controller: _text,
            autofocus: widget.autofocus,
            maxLength: 200,
            textInputAction: TextInputAction.search,
            style: NfType.body,
            decoration: const InputDecoration(
              hintText: 'Search your photos',
              border: InputBorder.none,
              counterText: '',
              isDense: true,
            ),
            onSubmitted: widget.onSubmitted,
          ),
        ),
      ],
    ),
  );
}

class PhotoSearchPage extends StatefulWidget {
  const PhotoSearchPage({super.key, this.initial = '', this.pushed = false});
  final String initial;
  final bool pushed;

  @override
  State<PhotoSearchPage> createState() => _PhotoSearchPageState();
}

class _PhotoSearchPageState extends State<PhotoSearchPage> {
  final _search = PhotoSearch();
  final _analysis = signal<List<AnalysisRow>?>(null);

  @override
  void initState() {
    super.initState();
    if (widget.initial.isNotEmpty) unawaited(_search.run(widget.initial));
    unawaited(
      loadAnalysis().then((rows) {
        if (mounted) _analysis.value = rows;
      }),
    );
  }

  @override
  void didUpdateWidget(PhotoSearchPage old) {
    super.didUpdateWidget(old);
    if (old.initial != widget.initial) unawaited(_search.run(widget.initial));
  }

  @override
  Widget build(BuildContext context) {
    final gutter = context.gutter;
    final body = Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        // Beside the places, the strip's own box searches.
        if (widget.pushed)
          Padding(
            padding: EdgeInsets.fromLTRB(gutter, 12, gutter, 14),
            child: PhotoSearchField(
              key: ValueKey(widget.initial),
              initial: widget.initial,
              autofocus: widget.initial.isEmpty,
              onSubmitted: (text) => unawaited(_search.run(text)),
            ),
          )
        else
          const SizedBox(height: 14),
        Expanded(
          child: SignalBuilder(
            builder: (context) {
              final query = _search.query.value;
              final hits = _search.hits.value;
              if (query.isEmpty) {
                return const NfState(
                  icon: PhosphorIconsRegular.magnifyingGlass,
                  title: 'Search your photos',
                  message:
                      'Describe what’s in them, in any language — “dog on a '
                      'beach”, “birthday cake” — or name a place, a person or '
                      'pet you’ve named, the text in a photo, a month, or a '
                      'camera.',
                );
              }
              if (_search.error.value case final error? when hits == null) {
                return NfState.error(
                  title: 'Search didn’t work',
                  message: error,
                  retry: () => unawaited(_search.run(query)),
                );
              }
              if (hits == null || (_search.loading.value && hits.isEmpty)) {
                return Padding(
                  padding: EdgeInsets.symmetric(horizontal: gutter),
                  child: const NfSkeleton(height: 320),
                );
              }
              final analysis = summarizeAnalysis(
                _analysis.value,
                searchedKinds,
              );
              if (hits.isEmpty) {
                return NfState(
                  icon: PhosphorIconsRegular.magnifyingGlass,
                  title: 'Nothing matches',
                  message:
                      'No photos match “$query”. Photos are searchable once '
                      'the server has read them, a little after they’re '
                      'uploaded.',
                  child: analysis.says
                      ? Padding(
                          padding: const EdgeInsets.only(top: 18),
                          child: AnalysisNote(summary: analysis),
                        )
                      : null,
                );
              }
              final why = {for (final hit in hits) hit.photo.workId: hit.why};
              return Column(
                crossAxisAlignment: CrossAxisAlignment.stretch,
                children: [
                  if (analysis.says)
                    Padding(
                      padding: EdgeInsets.fromLTRB(gutter, 0, gutter, 12),
                      child: Align(
                        alignment: Alignment.centerLeft,
                        child: AnalysisNote(summary: analysis),
                      ),
                    ),
                  Padding(
                    padding: EdgeInsets.fromLTRB(gutter, 0, gutter, 12),
                    child: Text(
                      '${hits.length} ${hits.length == 1 ? 'photo' : 'photos'} '
                      'for “$query”',
                      style: NfType.small,
                    ),
                  ),
                  Expanded(
                    child: PhotoGrid(
                      photos: [for (final hit in hits) hit.photo],
                      padding: EdgeInsets.fromLTRB(gutter, 0, gutter, 48),
                      label: (photo) => why[photo.workId] ?? 'Photo',
                      onOpen: (photo) => openListViewer(_search.photos, photo),
                    ),
                  ),
                ],
              );
            },
          ),
        ),
      ],
    );
    if (!widget.pushed) return body;
    return Scaffold(
      appBar: const NfPageBar(title: 'Search'),
      body: body,
    );
  }
}
