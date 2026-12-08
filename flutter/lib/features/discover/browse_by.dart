// SPDX-License-Identifier: AGPL-3.0-only
//
// Discover's ways in: genres as cards over a title's backdrop, studios and
// networks as logos in their own colours on the tile their tone reads on,
// streaming services as their app icons. Each opens the filtered grid of its
// one value.

import 'package:cached_network_image/cached_network_image.dart';
import 'package:material_ui/material_ui.dart';

import '../../di.dart';
import '../../services/tokens.dart';
import '../../theme.dart';
import '../../utils/images.dart';
import '../../layout/window.dart';
import '../../widgets/nf_press.dart';
import '../../widgets/nf_state.dart';
import '../../widgets/rail.dart';
import '../../widgets/rollout.dart';
import 'discover_filter.dart';

enum ChoiceLook { genre, logo, icon }

/// A rail of [ChoiceTile]s; skeletons in its shape while [items] is null.
class ChoiceRail extends StatelessWidget {
  const ChoiceRail({
    super.key,
    required this.title,
    required this.items,
    required this.look,
    required this.onOpen,
    this.eyebrow,
  });

  final String title;
  final String? eyebrow;
  final List<Choice>? items;
  final ChoiceLook look;
  final ValueChanged<Choice> onOpen;

  @override
  Widget build(BuildContext context) {
    final gutter = context.gutter;
    final width = MediaQuery.sizeOf(context).width;
    final tileWidth = switch (look) {
      ChoiceLook.genre => (width * 0.6).clamp(200.0, 290.0),
      ChoiceLook.logo => (width * 0.4).clamp(140.0, 200.0),
      ChoiceLook.icon => (width * 0.2).clamp(76.0, 96.0),
    };
    final height = switch (look) {
      ChoiceLook.icon => tileWidth + 36,
      _ => tileWidth * 9 / 16,
    };
    final list = items;
    return RailFrame(
      head: NfSectionHead(title, eyebrow: eyebrow),
      height: height,
      list: ListView.separated(
        scrollDirection: Axis.horizontal,
        physics: list == null ? const NeverScrollableScrollPhysics() : null,
        padding: EdgeInsets.fromLTRB(gutter, 6, gutter, 0),
        itemCount: list?.length ?? 8,
        separatorBuilder: (_, _) => const SizedBox(width: 12),
        itemBuilder: (_, index) => SizedBox(
          width: tileWidth,
          child: list == null
              ? Align(
                  alignment: Alignment.topCenter,
                  child: AspectRatio(
                    aspectRatio: look == ChoiceLook.icon ? 1 : 16 / 9,
                    child: NfSkeleton(
                      radius: look == ChoiceLook.icon
                          ? tileWidth * 0.22
                          : NfRadii.m,
                    ),
                  ),
                )
              : RolloutItem(
                  index: index,
                  child: ChoiceTile(
                    choice: list[index],
                    look: look,
                    onTap: () => onOpen(list[index]),
                  ),
                ),
        ),
      ),
    );
  }
}

/// One way into Discover. A logo tile names its studio until (or unless)
/// the logo arrives; an icon tile names its service beneath.
class ChoiceTile extends StatelessWidget {
  const ChoiceTile({
    super.key,
    required this.choice,
    required this.look,
    required this.onTap,
  });

  final Choice choice;
  final ChoiceLook look;
  final VoidCallback onTap;

  @override
  Widget build(BuildContext context) {
    final url = choice.imageUrl;
    final absolute = url == null ? null : getIt<TokenStore>().absolute(url);
    final radius = look == ChoiceLook.icon
        ? BorderRadius.circular(22)
        : BorderRadius.circular(NfRadii.m);
    final plate = look == ChoiceLook.logo ? logoTile(choice.tone) : null;
    final name = Text(
      choice.name,
      maxLines: 2,
      textAlign: TextAlign.center,
      overflow: TextOverflow.ellipsis,
      style: nfText(14, weight: 650, color: plate?.ink ?? NfColors.text2),
    );
    Widget picture(BoxFit fit) => CachedNetworkImage(
      imageUrl: absolute!,
      cacheKey: imageCacheKey(absolute),
      errorListener: forgetOnError(imageCacheKey(absolute)),
      fit: fit,
      fadeInDuration: NfMotion.base,
      placeholder: (_, _) => const SizedBox.shrink(),
      errorWidget: (_, _, _) => look == ChoiceLook.logo
          ? Center(child: name)
          : const SizedBox.shrink(),
    );
    final face = switch (look) {
      ChoiceLook.genre => Stack(
        fit: StackFit.expand,
        children: [
          if (absolute != null) picture(BoxFit.cover),
          // Keeps the name readable on any backdrop without tinting it.
          const DecoratedBox(
            decoration: BoxDecoration(
              gradient: LinearGradient(
                begin: Alignment.bottomCenter,
                end: Alignment.topCenter,
                colors: [
                  Color(0xE007080B),
                  Color(0x3307080B),
                  Color(0x0007080B),
                ],
                stops: [0, 0.62, 1],
              ),
            ),
          ),
          Positioned(
            left: 14,
            right: 14,
            bottom: 11,
            child: Text(
              choice.name,
              maxLines: 1,
              overflow: TextOverflow.ellipsis,
              style: nfText(16, weight: 650),
            ),
          ),
        ],
      ),
      ChoiceLook.logo => Padding(
        padding: const EdgeInsets.symmetric(horizontal: 26, vertical: 18),
        child: absolute == null ? Center(child: name) : picture(BoxFit.contain),
      ),
      ChoiceLook.icon =>
        absolute == null
            ? Center(
                child: Text(
                  choice.name.characters.first,
                  style: nfText(24, weight: 700, color: NfColors.text3),
                ),
              )
            : picture(BoxFit.cover),
    };
    final tile = AspectRatio(
      aspectRatio: look == ChoiceLook.icon ? 1 : 16 / 9,
      // Ink, not a DecoratedBox, so hover and press ink shows over the
      // fill of a light or mid logo tile rather than under it.
      child: Ink(
        decoration: BoxDecoration(
          color: plate?.fill ?? NfColors.surface,
          borderRadius: radius,
          border: plate?.outlined ?? false
              ? Border.all(color: NfColors.line)
              : null,
        ),
        child: ClipRRect(borderRadius: radius, child: face),
      ),
    );
    return Semantics(
      button: true,
      label: choice.name,
      child: NfPressable(
        builder: (context, onPress) => Material(
          color: Colors.transparent,
          child: InkWell(
            onTap: onTap,
            onHighlightChanged: onPress,
            borderRadius: radius,
            hoverColor: plate == null || plate.outlined
                ? null
                : plate.ink.withValues(alpha: 0.07),
            highlightColor: plate == null || plate.outlined
                ? null
                : plate.ink.withValues(alpha: 0.12),
            child: look == ChoiceLook.icon
                ? Column(
                    children: [
                      tile,
                      const SizedBox(height: 8),
                      Text(
                        choice.name,
                        maxLines: 1,
                        overflow: TextOverflow.ellipsis,
                        style: nfText(12.5, weight: 550, color: NfColors.text2),
                      ),
                    ],
                  )
                : ExcludeSemantics(child: tile),
          ),
        ),
      ),
    );
  }
}
