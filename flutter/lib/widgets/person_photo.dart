// SPDX-License-Identifier: AGPL-3.0-only

import 'package:cached_network_image/cached_network_image.dart';
import 'package:material_ui/material_ui.dart';

import '../di.dart';
import '../services/tokens.dart';
import '../theme.dart';
import '../utils/images.dart';
import 'user_avatar.dart';

/// A cast or crew member's photo in a circle, over their initials on a colour
/// of their own so a missing or failed one still tells people apart. Providers'
/// photos are head-and-shoulders portraits, asked for whole and cut to the
/// circle a quarter of the way down, where the face is, as the web and the TV
/// cut them. Decorative: whatever's beside it names them.
class PersonPhoto extends StatelessWidget {
  const PersonPhoto({
    super.key,
    required this.name,
    required this.url,
    this.size = 48,
    this.server,
  });

  final String name;
  final String? url;
  final double size;

  /// A linked server's origin, for a photo of one of its titles.
  final String? server;

  /// The same hue for a name everywhere, as the web's faces have.
  static double hueOf(String name) =>
      (name.codeUnits.fold(0, (sum, unit) => sum + unit) % 360).toDouble();

  @override
  Widget build(BuildContext context) {
    final hue = hueOf(name);
    final path = url;
    final absolute = path == null
        ? null
        : path.startsWith('/') && server != null
        ? '$server$path'
        : getIt<TokenStore>().absolute(path);
    final pixels = imageWidthStep(
      size * MediaQuery.devicePixelRatioOf(context),
    );
    final sized = absolute == null ? null : sizedImage(absolute, pixels);
    return ExcludeSemantics(
      child: Container(
        width: size,
        height: size,
        clipBehavior: Clip.antiAlias,
        decoration: BoxDecoration(
          shape: BoxShape.circle,
          color: HSLColor.fromAHSL(1, hue, 0.24, 0.18).toColor(),
        ),
        child: Stack(
          fit: StackFit.expand,
          children: [
            Center(
              child: Text(
                initialsOf(name),
                style: nfText(
                  size * 0.34,
                  weight: 650,
                  color: HSLColor.fromAHSL(1, hue, 0.40, 0.82).toColor(),
                ),
              ),
            ),
            if (sized != null)
              CachedNetworkImage(
                imageUrl: sized,
                cacheKey: imageCacheKey(sized),
                errorListener: forgetOnError(imageCacheKey(sized)),
                fit: BoxFit.cover,
                // 25% from the top: a portrait's face, never squashed.
                alignment: const Alignment(0, -0.5),
                fadeInDuration: NfMotion.base,
                placeholder: (_, _) => const SizedBox.shrink(),
                errorWidget: (_, _, _) => const SizedBox.shrink(),
              ),
          ],
        ),
      ),
    );
  }
}
