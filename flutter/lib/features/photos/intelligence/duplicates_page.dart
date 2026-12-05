// SPDX-License-Identifier: AGPL-3.0-only
//
// Duplicates, as the web's `/photos/duplicates`: photos uploaded twice, and
// one moment shot several times, in groups. The largest of each is kept
// unless the viewer picks otherwise; the rest go to the trash, or the group
// is dismissed as not duplicates at all.

import 'dart:async';

import 'package:ferry/ferry.dart';
import 'package:flutter/material.dart';
import 'package:phosphor_icons/phosphor_icons.dart';
import 'package:signals_flutter/signals_flutter.dart';

import '../../../di.dart';
import '../../../graphql/queries/__generated__/photo_duplicates.data.gql.dart';
import '../../../graphql/queries/__generated__/photo_duplicates.req.gql.dart';
import '../../../graphql/queries/__generated__/resolve_photo_duplicates.req.gql.dart';
import '../../../layout/window.dart';
import '../../../services/graphql.dart';
import '../../../services/toast_service.dart';
import '../../../theme.dart';
import '../../../widgets/nf_button.dart';
import '../../../widgets/nf_state.dart';
import '../../browse/work_browser.dart';
import '../photo_models.dart';
import '../photos_service.dart';
import 'photo_grid.dart';

typedef DuplicateGroup = GPhotoDuplicatesData_photoDuplicates;

/// What a group keeps when the viewer hasn't said: its largest picture.
String largestOf(List<({String workId, int width, int height})> photos) =>
    photos
        .reduce(
          (best, photo) => photo.width * photo.height > best.width * best.height
              ? photo
              : best,
        )
        .workId;

class DuplicatesPage extends StatefulWidget {
  const DuplicatesPage({super.key, this.pushed = false});
  final bool pushed;

  @override
  State<DuplicatesPage> createState() => _DuplicatesPageState();
}

class _DuplicatesPageState extends State<DuplicatesPage> {
  final _groups = signal<List<DuplicateGroup>?>(null);
  final _error = signal<String?>(null);

  /// What to keep in each group, by its first photo's id.
  final _keeping = signal<Map<String, Set<String>>>(const {});
  final _busy = signal<String?>(null);

  @override
  void initState() {
    super.initState();
    unawaited(_load());
  }

  Future<void> _load() async {
    try {
      final data = await getIt<GraphqlService>().run(
        GPhotoDuplicatesReq((b) => b..fetchPolicy = FetchPolicy.NetworkOnly),
      );
      batch(() {
        _groups.value = data.photoDuplicates.toList();
        _error.value = null;
      });
    } on Exception catch (cause) {
      _error.value = cause.toString();
    }
  }

  static String _keyOf(DuplicateGroup group) => group.assets.first.workId;

  Set<String> _kept(DuplicateGroup group) =>
      _keeping.value[_keyOf(group)] ??
      {
        largestOf([
          for (final asset in group.assets)
            (
              workId: asset.workId,
              width: asset.width ?? 0,
              height: asset.height ?? 0,
            ),
        ]),
      };

  void _toggle(DuplicateGroup group, RemotePhoto photo) {
    final next = {..._kept(group)};
    if (!next.remove(photo.workId)) next.add(photo.workId);
    _keeping.value = {..._keeping.value, _keyOf(group): next};
  }

  Future<void> _settle(DuplicateGroup group, {bool keepAll = false}) async {
    final all = [for (final asset in group.assets) asset.workId];
    final keep = keepAll ? all : _kept(group).toList();
    final trash = [
      for (final id in all)
        if (!keep.contains(id)) id,
    ];
    if (keep.isEmpty) return;
    _busy.value = _keyOf(group);
    final done = await getIt<ToastService>().attempt(
      () => getIt<GraphqlService>().run(
        GResolvePhotoDuplicatesReq(
          (b) => b.vars
            ..keep.replace(keep)
            ..trash.replace(trash),
        ),
      ),
      success: trash.isEmpty
          ? 'They won’t be offered again'
          : 'Moved ${trash.length} to the trash',
    );
    if (!mounted) return;
    _busy.value = null;
    if (done == null) return;
    if (trash.isNotEmpty) getIt<PhotosService>().landed();
    unawaited(_load());
  }

  @override
  Widget build(BuildContext context) {
    final body = SignalBuilder(
      builder: (context) {
        final gutter = context.gutter;
        final groups = _groups.value;
        if (groups == null) {
          if (_error.value case final error?) {
            return NfState.error(
              title: 'Duplicates couldn’t load',
              message: error,
              retry: () => unawaited(_load()),
            );
          }
          return Padding(
            padding: EdgeInsets.all(gutter),
            child: const NfSkeleton(height: 260),
          );
        }
        if (groups.isEmpty) {
          return const NfState(
            icon: PhosphorIconsRegular.copy,
            title: 'No duplicates',
            message:
                'Photos uploaded twice, or one moment shot several times, '
                'show up here to tidy away.',
          );
        }
        return RefreshIndicator(
          onRefresh: _load,
          child: ListView(
            padding: EdgeInsets.fromLTRB(gutter, 12, gutter, 48),
            children: [
              Text(
                'Pick what to keep in each group; the rest go to the trash.',
                style: NfType.bodyMuted,
              ),
              const SizedBox(height: 16),
              for (final group in groups) _group(group),
            ],
          ),
        );
      },
    );
    if (!widget.pushed) return body;
    return Scaffold(
      appBar: const NfPageBar(title: 'Duplicates'),
      body: body,
    );
  }

  Widget _group(DuplicateGroup group) {
    final keep = _kept(group);
    final busy = _busy.value == _keyOf(group);
    final photos = [
      for (final asset in group.assets) RemotePhoto.fromTile(asset),
    ];
    final sizes = {
      for (final asset in group.assets)
        asset.workId: '${asset.fileName}, ${asset.width}×${asset.height}',
    };
    return Container(
      margin: const EdgeInsets.only(bottom: 22),
      padding: const EdgeInsets.all(14),
      decoration: BoxDecoration(
        color: NfColors.surface,
        borderRadius: BorderRadius.circular(NfRadii.l),
        border: Border.all(color: NfColors.line),
      ),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          Wrap(
            spacing: 12,
            runSpacing: 8,
            crossAxisAlignment: WrapCrossAlignment.center,
            children: [
              Text(
                group.exact ? 'The same photo' : 'Nearly the same',
                style: NfType.label,
              ),
              Text(
                '${group.assets.length} photos · keeping ${keep.length}',
                style: NfType.caption,
              ),
              NfButton(
                label: 'Not duplicates',
                size: NfButtonSize.small,
                style: NfButtonStyle.ghost,
                onPressed: busy
                    ? null
                    : () => unawaited(_settle(group, keepAll: true)),
              ),
              NfButton(
                label: 'Trash ${group.assets.length - keep.length}',
                size: NfButtonSize.small,
                style: NfButtonStyle.primary,
                busy: busy,
                icon: const Icon(PhosphorIconsRegular.trash, size: 16),
                onPressed: keep.isEmpty || keep.length == group.assets.length
                    ? null
                    : () => unawaited(_settle(group)),
              ),
            ],
          ),
          const SizedBox(height: 12),
          PhotoGrid(
            photos: photos,
            shrinkWrap: true,
            selected: keep,
            onToggle: (photo) => _toggle(group, photo),
            label: (photo) => sizes[photo.workId] ?? 'Photo',
          ),
        ],
      ),
    );
  }
}
