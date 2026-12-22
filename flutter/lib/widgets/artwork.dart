// SPDX-License-Identifier: AGPL-3.0-only

import 'dart:async';
import 'dart:io';
import 'dart:ui' show ImageFilter;

import 'package:cached_network_image/cached_network_image.dart';
import 'package:material_ui/material_ui.dart';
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
    final logo = kind == ArtKind.logo;
    // A logo lines up with the text under it, whatever its shape.
    final alignment = logo ? Alignment.bottomLeft : Alignment.center;
    return ClipRRect(
      borderRadius: BorderRadius.circular(radius),
      child: ColoredBox(
        // A logo is a cut-out, so a placeholder's fill shows as a box behind it.
        color: logo ? Colors.transparent : NfColors.surface2,
        child: LayoutBuilder(
          builder: (context, constraints) {
            final fallback = logo || !fallbackIcon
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
                alignment: alignment,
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
            final art = _NetworkArt(
              url: sized,
              preview: preview,
              fit: fit,
              alignment: alignment,
              fallback: fallback,
            );
            // An audiobook's square cover sits whole over a blurred fill of
            // itself in a poster's frame, rather than losing its sides.
            final frame = constraints.maxWidth / constraints.maxHeight;
            if (work.kind != 'AUDIO_BOOK' ||
                kind != ArtKind.poster ||
                fit != BoxFit.cover ||
                !frame.isFinite ||
                frame > 0.85) {
              return art;
            }
            return Stack(
              fit: StackFit.expand,
              children: [
                ImageFiltered(
                  imageFilter: ImageFilter.blur(sigmaX: 18, sigmaY: 18),
                  child: Opacity(opacity: 0.7, child: art),
                ),
                _NetworkArt(
                  url: sized,
                  preview: preview,
                  fit: BoxFit.contain,
                  fallback: fallback,
                ),
              ],
            );
          },
        ),
      ),
    );
  }

  static IconData _iconFor(String kind) => switch (kind) {
    'SERIES' || 'SEASON' || 'EPISODE' => PhosphorIconsRegular.television,
    'ALBUM' || 'TRACK' || 'ARTIST' => PhosphorIconsRegular.musicNotes,
    'AUDIO_BOOK' => PhosphorIconsRegular.headphones,
    'BOOK' => PhosphorIconsRegular.book,
    'PHOTO' => PhosphorIconsRegular.image,
    _ => PhosphorIconsRegular.filmStrip,
  };
}

/// A picture from the server, resolving in from its placeholder: it fades in
/// and settles from a touch larger, as on the web. One already at hand is
/// simply there.
class _NetworkArt extends StatefulWidget {
  const _NetworkArt({
    required this.url,
    required this.preview,
    required this.fit,
    this.alignment = Alignment.center,
    required this.fallback,
  });

  final String url;

  /// The same picture at a size already drawn, shown until this one arrives.
  final String? preview;
  final BoxFit fit;
  final Alignment alignment;
  final Widget fallback;

  @override
  State<_NetworkArt> createState() => _NetworkArtState();
}

class _NetworkArtState extends State<_NetworkArt>
    with SingleTickerProviderStateMixin {
  late final _settle = AnimationController(
    vsync: this,
    duration: NfMotion.artworkSettle,
    value: 1,
  );
  late final _scale = _settle.drive(
    Tween<double>(
      begin: NfMotion.artworkScale,
      end: 1,
    ).chain(CurveTween(curve: NfMotion.easeOut)),
  );

  /// Whether the placeholder showed: the picture is arriving, not at hand.
  var _waited = false;
  var _settled = false;

  @override
  void dispose() {
    _settle.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final still = MediaQuery.disableAnimationsOf(context);
    final preview = widget.preview;
    return CachedNetworkImage(
      imageUrl: widget.url,
      cacheKey: imageCacheKey(widget.url),
      errorListener: forgetOnError(imageCacheKey(widget.url)),
      fit: widget.fit,
      alignment: widget.alignment,
      width: double.infinity,
      height: double.infinity,
      fadeInDuration: still ? Duration.zero : NfMotion.slow,
      fadeInCurve: NfMotion.easeOut,
      // Outlasting the fade in, so a preview under it doesn't dip.
      fadeOutDuration: still ? Duration.zero : NfMotion.artworkSettle,
      // Crossing a step while resizing shouldn't blank the picture.
      useOldImageOnUrlChange: true,
      imageBuilder: (context, image) {
        // Over a preview of itself it only sharpens, so it stays put.
        if (!_settled && _waited && preview == null && !still) {
          // Nothing listens yet, so this is safe mid-build.
          _settle.value = 0;
          unawaited(_settle.forward());
        }
        _settled = true;
        return ScaleTransition(
          scale: _scale,
          child: Image(
            image: image,
            fit: widget.fit,
            alignment: widget.alignment,
            width: double.infinity,
            height: double.infinity,
          ),
        );
      },
      placeholder: (_, _) {
        _waited = true;
        return preview == null
            ? const SizedBox.shrink()
            : Image(
                image: CachedNetworkImageProvider(
                  preview,
                  cacheKey: imageCacheKey(preview),
                  errorListener: forgetOnError(imageCacheKey(preview)),
                ),
                fit: widget.fit,
                alignment: widget.alignment,
                width: double.infinity,
                height: double.infinity,
                errorBuilder: (_, _, _) => const SizedBox.shrink(),
              );
      },
      errorWidget: (_, _, _) => widget.fallback,
    );
  }
}
