// SPDX-License-Identifier: AGPL-3.0-only
//
// People and pets, as the web's `/photos/people`: everyone recognized in the
// viewer's photos by face, grouped by who they are, to name, merge, hide,
// and take photos away from. A person's page has their photos.

import 'dart:async';

import 'package:ferry/ferry.dart';
import 'package:flutter/material.dart';
import 'package:phosphor_icons/phosphor_icons.dart';
import 'package:signals_flutter/signals_flutter.dart';

import '../../../di.dart';
import '../../../graphql/__generated__/schema.schema.gql.dart';
import '../../../graphql/queries/__generated__/merge_photo_clusters.req.gql.dart';
import '../../../graphql/queries/__generated__/photo_cluster_page.req.gql.dart';
import '../../../graphql/queries/__generated__/photo_detections_of.req.gql.dart';
import '../../../graphql/queries/__generated__/photo_people.req.gql.dart';
import '../../../graphql/queries/__generated__/reject_photo_detection.req.gql.dart';
import '../../../graphql/queries/__generated__/rename_photo_cluster.req.gql.dart';
import '../../../graphql/queries/__generated__/set_photo_cluster_hidden.req.gql.dart';
import '../../../graphql/queries/fragments/__generated__/photo_cluster_card.data.gql.dart';
import '../../../layout/window.dart';
import '../../../services/graphql.dart';
import '../../../services/nav_service.dart';
import '../../../services/toast_service.dart';
import '../../../theme.dart';
import '../../../widgets/nf_button.dart';
import '../../../widgets/nf_press.dart';
import '../../../widgets/nf_state.dart';
import '../../browse/work_browser.dart';
import '../photo_models.dart';
import 'analysis_note.dart';
import 'photo_grid.dart';

typedef Cluster = GPhotoClusterCard;

/// [cluster]'s face, as big as [size].
Widget clusterFace(Cluster cluster, {double size = 96}) {
  final cover = cluster.cover;
  final box = cover?.box;
  return FaceCover(
    kind: cluster.kind,
    size: size,
    box: box == null
        ? null
        : (x: box.x, y: box.y, width: box.width, height: box.height),
    thumbUrl: cover?.asset?.thumbUrl,
    aspectRatio: cover?.asset?.aspectRatio,
  );
}

String clusterName(Cluster cluster) =>
    cluster.name ??
    (cluster.kind == GDetectionKind.PET ? 'Unnamed pet' : 'Add a name');

Future<({List<Cluster> people, List<Cluster> pets})> loadPeople({
  FetchPolicy policy = FetchPolicy.NetworkOnly,
}) async {
  final data = await getIt<GraphqlService>().run(
    GPhotoPeopleReq((b) => b..fetchPolicy = policy),
  );
  return (people: data.people.toList(), pets: data.pets.toList());
}

/// Merging takes the first named one, or the first picked.
Cluster mergeTarget(List<Cluster> picked) =>
    picked.where((cluster) => cluster.name != null).firstOrNull ?? picked.first;

class PeoplePage extends StatefulWidget {
  const PeoplePage({super.key, this.pushed = false});
  final bool pushed;

  @override
  State<PeoplePage> createState() => _PeoplePageState();
}

class _PeoplePageState extends State<PeoplePage> {
  final _people = signal<List<Cluster>?>(null);
  final _pets = signal<List<Cluster>>(const []);
  final _error = signal<String?>(null);
  final _merging = signal(false);
  final _picked = signal<List<Cluster>>(const []);
  final _busy = signal(false);
  final _showHidden = signal(false);
  final _analysis = signal<List<AnalysisRow>?>(null);

  @override
  void initState() {
    super.initState();
    unawaited(_load());
  }

  Future<void> _load() async {
    unawaited(
      loadAnalysis().then((rows) {
        if (mounted) _analysis.value = rows;
      }),
    );
    try {
      final found = await loadPeople();
      batch(() {
        _people.value = found.people;
        _pets.value = found.pets;
        _error.value = null;
      });
    } on Exception catch (cause) {
      _error.value = cause.toString();
    }
  }

  void _toggle(Cluster cluster) {
    final picked = _picked.value;
    if (picked.any((each) => each.id == cluster.id)) {
      _picked.value = [
        for (final each in picked)
          if (each.id != cluster.id) each,
      ];
    } else if (picked.isEmpty || picked.first.kind == cluster.kind) {
      _picked.value = [...picked, cluster];
    }
  }

  Future<void> _merge() async {
    final picked = _picked.value;
    if (picked.length < 2) return;
    final into = mergeTarget(picked);
    _busy.value = true;
    final done = await getIt<ToastService>().attempt(
      () => getIt<GraphqlService>().run(
        GMergePhotoClustersReq(
          (b) => b.vars
            ..into = into.id
            ..ids.replace([
              for (final each in picked)
                if (each.id != into.id) each.id,
            ]),
        ),
      ),
      success:
          'Merged into ${into.name ?? (into.kind == GDetectionKind.PET ? 'one pet' : 'one person')}',
    );
    if (!mounted) return;
    _busy.value = false;
    if (done == null) return;
    batch(() {
      _picked.value = const [];
      _merging.value = false;
    });
    unawaited(_load());
  }

  void _open(Cluster cluster) => unawaited(
    getIt<NavService>()
        .push<void>(PersonPage(id: cluster.id))
        .then((_) => _load()),
  );

  @override
  Widget build(BuildContext context) {
    final body = SignalBuilder(
      builder: (context) {
        final gutter = context.gutter;
        final people = _people.value;
        if (people == null) {
          if (_error.value case final error?) {
            return NfState.error(
              title: 'People couldn’t load',
              message: error,
              retry: () => unawaited(_load()),
            );
          }
          return Padding(
            padding: EdgeInsets.all(gutter),
            child: const NfSkeleton(height: 260),
          );
        }
        final pets = _pets.value;
        if (people.isEmpty && pets.isEmpty) {
          // Without the models, an empty page isn't "no one".
          final summary = summarizeAnalysis(
            _analysis.value,
            peopleKinds,
            quiet: true,
          );
          return NfState(
            icon: PhosphorIconsRegular.usersThree,
            title: summary.unavailable
                ? 'People & pets aren’t set up here'
                : 'No one yet',
            message: summary.unavailable
                ? 'This server doesn’t have the models that find faces and '
                      'pets in photos yet. An administrator can see what’s '
                      'missing under Administration → Photos.'
                : 'Faces and pets appear here once the server has read your '
                      'photos, grouped by who they are. Name someone to find '
                      'them by name in search.',
            child: summary.says
                ? Padding(
                    padding: const EdgeInsets.only(top: 18),
                    child: AnalysisNote(summary: summary),
                  )
                : null,
          );
        }
        final analysis = summarizeAnalysis(_analysis.value, peopleKinds);
        final merging = _merging.value;
        final picked = _picked.value;
        final hidden = [
          for (final cluster in [...people, ...pets])
            if (cluster.hidden) cluster,
        ];
        Widget grid(List<Cluster> clusters, {bool dim = false}) =>
            LayoutBuilder(
              builder: (context, constraints) {
                final min = constraints.maxWidth < 640 ? 112.0 : 136.0;
                final columns = (constraints.maxWidth / min).floor().clamp(
                  2,
                  10,
                );
                final width = constraints.maxWidth / columns;
                return Opacity(
                  opacity: dim ? 0.75 : 1,
                  child: Wrap(
                    children: [
                      for (final cluster in clusters)
                        SizedBox(
                          width: width,
                          child: ClusterCard(
                            cluster: cluster,
                            selecting: merging,
                            selected: picked.any((c) => c.id == cluster.id),
                            onTap: () =>
                                merging ? _toggle(cluster) : _open(cluster),
                          ),
                        ),
                    ],
                  ),
                );
              },
            );
        return RefreshIndicator(
          onRefresh: _load,
          child: ListView(
            padding: EdgeInsets.fromLTRB(gutter, 12, gutter, 48),
            children: [
              if (analysis.says) ...[
                AnalysisNote(summary: analysis),
                const SizedBox(height: 12),
              ],
              Wrap(
                alignment: WrapAlignment.end,
                crossAxisAlignment: WrapCrossAlignment.center,
                spacing: 10,
                runSpacing: 8,
                children: [
                  if (merging) ...[
                    Text(
                      picked.length < 2
                          ? 'Pick everyone who’s the same person or pet'
                          : '${picked.length} picked',
                      style: NfType.small,
                    ),
                    NfButton(
                      label: 'Cancel',
                      size: NfButtonSize.small,
                      onPressed: () => batch(() {
                        _merging.value = false;
                        _picked.value = const [];
                      }),
                    ),
                    NfButton(
                      label: 'Merge',
                      size: NfButtonSize.small,
                      style: NfButtonStyle.primary,
                      busy: _busy.value,
                      icon: const Icon(
                        PhosphorIconsRegular.arrowsMerge,
                        size: 16,
                      ),
                      onPressed: picked.length < 2
                          ? null
                          : () => unawaited(_merge()),
                    ),
                  ] else
                    NfButton(
                      label: 'Merge',
                      size: NfButtonSize.small,
                      icon: const Icon(
                        PhosphorIconsRegular.arrowsMerge,
                        size: 16,
                      ),
                      onPressed: () => _merging.value = true,
                    ),
                ],
              ),
              for (final (heading, clusters) in [
                ('People', people),
                ('Pets', pets),
              ])
                if (clusters.any((c) => !c.hidden)) ...[
                  const SizedBox(height: 12),
                  Text(heading, style: NfType.sectionTitle),
                  const SizedBox(height: 8),
                  grid([
                    for (final cluster in clusters)
                      if (!cluster.hidden) cluster,
                  ]),
                  const SizedBox(height: 16),
                ],
              if (hidden.isNotEmpty) ...[
                Align(
                  alignment: Alignment.centerLeft,
                  child: NfButton(
                    label:
                        '${_showHidden.value ? 'Hide' : 'Show'} '
                        '${hidden.length} hidden',
                    size: NfButtonSize.small,
                    style: NfButtonStyle.ghost,
                    onPressed: () => _showHidden.value = !_showHidden.value,
                  ),
                ),
                if (_showHidden.value) ...[
                  const SizedBox(height: 12),
                  grid(hidden, dim: true),
                ],
              ],
            ],
          ),
        );
      },
    );
    if (!widget.pushed) return body;
    return Scaffold(
      appBar: const NfPageBar(title: 'People & pets'),
      body: body,
    );
  }
}

/// A person or pet in a grid: their face, name and photo count.
class ClusterCard extends StatelessWidget {
  const ClusterCard({
    super.key,
    required this.cluster,
    required this.onTap,
    this.selecting = false,
    this.selected = false,
  });

  final Cluster cluster;
  final VoidCallback onTap;
  final bool selecting;
  final bool selected;

  @override
  Widget build(BuildContext context) => Semantics(
    button: true,
    selected: selected,
    label: '${clusterName(cluster)}, ${cluster.assetCount} photos',
    excludeSemantics: true,
    child: NfPressable(
      builder: (context, onPress) => InkWell(
        borderRadius: BorderRadius.circular(NfRadii.l),
        onTap: onTap,
        onHighlightChanged: onPress,
        child: Padding(
          padding: const EdgeInsets.symmetric(vertical: 12, horizontal: 6),
          child: Column(
            children: [
              Stack(
                clipBehavior: Clip.none,
                children: [
                  AnimatedContainer(
                    duration: NfMotion.fast,
                    padding: const EdgeInsets.all(3),
                    decoration: BoxDecoration(
                      shape: BoxShape.circle,
                      border: Border.all(
                        color: selected ? NfColors.accent : Colors.transparent,
                        width: 3,
                      ),
                    ),
                    child: clusterFace(cluster, size: 100),
                  ),
                  if (selecting)
                    Positioned(
                      right: 2,
                      bottom: 2,
                      child: Container(
                        width: 26,
                        height: 26,
                        decoration: BoxDecoration(
                          shape: BoxShape.circle,
                          color: selected ? NfColors.accent : NfColors.surface3,
                          border: Border.all(color: NfColors.bg, width: 2),
                        ),
                        child: selected
                            ? const Icon(
                                PhosphorIconsBold.check,
                                size: 14,
                                color: NfColors.bg,
                              )
                            : null,
                      ),
                    ),
                ],
              ),
              const SizedBox(height: 8),
              Text(
                clusterName(cluster),
                maxLines: 1,
                overflow: TextOverflow.ellipsis,
                style: nfText(
                  14,
                  weight: cluster.name == null ? 550 : 650,
                  color: cluster.name == null ? NfColors.text3 : NfColors.text,
                ),
              ),
              Text(
                '${cluster.assetCount} '
                '${cluster.assetCount == 1 ? 'photo' : 'photos'}',
                style: NfType.caption,
              ),
            ],
          ),
        ),
      ),
    ),
  );
}

/// One person or pet: their name to change, their photos, hiding them, and
/// taking photos they aren't in away from them.
class PersonPage extends StatefulWidget {
  const PersonPage({super.key, required this.id});
  final String id;

  @override
  State<PersonPage> createState() => _PersonPageState();
}

class _PersonPageState extends State<PersonPage> {
  final _cluster = signal<Cluster?>(null);
  final _photos = signal<List<PhotoItem>>(const []);
  final _loaded = signal(false);
  final _error = signal<String?>(null);
  final _selecting = signal(false);
  final _selected = signal<Set<String>>(const {});
  final _busy = signal(false);
  final _name = TextEditingController();
  final _nameFocus = FocusNode();

  @override
  void initState() {
    super.initState();
    _nameFocus.addListener(() {
      if (!_nameFocus.hasFocus) unawaited(_saveName());
    });
    unawaited(_load());
  }

  @override
  void dispose() {
    _name.dispose();
    _nameFocus.dispose();
    super.dispose();
  }

  Future<void> _load() async {
    try {
      final data = await getIt<GraphqlService>().run(
        GPhotoClusterPageReq(
          (b) => b
            ..fetchPolicy = FetchPolicy.NetworkOnly
            ..vars.id = widget.id,
        ),
      );
      final cluster = data.photoCluster;
      if (cluster?.name != _cluster.peek()?.name || !_loaded.peek()) {
        _name.text = cluster?.name ?? '';
      }
      batch(() {
        _cluster.value = cluster;
        _photos.value = [
          for (final tile in data.photoClusterAssets)
            RemotePhoto.fromTile(tile),
        ];
        _loaded.value = true;
        _error.value = null;
      });
    } on Exception catch (cause) {
      _error.value = cause.toString();
    }
  }

  bool get _pet => _cluster.value?.kind == GDetectionKind.PET;

  String get _who =>
      _cluster.value?.name ?? (_pet ? 'this pet' : 'this person');

  /// The name last sent, so Enter and the field losing focus save once.
  String? _sent;

  Future<void> _saveName() async {
    final cluster = _cluster.value;
    final next = _name.text.trim();
    if (cluster == null || next == (cluster.name ?? '') || next == _sent) {
      return;
    }
    _sent = next;
    final saved = await getIt<ToastService>().attempt(
      () => getIt<GraphqlService>().run(
        GRenamePhotoClusterReq(
          (b) => b.vars
            ..id = cluster.id
            ..name = next.isEmpty ? null : next,
        ),
      ),
      success: next.isEmpty ? 'Name removed' : 'Named $next',
    );
    if (saved != null) _cluster.value = saved.renamePhotoCluster;
  }

  Future<void> _toggleHidden() async {
    final cluster = _cluster.value;
    if (cluster == null) return;
    final saved = await getIt<ToastService>().attempt(
      () => getIt<GraphqlService>().run(
        GSetPhotoClusterHiddenReq(
          (b) => b.vars
            ..id = cluster.id
            ..hidden = !cluster.hidden,
        ),
      ),
      success: cluster.hidden ? 'Shown in People again' : 'Hidden from People',
    );
    if (saved != null) _cluster.value = saved.setPhotoClusterHidden;
  }

  /// "Not this person": the picked photos' faces of them leave for good.
  Future<void> _removePicked() async {
    final cluster = _cluster.value;
    if (cluster == null) return;
    _busy.value = true;
    final graphql = getIt<GraphqlService>();
    final done = await getIt<ToastService>().attempt(() async {
      for (final workId in _selected.value) {
        final found = await graphql.run(
          GPhotoDetectionsOfReq(
            (b) => b
              ..fetchPolicy = FetchPolicy.NetworkOnly
              ..vars.workId = workId,
          ),
        );
        for (final detection in found.photoDetections) {
          if (detection.clusterId != cluster.id) continue;
          await graphql.run(
            GRejectPhotoDetectionReq((b) => b.vars.id = detection.id),
          );
        }
      }
      return true;
    }, success: 'Removed from $_who');
    if (!mounted) return;
    _busy.value = false;
    if (done == null) return;
    batch(() {
      _selected.value = const {};
      _selecting.value = false;
    });
    unawaited(_load());
  }

  void _toggle(RemotePhoto photo) {
    final next = {..._selected.value};
    if (!next.remove(photo.workId)) next.add(photo.workId);
    _selected.value = next;
  }

  @override
  Widget build(BuildContext context) => SignalBuilder(
    builder: (context) {
      final cluster = _cluster.value;
      final gutter = context.gutter;
      return Scaffold(
        appBar: NfPageBar(title: _pet ? 'Pet' : 'Person'),
        body: () {
          if (cluster == null) {
            if (_error.value case final error?) {
              return NfState.error(
                title: 'This couldn’t load',
                message: error,
                retry: () => unawaited(_load()),
              );
            }
            if (_loaded.value) {
              return const NfState(
                icon: PhosphorIconsRegular.userCircle,
                title: 'Nobody here',
                message: 'They may have been merged into someone else.',
              );
            }
            return const Center(child: CircularProgressIndicator());
          }
          final selecting = _selecting.value;
          final photos = [
            for (final item in _photos.value)
              if (item is RemotePhoto) item,
          ];
          return CustomScrollView(
            slivers: [
              SliverPadding(
                padding: EdgeInsets.fromLTRB(gutter, 8, gutter, 16),
                sliver: SliverToBoxAdapter(
                  child: Wrap(
                    spacing: 18,
                    runSpacing: 12,
                    crossAxisAlignment: WrapCrossAlignment.center,
                    children: [
                      clusterFace(cluster, size: 88),
                      ConstrainedBox(
                        constraints: const BoxConstraints(maxWidth: 420),
                        child: Column(
                          crossAxisAlignment: CrossAxisAlignment.start,
                          mainAxisSize: MainAxisSize.min,
                          children: [
                            TextField(
                              controller: _name,
                              focusNode: _nameFocus,
                              maxLength: 100,
                              style: nfText(26, weight: 700),
                              decoration: InputDecoration(
                                hintText: _pet ? 'Name this pet' : 'Add a name',
                                counterText: '',
                                border: InputBorder.none,
                                isDense: true,
                              ),
                              onSubmitted: (_) => unawaited(_saveName()),
                            ),
                            Text(
                              '${cluster.assetCount} '
                              '${cluster.assetCount == 1 ? 'photo' : 'photos'}'
                              '${cluster.hidden ? ' · hidden from People' : ''}',
                              style: NfType.small,
                            ),
                          ],
                        ),
                      ),
                      Wrap(
                        spacing: 8,
                        runSpacing: 8,
                        children: selecting
                            ? [
                                NfButton(
                                  label: 'Cancel',
                                  size: NfButtonSize.small,
                                  onPressed: () => batch(() {
                                    _selecting.value = false;
                                    _selected.value = const {};
                                  }),
                                ),
                                NfButton(
                                  label:
                                      'Not ${cluster.name ?? (_pet ? 'this pet' : 'this person')}',
                                  size: NfButtonSize.small,
                                  style: NfButtonStyle.primary,
                                  busy: _busy.value,
                                  icon: const Icon(
                                    PhosphorIconsRegular.userMinus,
                                    size: 16,
                                  ),
                                  onPressed: _selected.value.isEmpty
                                      ? null
                                      : () => unawaited(_removePicked()),
                                ),
                              ]
                            : [
                                NfButton(
                                  label: 'Remove photos',
                                  size: NfButtonSize.small,
                                  icon: const Icon(
                                    PhosphorIconsRegular.userMinus,
                                    size: 16,
                                  ),
                                  onPressed: () => _selecting.value = true,
                                ),
                                NfButton(
                                  label: cluster.hidden ? 'Show' : 'Hide',
                                  size: NfButtonSize.small,
                                  style: NfButtonStyle.ghost,
                                  icon: Icon(
                                    cluster.hidden
                                        ? PhosphorIconsRegular.eye
                                        : PhosphorIconsRegular.eyeSlash,
                                    size: 16,
                                  ),
                                  onPressed: () => unawaited(_toggleHidden()),
                                ),
                              ],
                      ),
                      if (selecting)
                        Text(
                          'Pick the photos $_who isn’t in. They won’t be put '
                          'back.',
                          style: NfType.small,
                        ),
                    ],
                  ),
                ),
              ),
              SliverPadding(
                padding: EdgeInsets.fromLTRB(gutter, 0, gutter, 48),
                sliver: SliverToBoxAdapter(
                  child: PhotoGrid(
                    photos: photos,
                    shrinkWrap: true,
                    selected: selecting ? _selected.value : null,
                    onToggle: _toggle,
                    onOpen: (photo) => openListViewer(_photos, photo),
                  ),
                ),
              ),
            ],
          );
        }(),
      );
    },
  );
}
