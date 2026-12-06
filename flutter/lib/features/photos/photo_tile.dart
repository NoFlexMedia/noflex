// SPDX-License-Identifier: AGPL-3.0-only

import 'dart:async';

import 'package:cached_network_image/cached_network_image.dart';
import 'package:flutter/material.dart';
import 'package:phosphor_icons/phosphor_icons.dart';
import 'package:photo_manager/photo_manager.dart';
import 'package:photo_manager_image_provider/photo_manager_image_provider.dart';
import 'package:signals_flutter/signals_flutter.dart';

import '../../di.dart';
import '../../services/tokens.dart';
import '../../theme.dart';
import '../../utils/images.dart';
import '../../widgets/nf_press.dart';
import 'photo_models.dart';
import 'thumbhash.dart';

/// The device's own copy of a photo, for drawing it before it's backed up.
AssetEntity assetOf(LocalPhoto photo) => AssetEntity(
  id: photo.assetId,
  typeInt: photo.isVideo ? 2 : 1,
  width: photo.width,
  height: photo.height,
);

/// A signed `/photos/assets/...` URL as this app requests it. The token
/// stays out of the cache's key: it's signed afresh on every read.
///
/// A [sealed] picture (the Locked Folder's) is held only in memory, never
/// in the disk cache, and [sealedImages] lets locking forget it there too.
ImageProvider photoImage(String url, {bool sealed = false}) {
  final absolute = getIt<TokenStore>().absolute(url);
  if (sealed) {
    final key = imageCacheKey(absolute);
    return sealedImages[key] ??= NetworkImage(absolute);
  }
  final key = imageCacheKey(absolute);
  return CachedNetworkImageProvider(
    absolute,
    cacheKey: key,
    errorListener: forgetOnError(key),
  );
}

/// The Locked Folder's pictures drawn since it was last locked, by URL
/// without its token, so the same picture is one provider.
final sealedImages = <String, NetworkImage>{};

/// Drop every Locked Folder picture from memory.
void forgetSealedImages() {
  for (final provider in sealedImages.values) {
    unawaited(provider.evict());
  }
  sealedImages.clear();
}

/// Take [photos]' pictures out of the disk cache and memory, as when they
/// go into the Locked Folder: its pictures are never kept unsealed.
Future<void> forgetCachedPictures(Iterable<RemotePhoto> photos) async {
  final tokens = getIt<TokenStore>();
  for (final photo in photos) {
    final thumb = photo.thumbUrl;
    if (thumb == null) continue;
    final absolute = tokens.absolute(thumb);
    final key = imageCacheKey(absolute);
    final previewKey = previewCacheKey(key);
    for (final each in {key, previewKey}) {
      await CachedNetworkImageProvider(
        absolute,
        cacheKey: each,
        errorListener: forgetOnError(each),
      ).evict();
      await CachedNetworkImageProvider.defaultCacheManager.removeFile(each);
    }
  }
}

/// The cache key of the preview whose thumbnail is kept under [thumbKey]:
/// the same address but for its last part, and the same version, as a
/// photo's pictures share one.
String previewCacheKey(String thumbKey) =>
    thumbKey.replaceFirst(RegExp(r'/thumb(?=\?|$)'), '/preview');

/// Days until a trashed photo is deleted for good.
int daysLeftInTrash(DateTime trashedAt, [DateTime? now]) {
  final gone = trashedAt.add(const Duration(days: 30));
  final left = gone.difference(now ?? DateTime.now());
  return left.isNegative ? 0 : (left.inHours / 24).ceil();
}

/// One square of the timeline: the ThumbHash first, the thumbnail over it.
/// While picking, a check sits in its corner and a picked one draws in.
class PhotoTile extends StatelessWidget {
  const PhotoTile({
    super.key,
    required this.item,
    required this.onOpen,
    this.selecting = false,
    this.selected = false,
    this.onPick,
    this.owner,
    this.markLocal = true,
  });

  final PhotoItem item;
  final VoidCallback onOpen;

  /// Whether anything is picked, which shows every tile's check.
  final bool selecting;
  final bool selected;

  /// Pick or unpick it from its check; null where it can't be picked.
  final VoidCallback? onPick;

  /// Whoever shared it, when it isn't the viewer's.
  final String? owner;

  /// Mark a device photo as not backed up; a picker of the device's own
  /// doesn't know.
  final bool markLocal;

  @override
  Widget build(BuildContext context) {
    final item = this.item;
    final sealed = item is RemotePhoto && item.locked;
    final Widget picture = switch (item) {
      RemotePhoto(:final thumbhash, :final thumbUrl) => Stack(
        fit: StackFit.expand,
        children: [
          if (thumbhash != null)
            Image(
              image: ThumbHashImage(thumbhash),
              fit: BoxFit.cover,
              gaplessPlayback: true,
              errorBuilder: (_, _, _) => const SizedBox.shrink(),
            ),
          if (thumbUrl != null)
            Image(
              image: photoImage(thumbUrl, sealed: sealed),
              fit: BoxFit.cover,
              frameBuilder: (context, child, frame, synchronous) =>
                  AnimatedOpacity(
                    opacity: frame == null ? 0 : 1,
                    duration:
                        synchronous || MediaQuery.disableAnimationsOf(context)
                        ? Duration.zero
                        : NfMotion.base,
                    curve: NfMotion.easeOut,
                    child: child,
                  ),
              errorBuilder: (_, _, _) => const SizedBox.shrink(),
            ),
        ],
      ),
      LocalPhoto() => Image(
        image: AssetEntityImageProvider(
          assetOf(item),
          isOriginal: false,
          thumbnailSize: const ThumbnailSize.square(360),
        ),
        fit: BoxFit.cover,
        errorBuilder: (_, _, _) => const SizedBox.shrink(),
      ),
    };
    final still = MediaQuery.disableAnimationsOf(context);
    final trashedAt = item is RemotePhoto ? item.trashedAt : null;
    final tile = Semantics(
      button: true,
      selected: selected,
      label:
          '${item.isVideo ? 'Video' : 'Photo'}'
          '${item is LocalPhoto && markLocal ? ', not backed up' : ''}'
          '${owner != null ? ', shared by $owner' : ''}',
      child: NfPressable(
        scale: 0.97,
        builder: (context, onPress) => Material(
          color: NfColors.surface2,
          clipBehavior: Clip.antiAlias,
          borderRadius: BorderRadius.circular(2),
          child: InkWell(
            onTap: onOpen,
            onHighlightChanged: onPress,
            child: AnimatedPadding(
              padding: EdgeInsets.all(selected ? 10 : 0),
              duration: still ? Duration.zero : NfMotion.fast,
              curve: NfMotion.easeOut,
              child: ClipRRect(
                borderRadius: BorderRadius.circular(selected ? 6 : 0),
                child: Stack(
                  fit: StackFit.expand,
                  children: [
                    picture,
                    if (item.isVideo)
                      const _Badge(
                        icon: PhosphorIconsFill.play,
                        alignment: Alignment.topRight,
                      )
                    else if (item case RemotePhoto(:final burstCount)
                        when burstCount > 1)
                      _BurstCount(burstCount)
                    else if (item case RemotePhoto(hasMotion: true))
                      const _Badge(
                        icon: PhosphorIconsBold.aperture,
                        alignment: Alignment.topRight,
                        label: 'Motion photo',
                      )
                    else if (item case RemotePhoto(isAnimated: true))
                      const _Badge(
                        icon: PhosphorIconsBold.gif,
                        alignment: Alignment.topRight,
                        label: 'Animation',
                      )
                    else if (item case RemotePhoto(isPanorama: true))
                      const _Badge(
                        icon: PhosphorIconsBold.panorama,
                        alignment: Alignment.topRight,
                        label: 'Panorama',
                      ),
                    if (owner != null)
                      _OwnerMark(owner!)
                    else if (item case RemotePhoto(favorite: true))
                      const _Badge(
                        icon: PhosphorIconsFill.heart,
                        alignment: Alignment.bottomLeft,
                        color: NfColors.danger,
                      ),
                    if (item is LocalPhoto && markLocal)
                      const _Badge(
                        icon: PhosphorIconsBold.cloudSlash,
                        alignment: Alignment.bottomRight,
                        label: 'Not backed up',
                      ),
                    if (trashedAt != null)
                      _DaysLeft(daysLeftInTrash(trashedAt)),
                  ],
                ),
              ),
            ),
          ),
        ),
      ),
    );
    final onPick = this.onPick;
    if (onPick == null) return tile;
    return _Pickable(
      selecting: selecting,
      selected: selected,
      onPick: onPick,
      child: tile,
    );
  }
}

/// A tile's check: shown while picking, or under a pointer hovering it.
class _Pickable extends StatefulWidget {
  const _Pickable({
    required this.selecting,
    required this.selected,
    required this.onPick,
    required this.child,
  });

  final bool selecting;
  final bool selected;
  final VoidCallback onPick;
  final Widget child;

  @override
  State<_Pickable> createState() => _PickableState();
}

class _PickableState extends State<_Pickable> {
  final _hovered = signal(false);

  @override
  Widget build(BuildContext context) => MouseRegion(
    onEnter: (_) => _hovered.value = true,
    onExit: (_) => _hovered.value = false,
    child: Stack(
      fit: StackFit.expand,
      children: [
        widget.child,
        SignalBuilder(
          builder: (context) {
            final shown = widget.selecting || widget.selected || _hovered.value;
            return Align(
              alignment: Alignment.topLeft,
              child: AnimatedOpacity(
                opacity: shown ? 1 : 0,
                duration: NfMotion.fast,
                child: IgnorePointer(
                  ignoring: !shown,
                  child: Semantics(
                    button: true,
                    label: widget.selected ? 'Unselect' : 'Select',
                    child: GestureDetector(
                      behavior: HitTestBehavior.opaque,
                      onTap: widget.onPick,
                      child: Padding(
                        padding: const EdgeInsets.all(5),
                        child: Icon(
                          widget.selected
                              ? PhosphorIconsFill.checkCircle
                              : PhosphorIconsRegular.circle,
                          size: 22,
                          color: widget.selected
                              ? NfColors.accent
                              : Colors.white,
                          shadows: const [
                            Shadow(color: Color(0x99000000), blurRadius: 4),
                          ],
                        ),
                      ),
                    ),
                  ),
                ),
              ),
            );
          },
        ),
      ],
    ),
  );
}

/// The initial of whoever shared a photo merged into the timeline.
class _OwnerMark extends StatelessWidget {
  const _OwnerMark(this.owner);
  final String owner;

  @override
  Widget build(BuildContext context) => Align(
    alignment: Alignment.bottomLeft,
    child: Padding(
      padding: const EdgeInsets.all(6),
      child: Tooltip(
        message: 'Shared by $owner',
        child: Container(
          width: 22,
          height: 22,
          alignment: Alignment.center,
          decoration: const BoxDecoration(
            shape: BoxShape.circle,
            gradient: LinearGradient(
              colors: [NfColors.accent, Color(0xFF8DE2C5)],
            ),
          ),
          child: Text(
            owner.isEmpty ? '?' : owner.characters.first.toUpperCase(),
            style: nfText(11, weight: 700, color: NfColors.accentInk),
          ),
        ),
      ),
    ),
  );
}

/// Days a trashed photo has left, in its corner.
class _DaysLeft extends StatelessWidget {
  const _DaysLeft(this.days);
  final int days;

  @override
  Widget build(BuildContext context) => Align(
    alignment: Alignment.bottomRight,
    child: Padding(
      padding: const EdgeInsets.all(6),
      child: Container(
        padding: const EdgeInsets.symmetric(horizontal: 7, vertical: 2),
        decoration: BoxDecoration(
          color: const Color(0x8C000000),
          borderRadius: BorderRadius.circular(NfRadii.pill),
        ),
        child: Text(
          days == 1 ? '1 day' : '$days days',
          style: nfText(11, weight: 600, color: Colors.white),
        ),
      ),
    ),
  );
}

/// How many frames a burst's cover stands for.
class _BurstCount extends StatelessWidget {
  const _BurstCount(this.count);
  final int count;

  @override
  Widget build(BuildContext context) => Align(
    alignment: Alignment.topRight,
    child: Padding(
      padding: const EdgeInsets.all(6),
      child: Semantics(
        label: 'Burst of $count',
        child: Container(
          height: 22,
          padding: const EdgeInsets.symmetric(horizontal: 7),
          decoration: BoxDecoration(
            color: const Color(0x73000000),
            borderRadius: BorderRadius.circular(NfRadii.pill),
          ),
          child: Row(
            mainAxisSize: MainAxisSize.min,
            children: [
              const Icon(
                PhosphorIconsBold.stack,
                size: 12,
                color: Colors.white,
              ),
              const SizedBox(width: 3),
              Text(
                '$count',
                style: nfText(11, weight: 600, color: Colors.white),
              ),
            ],
          ),
        ),
      ),
    ),
  );
}

class _Badge extends StatelessWidget {
  const _Badge({
    required this.icon,
    required this.alignment,
    this.color = Colors.white,
    this.label,
  });

  final IconData icon;
  final Alignment alignment;
  final Color color;
  final String? label;

  @override
  Widget build(BuildContext context) => Align(
    alignment: alignment,
    child: Padding(
      padding: const EdgeInsets.all(6),
      child: Container(
        width: 22,
        height: 22,
        decoration: const BoxDecoration(
          color: Color(0x73000000),
          shape: BoxShape.circle,
        ),
        child: Icon(icon, size: 13, color: color, semanticLabel: label),
      ),
    ),
  );
}
