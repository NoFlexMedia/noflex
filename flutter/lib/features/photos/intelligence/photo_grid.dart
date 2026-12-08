// SPDX-License-Identifier: AGPL-3.0-only
//
// What search and duplicates show photos with: an even grid of squares, as
// the web's `AssetGrid.svelte`, ranked or grouped rather than dated; and a
// person's or pet's face cut from their cover, as its `FaceCover.svelte`.

import 'package:material_ui/material_ui.dart';
import 'package:phosphor_icons/phosphor_icons.dart';
import 'package:signals_flutter/signals_flutter.dart';

import '../../../graphql/__generated__/schema.schema.gql.dart';
import '../../../theme.dart';
import '../photo_models.dart';
import '../photo_saving.dart';
import '../photo_tile.dart';
import '../photo_viewer.dart';
import '../selection_bar.dart';
import '../backup/device_library.dart';

/// The viewer over a list that isn't a timeline: it can only save.
void openListViewer(ReadonlySignal<List<PhotoItem>> items, PhotoItem item) =>
    openPhotoViewer(
      items,
      item,
      actions: (item, PhotoDetail? detail) => [
        if (item is RemotePhoto)
          PhotoAction(
            key: 'download',
            label: hasCameraRoll ? 'Save to phone' : 'Download',
            icon: PhosphorIconsRegular.downloadSimple,
            run: () => saveFromViewer(item, detail),
          ),
      ],
    );

/// Photos as an even grid of squares, more columns as there's more room.
/// With [selected], a tap toggles one through [onToggle] instead of opening
/// it. [label] says what each one is, for screen readers.
class PhotoGrid extends StatelessWidget {
  const PhotoGrid({
    super.key,
    required this.photos,
    this.onOpen,
    this.selected,
    this.onToggle,
    this.label,
    this.shrinkWrap = false,
    this.padding = EdgeInsets.zero,
  });

  final List<RemotePhoto> photos;
  final void Function(RemotePhoto photo)? onOpen;
  final Set<String>? selected;
  final void Function(RemotePhoto photo)? onToggle;
  final String Function(RemotePhoto photo)? label;

  /// Inside another list, as a group of duplicates is.
  final bool shrinkWrap;
  final EdgeInsets padding;

  @override
  Widget build(BuildContext context) => LayoutBuilder(
    builder: (context, constraints) {
      final narrow = constraints.maxWidth < 640;
      final min = narrow ? 104.0 : 150.0;
      final gap = narrow ? 2.0 : 4.0;
      final columns = ((constraints.maxWidth + gap) / (min + gap))
          .floor()
          .clamp(2, 12);
      return GridView.builder(
        shrinkWrap: shrinkWrap,
        physics: shrinkWrap ? const NeverScrollableScrollPhysics() : null,
        padding: padding,
        gridDelegate: SliverGridDelegateWithFixedCrossAxisCount(
          crossAxisCount: columns,
          mainAxisSpacing: gap,
          crossAxisSpacing: gap,
        ),
        itemCount: photos.length,
        itemBuilder: (context, index) {
          final photo = photos[index];
          final selected = this.selected;
          final chosen = selected?.contains(photo.workId) ?? false;
          final tile = Semantics(
            label: label?.call(photo),
            child: PhotoTile(
              item: photo,
              selected: chosen,
              onOpen: selected != null
                  ? () => onToggle?.call(photo)
                  : () => onOpen?.call(photo),
            ),
          );
          if (selected == null) return tile;
          return Stack(
            fit: StackFit.expand,
            children: [
              tile,
              // Top left, as the timeline's check is: badges sit top right.
              Positioned(
                top: 8,
                left: 8,
                child: IgnorePointer(
                  child: AnimatedContainer(
                    duration: NfMotion.fast,
                    width: 24,
                    height: 24,
                    decoration: BoxDecoration(
                      shape: BoxShape.circle,
                      color: chosen ? NfColors.accent : const Color(0x4D000000),
                      border: Border.all(
                        color: chosen ? NfColors.accent : Colors.white,
                        width: 2,
                      ),
                    ),
                    child: chosen
                        ? const Icon(
                            PhosphorIconsBold.check,
                            size: 14,
                            color: NfColors.accentInk,
                          )
                        : null,
                  ),
                ),
              ),
            ],
          );
        },
      );
    },
  );
}

/// The square around a face's [box] (shares of the photo), with room
/// around it, as a part of a photo of [aspect] (width over height): its
/// left, top and side in units of the photo's height.
({double left, double top, double side}) faceSquare(
  ({double x, double y, double width, double height}) box,
  double aspect, {
  required bool pet,
}) {
  final side =
      (box.width * aspect > box.height ? box.width * aspect : box.height) *
      (pet ? 1.1 : 1.6);
  final cx = (box.x + box.width / 2) * aspect;
  final cy = box.y + box.height / 2;
  return (left: cx - side / 2, top: cy - side / 2, side: side);
}

/// A person's or pet's face, cut from their cover photo's thumbnail and
/// scaled to fill a circle.
class FaceCover extends StatelessWidget {
  const FaceCover({
    super.key,
    required this.kind,
    this.box,
    this.thumbUrl,
    this.aspectRatio,
    this.size = 96,
  });

  final GDetectionKind kind;
  final ({double x, double y, double width, double height})? box;
  final String? thumbUrl;
  final double? aspectRatio;
  final double size;

  @override
  Widget build(BuildContext context) {
    final box = this.box;
    final url = thumbUrl;
    final aspect = aspectRatio;
    final pet = kind == GDetectionKind.PET;
    Widget picture = Icon(
      pet ? PhosphorIconsRegular.pawPrint : PhosphorIconsRegular.user,
      size: size / 2.4,
      color: NfColors.text3,
    );
    if (box != null && url != null && aspect != null && aspect > 0) {
      final square = faceSquare(box, aspect, pet: pet);
      final scale = size / square.side;
      picture = Stack(
        clipBehavior: Clip.hardEdge,
        children: [
          Positioned(
            left: -square.left * scale,
            top: -square.top * scale,
            width: aspect * scale,
            height: scale,
            child: Image(
              image: photoImage(url),
              fit: BoxFit.fill,
              errorBuilder: (_, _, _) => const SizedBox.shrink(),
            ),
          ),
        ],
      );
    }
    return ClipOval(
      child: Container(
        width: size,
        height: size,
        color: NfColors.surface2,
        alignment: Alignment.center,
        child: picture,
      ),
    );
  }
}
