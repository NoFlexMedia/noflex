// SPDX-License-Identifier: AGPL-3.0-only

import 'package:cached_network_image/cached_network_image.dart';
import 'package:flutter/material.dart';
import 'package:phosphor_icons/phosphor_icons.dart';
import 'package:photo_manager/photo_manager.dart';
import 'package:photo_manager_image_provider/photo_manager_image_provider.dart';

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
ImageProvider photoImage(String url) {
  final absolute = getIt<TokenStore>().absolute(url);
  return CachedNetworkImageProvider(
    absolute,
    cacheKey: imageCacheKey(absolute),
  );
}

/// One square of the timeline: the ThumbHash first, the thumbnail over it.
class PhotoTile extends StatelessWidget {
  const PhotoTile({super.key, required this.item, required this.onOpen});

  final PhotoItem item;
  final VoidCallback onOpen;

  @override
  Widget build(BuildContext context) {
    final item = this.item;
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
              image: photoImage(thumbUrl),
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
    return Semantics(
      button: true,
      label:
          '${item.isVideo ? 'Video' : 'Photo'}${item is LocalPhoto ? ', not backed up' : ''}',
      child: NfPressable(
        scale: 0.97,
        builder: (context, onPress) => Material(
          color: NfColors.surface2,
          clipBehavior: Clip.antiAlias,
          borderRadius: BorderRadius.circular(2),
          child: InkWell(
            onTap: onOpen,
            onHighlightChanged: onPress,
            child: Stack(
              fit: StackFit.expand,
              children: [
                picture,
                if (item.isVideo)
                  const _Badge(
                    icon: PhosphorIconsFill.play,
                    alignment: Alignment.topRight,
                  )
                else if (item case RemotePhoto(hasMotion: true))
                  const _Badge(
                    icon: PhosphorIconsBold.aperture,
                    alignment: Alignment.topRight,
                  ),
                if (item case RemotePhoto(favorite: true))
                  const _Badge(
                    icon: PhosphorIconsFill.heart,
                    alignment: Alignment.topLeft,
                    color: NfColors.danger,
                  ),
                if (item is LocalPhoto)
                  const _Badge(
                    icon: PhosphorIconsBold.cloudSlash,
                    alignment: Alignment.bottomRight,
                    label: 'Not backed up',
                  ),
              ],
            ),
          ),
        ),
      ),
    );
  }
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
