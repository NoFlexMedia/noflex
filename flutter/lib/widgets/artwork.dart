// SPDX-License-Identifier: AGPL-3.0-only

import 'dart:io';

import 'package:cached_network_image/cached_network_image.dart';
import 'package:flutter/material.dart';
import 'package:phosphor_icons/phosphor_icons.dart';
import 'package:signals_flutter/signals_flutter.dart';

import '../di.dart';
import '../models/work.dart';
import '../services/indexing_service.dart';
import '../services/tokens.dart';
import '../theme.dart';
import '../utils/images.dart';
import 'indexing_overlay.dart';

/// A work's art at the size it's drawn, asking the server to resize it. Falls
/// back to the kind's icon so an unmatched title still reads as something.
class Artwork extends StatelessWidget {
  const Artwork({
    super.key,
    required this.work,
    this.kind = ArtKind.poster,
    this.fit = BoxFit.cover,
    this.radius = NfRadii.m,
    this.localPath,
    this.previewWidth,
  });

  final WorkSummary work;
  final ArtKind kind;
  final BoxFit fit;
  final double radius;

  /// An offline copy, preferred over the network.
  final String? localPath;

  /// A width this picture has already been drawn at, shown until this size
  /// arrives.
  final double? previewWidth;

  @override
  Widget build(BuildContext context) {
    // Backdrops and logos sit behind or beside a poster that already says so.
    if (work.indexing == null ||
        work.server != null ||
        (kind != ArtKind.poster && kind != ArtKind.thumb)) {
      return _picture(work, fallbackIcon: true);
    }
    return SignalBuilder(
      builder: (context) {
        final current = getIt<IndexingService>().latest(work);
        final stage = current.indexing;
        if (stage == null) return _picture(current, fallbackIcon: true);
        return Stack(
          fit: StackFit.expand,
          children: [
            _picture(current, fallbackIcon: false),
            IndexingOverlay(
              workId: work.id,
              stage: stage,
              hasArt:
                  localPath != null || pickImage(current.images, kind) != null,
              wide: kind == ArtKind.thumb,
            ),
          ],
        );
      },
    );
  }

  Widget _picture(WorkSummary work, {required bool fallbackIcon}) {
    final url = pickImage(work.images, kind);
    final local = localPath;
    return ClipRRect(
      borderRadius: BorderRadius.circular(radius),
      child: ColoredBox(
        color: NfColors.surface2,
        child: LayoutBuilder(
          builder: (context, constraints) {
            final fallback = kind == ArtKind.logo || !fallbackIcon
                ? const SizedBox.shrink()
                : Center(
                    child: Icon(
                      _iconFor(work.kind),
                      size: 28,
                      color: NfColors.text3,
                    ),
                  );
            if (local != null) {
              return Image.file(
                File(local),
                fit: fit,
                width: double.infinity,
                height: double.infinity,
                errorBuilder: (_, _, _) => fallback,
              );
            }
            if (url == null) return fallback;
            final ratio = MediaQuery.devicePixelRatioOf(context);
            final width = constraints.maxWidth.isFinite
                ? constraints.maxWidth * ratio
                : 600.0;
            final absolute = getIt<TokenStore>().absolute(url);
            final sized = sizedImage(absolute, imageWidthStep(width));
            final preview = switch (previewWidth) {
              final seen? => sizedImage(absolute, imageWidthStep(seen * ratio)),
              null => null,
            };
            return CachedNetworkImage(
              imageUrl: sized,
              cacheKey: imageCacheKey(sized),
              errorListener: forgetOnError(imageCacheKey(sized)),
              fit: fit,
              width: double.infinity,
              height: double.infinity,
              fadeInDuration: NfMotion.base,
              // Crossing a step while resizing shouldn't blank the picture.
              useOldImageOnUrlChange: true,
              placeholder: (_, _) => preview == null
                  ? const SizedBox.shrink()
                  : Image(
                      image: CachedNetworkImageProvider(
                        preview,
                        cacheKey: imageCacheKey(preview),
                        errorListener: forgetOnError(imageCacheKey(preview)),
                      ),
                      fit: fit,
                      width: double.infinity,
                      height: double.infinity,
                      errorBuilder: (_, _, _) => const SizedBox.shrink(),
                    ),
              errorWidget: (_, _, _) => fallback,
            );
          },
        ),
      ),
    );
  }

  static IconData _iconFor(String kind) => switch (kind) {
    'SERIES' || 'SEASON' || 'EPISODE' => PhosphorIconsRegular.television,
    'ALBUM' || 'TRACK' || 'ARTIST' => PhosphorIconsRegular.musicNotes,
    'AUDIO_BOOK' => PhosphorIconsRegular.bookOpen,
    'PHOTO' => PhosphorIconsRegular.image,
    _ => PhosphorIconsRegular.filmStrip,
  };
}
