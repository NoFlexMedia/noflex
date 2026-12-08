// SPDX-License-Identifier: AGPL-3.0-only
//
// A photo's details beside it in the viewer, or in a sheet on a phone: when
// and where it was taken, with what, what kind of capture it is, and how
// it's kept, which its owner can change for it alone.

import 'package:material_ui/material_ui.dart';
import 'package:intl/intl.dart';
import 'package:signals_flutter/signals_flutter.dart';

import '../../di.dart';
import '../../graphql/__generated__/schema.schema.gql.dart';
import '../../graphql/queries/__generated__/photo_asset_detail.data.gql.dart';
import '../../graphql/queries/__generated__/set_photo_fidelity.req.gql.dart';
import '../../services/graphql.dart';
import '../../services/session.dart';
import '../../services/toast_service.dart';
import '../../theme.dart';
import '../../utils/format.dart';
import '../../widgets/nf_button.dart';
import '../../widgets/nf_state.dart';
import 'photo_details.dart';
import 'photo_models.dart';
import 'photo_saving.dart';
import 'photo_tile.dart';

class PhotoInfo extends StatelessWidget {
  const PhotoInfo({super.key, required this.item});

  final PhotoItem item;

  @override
  Widget build(BuildContext context) => switch (item) {
    RemotePhoto(:final workId) => _RemoteInfo(workId: workId),
    LocalPhoto(:final takenAt, :final width, :final height) => InfoRows([
      ('Taken', fullDate(takenAt, null)),
      if (megapixels(width, height) case final size?) ('Size', size),
      ('Kept', 'Only on this device; it isn’t backed up yet'),
    ]),
  };
}

class _RemoteInfo extends StatelessWidget {
  const _RemoteInfo({required this.workId});
  final String workId;

  @override
  Widget build(BuildContext context) => SignalBuilder(
    builder: (context) {
      final detail = photoDetails.of(workId).value;
      if (detail == null) {
        if (photoDetails.failed(workId).value) {
          return Text(
            'This photo’s details couldn’t load.',
            style: NfType.small,
          );
        }
        return const NfSkeletonRows(count: 4);
      }
      final camera = [
        detail.cameraMake,
        detail.cameraModel,
      ].whereType<String>().join(' ');
      final location = detail.location;
      final coordinates = location == null
          ? ''
          : '${location.latitude.toStringAsFixed(5)}, '
                '${location.longitude.toStringAsFixed(5)}'
                '${location.altitude != null ? ' · ${location.altitude!.round()} m' : ''}';
      final burst = detail.burstFrames.length > 1
          ? detail.burstFrames.length
          : 0;
      final kinds = [
        if (detail.hasMotion) 'Motion photo',
        if (burst > 0) 'Burst of $burst',
        if (detail.hasGainMap) 'HDR',
        if (detail.isPanorama) 'Panorama',
        if (detail.isAnimated) 'Animation',
      ];
      final raw = detail.files
          .where((file) => file.role == GPhotoFileRole.RAW)
          .firstOrNull;
      final frames = detail.files
          .where((file) => file.role == GPhotoFileRole.FRAME)
          .length;
      final edit = detail.edit;
      final mine = detail.ownerId == getIt<SessionService>().viewer.value?.id;
      return InfoRows(
        [
          if (detail.owner case final owner? when !mine)
            ('Shared by', owner.name),
          if (detail.fileName.isNotEmpty) ('File', detail.fileName),
          ('Taken', fullDate(detail.takenAt, detail.takenOffsetMinutes)),
          if (camera.isNotEmpty) ('Camera', camera),
          if (detail.lens case final lens?) ('Lens', lens),
          if (megapixels(detail.width ?? 0, detail.height ?? 0)
              case final size?)
            ('Size', size),
          if (location != null)
            ('Location', placeName(detail.place) ?? coordinates),
          if (kinds.isNotEmpty) ('Kind', kinds.join(' · ')),
          if (edit != null)
            (
              'Edited',
              '${DateFormat.yMMMd().add_jm().format(edit.savedAt.toLocal())}'
                  '${switch (edit.state) {
                    GPhotoEditState.PENDING => ' · saving…',
                    GPhotoEditState.FAILED => ' · couldn’t be made',
                    _ => '',
                  }}',
            ),
          if (frames > 0)
            (
              'Frames',
              '$frames more ${frames == 1 ? 'shot' : 'shots'} of the moment',
            ),
          if (detail.trashedAt case final trashedAt?)
            (
              'In the trash',
              'Deleted for good in ${daysLeft(daysLeftInTrash(trashedAt))}',
            ),
        ],
        notes: {
          if (location != null && detail.place != null) 'Location': coordinates,
        },
        footer: [
          if (raw != null) ...[
            Text('RAW', style: NfType.eyebrow),
            const SizedBox(height: 6),
            Text('Always kept as original', style: NfType.caption),
            const SizedBox(height: 6),
            NfButton(
              label: 'Save the RAW · ${bytes(raw.sizeBytes)}',
              size: NfButtonSize.small,
              onPressed: () => saveFile(
                raw.url,
                _rawName(detail, raw.mime),
                othersIncluded: !mine,
              ),
            ),
            const SizedBox(height: 14),
          ],
          _KeptAs(detail: detail, mine: mine),
        ],
      );
    },
  );

  static String _rawName(PhotoDetail detail, String mime) {
    final stem = detail.fileName.isEmpty
        ? 'photo'
        : detail.fileName.replaceFirst(RegExp(r'\.[^.]+$'), '');
    final extension = mime.split('/').last.replaceFirst('x-', '');
    return '$stem.$extension';
  }
}

/// How it's kept: its original, or the storage saver's copy with the
/// original until its grace period ends. Its owner may keep the original.
class _KeptAs extends StatefulWidget {
  const _KeptAs({required this.detail, required this.mine});
  final PhotoDetail detail;
  final bool mine;

  @override
  State<_KeptAs> createState() => _KeptAsState();
}

class _KeptAsState extends State<_KeptAs> {
  final _busy = signal(false);

  Future<void> _keep(GPhotoFidelity? fidelity) async {
    final workId = widget.detail.workId;
    _busy.value = true;
    final result = await getIt<ToastService>().attempt(
      () => getIt<GraphqlService>().run(
        GSetPhotoFidelityReq(
          (b) => b.vars
            ..workIds.replace([workId])
            ..fidelity = fidelity,
        ),
      ),
      success: fidelity == GPhotoFidelity.ORIGINAL
          ? 'The original will be kept'
          : 'Kept with the storage saver',
    );
    if (mounted) _busy.value = false;
    final changed = result?.setPhotoFidelity.firstOrNull;
    if (changed == null) return;
    photoDetails.update(
      workId,
      (b) => b
        ..fidelity = changed.fidelity
        ..fidelityOverride = changed.fidelityOverride
        ..originalDiscardAt = changed.originalDiscardAt
        ..hasOriginal = changed.hasOriginal,
    );
  }

  @override
  Widget build(BuildContext context) {
    final detail = widget.detail;
    final discard = detail.originalDiscardAt;
    final kept = keptAs(
      fidelity: detail.fidelity,
      hasOriginal: detail.hasOriginal,
      discardAt: discard,
      keptOriginal: detail.keptOriginal,
    );
    final (String, GPhotoFidelity?)? change = !widget.mine
        ? null
        : detail.fidelity == GPhotoFidelity.OPTIMIZED &&
              detail.hasOriginal &&
              detail.keptOriginal == null
        ? ('Keep the original', GPhotoFidelity.ORIGINAL)
        : detail.fidelityOverride == GPhotoFidelity.ORIGINAL
        ? ('Follow the library’s setting', null)
        : null;
    return Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        Text('KEPT AS', style: NfType.eyebrow),
        const SizedBox(height: 3),
        Text(kept, style: NfType.body),
        if (change case (final label, final fidelity)) ...[
          const SizedBox(height: 8),
          SignalBuilder(
            builder: (context) => NfButton(
              label: label,
              size: NfButtonSize.small,
              style: NfButtonStyle.ghost,
              busy: _busy.value,
              onPressed: () => _keep(fidelity),
            ),
          ),
        ],
      ],
    );
  }
}

/// "Original", or "Storage saver" with when its original goes, or why the
/// storage saver keeps it.
String keptAs({
  required GPhotoFidelity fidelity,
  required bool hasOriginal,
  DateTime? discardAt,
  GPhotoKeptReason? keptOriginal,
}) {
  if (fidelity == GPhotoFidelity.ORIGINAL) return 'Original';
  if (!hasOriginal) return 'Storage saver';
  if (keptOriginal != null) {
    return 'Storage saver · original kept: ${_keptBecause(keptOriginal)}';
  }
  final until = discardAt == null
      ? 'it’s optimized'
      : DateFormat.yMMMd().format(discardAt.toLocal());
  return 'Storage saver · original until $until';
}

String _keptBecause(GPhotoKeptReason reason) => switch (reason) {
  GPhotoKeptReason.RAW => 'it’s a RAW file',
  GPhotoKeptReason.SAME_FORMAT => 'already the copies’ format and size',
  GPhotoKeptReason.COMPACT => 'already compact',
  GPhotoKeptReason.SMALL_SAVING => 'a copy saved too little',
  GPhotoKeptReason.TRANSPARENT => 'it has transparency',
  GPhotoKeptReason.TOO_LARGE => 'too large to copy',
  GPhotoKeptReason.ANIMATED => 'it’s an animation',
  GPhotoKeptReason.PARTS_UNREAD => 'some of it couldn’t be read',
  _ => 'no copy',
};

class InfoRows extends StatelessWidget {
  const InfoRows(
    this.rows, {
    super.key,
    this.notes = const {},
    this.footer = const [],
  });
  final List<(String, String)> rows;

  /// A quieter second line under a row, by its label.
  final Map<String, String> notes;
  final List<Widget> footer;

  @override
  Widget build(BuildContext context) => Column(
    mainAxisSize: MainAxisSize.min,
    crossAxisAlignment: CrossAxisAlignment.start,
    children: [
      Text('Details', style: NfType.sectionTitle),
      const SizedBox(height: 14),
      for (final (label, value) in rows) ...[
        Text(label.toUpperCase(), style: NfType.eyebrow),
        const SizedBox(height: 3),
        SelectableText(value, style: NfType.body),
        if (notes[label] case final note?) ...[
          const SizedBox(height: 2),
          SelectableText(note, style: NfType.caption),
        ],
        const SizedBox(height: 14),
      ],
      ...footer,
    ],
  );
}

/// "Kyoto, Japan" rather than "Kyoto, Kyoto, Japan": a city named for its
/// region says it once.
String? placeName(GPhotoAssetDetailData_photoAsset_place? place) {
  if (place == null) return null;
  final parts = <String>[];
  for (final part in [place.name, place.region, place.country]) {
    if (part != null && (parts.isEmpty || parts.last != part)) parts.add(part);
  }
  return parts.join(', ');
}

String daysLeft(int days) => days == 1 ? '1 day' : '$days days';

String? megapixels(int width, int height) => width > 0 && height > 0
    ? '${(width * height / 1e6).toStringAsFixed(1)} MP · $width × $height'
    : null;

/// Shown in the zone it was taken in, when the camera said.
String fullDate(DateTime value, int? offsetMinutes) {
  final format = DateFormat.yMMMMEEEEd().add_jm();
  if (offsetMinutes == null) return format.format(value.toLocal());
  final local = value.toUtc().add(Duration(minutes: offsetMinutes));
  final sign = offsetMinutes < 0 ? '−' : '+';
  final abs = offsetMinutes.abs();
  final minutes = abs % 60;
  final zone =
      'UTC$sign${abs ~/ 60}${minutes > 0 ? ':${minutes.toString().padLeft(2, '0')}' : ''}';
  return '${format.format(local)} · $zone';
}
