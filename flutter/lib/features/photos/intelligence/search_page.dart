// SPDX-License-Identifier: AGPL-3.0-only
//
// Searching the viewer's photos, as the web's `/photos/search`: by what
// they show in any language, the text in them, where they were taken, who
// and which pet is in them, the month or year, and the camera. It's the
// app's own Search that asks, looking in Photos or beside everything else.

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
import '../../../widgets/nf_button.dart';
import '../../../widgets/nf_state.dart';
import '../photo_models.dart';
import '../photo_tile.dart';
import 'analysis_note.dart';
import 'photo_grid.dart';
import 'search_names.dart';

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

  /// The people, pets, places and albums whose names match.
  final named = signal<List<NameHit>>(const []);
  final _names = PhotoNames();
  var _ticket = 0;

  Future<void> run(String text) async {
    final q = text.trim();
    query.value = q;
    if (q.isEmpty) {
      batch(() {
        hits.value = null;
        error.value = null;
        named.value = const [];
      });
      // A new search reads names afresh: an album made or a person named
      // since.
      _names.forget();
      return;
    }
    final ticket = ++_ticket;
    unawaited(
      _names.match(q).then((found) {
        if (ticket == _ticket) named.value = found;
      }),
    );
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

/// What a search of the viewer's photos found, filling the app's Search
/// when it's looking in Photos.
class PhotoSearchResults extends StatefulWidget {
  const PhotoSearchResults({super.key, required this.search});
  final PhotoSearch search;

  @override
  State<PhotoSearchResults> createState() => _PhotoSearchResultsState();
}

class _PhotoSearchResultsState extends State<PhotoSearchResults> {
  final _analysis = signal<List<AnalysisRow>?>(null);

  @override
  void initState() {
    super.initState();
    unawaited(
      loadAnalysis().then((rows) {
        if (mounted) _analysis.value = rows;
      }),
    );
  }

  @override
  Widget build(BuildContext context) => SignalBuilder(
    builder: (context) {
      final gutter = context.gutter;
      final search = widget.search;
      final query = search.query.value;
      final hits = search.hits.value;
      if (query.isEmpty) {
        return const NfState(
          icon: PhosphorIconsRegular.magnifyingGlass,
          title: 'Search your photos',
          message:
              'Describe what’s in them, in any language — “dog on a beach”, '
              '“birthday cake” — or name a place, a person or pet you’ve '
              'named, the text in a photo, a month, or a camera.',
        );
      }
      if (search.error.value case final error? when hits == null) {
        return NfState.error(
          title: 'Search didn’t work',
          message: error,
          retry: () => unawaited(search.run(query)),
        );
      }
      if (hits == null || (search.loading.value && hits.isEmpty)) {
        return Padding(
          padding: EdgeInsets.symmetric(horizontal: gutter),
          child: const NfSkeleton(height: 320),
        );
      }
      final analysis = summarizeAnalysis(_analysis.value, searchedKinds);
      final named = search.named.value;
      final names = named.isEmpty
          ? null
          : Padding(
              padding: const EdgeInsets.only(bottom: 12),
              child: NameMatches(hits: named),
            );
      if (hits.isEmpty && names != null) {
        return Column(
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: [
            names,
            Padding(
              padding: EdgeInsets.symmetric(horizontal: gutter),
              child: Text('No photos match “$query”', style: NfType.small),
            ),
          ],
        );
      }
      if (hits.isEmpty) {
        return NfState(
          icon: PhosphorIconsRegular.magnifyingGlass,
          title: 'Nothing matches',
          message:
              'No photos match “$query”. Photos are searchable once the '
              'server has read them, a little after they’re uploaded.',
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
          ?names,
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
              onOpen: (photo) => openListViewer(search.photos, photo),
            ),
          ),
        ],
      );
    },
  );
}

/// The photos a search of everything found, as a row above the rest, with
/// the way to all of them in Photos.
class PhotoSearchStrip extends StatelessWidget {
  const PhotoSearchStrip({
    super.key,
    required this.search,
    required this.onAll,
  });

  final PhotoSearch search;
  final VoidCallback onAll;

  static const _size = 112.0;

  @override
  Widget build(BuildContext context) => SignalBuilder(
    builder: (context) {
      final hits = search.hits.value;
      if (hits == null || hits.isEmpty) return const SizedBox.shrink();
      final gutter = context.gutter;
      return Padding(
        padding: const EdgeInsets.only(top: 6, bottom: 18),
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: [
            Padding(
              padding: EdgeInsets.symmetric(horizontal: gutter),
              child: Row(
                children: [
                  Expanded(
                    child: Text.rich(
                      TextSpan(
                        children: [
                          TextSpan(text: 'Photos', style: NfType.sectionTitle),
                          TextSpan(
                            text: '  ${hits.length}',
                            style: NfType.caption,
                          ),
                        ],
                      ),
                    ),
                  ),
                  NfButton(
                    label: 'See all',
                    size: NfButtonSize.small,
                    style: NfButtonStyle.ghost,
                    onPressed: onAll,
                  ),
                ],
              ),
            ),
            const SizedBox(height: 10),
            SizedBox(
              height: _size,
              child: ListView.separated(
                scrollDirection: Axis.horizontal,
                padding: EdgeInsets.symmetric(horizontal: gutter),
                itemCount: hits.length,
                separatorBuilder: (_, _) => const SizedBox(width: 4),
                itemBuilder: (context, index) {
                  final photo = hits[index].photo;
                  return SizedBox.square(
                    dimension: _size,
                    child: PhotoTile(
                      key: ValueKey(photo.key),
                      item: photo,
                      onOpen: () => openListViewer(search.photos, photo),
                    ),
                  );
                },
              ),
            ),
          ],
        ),
      );
    },
  );
}
