// SPDX-License-Identifier: AGPL-3.0-only

import 'package:material_ui/material_ui.dart';

import '../theme.dart';
import 'nf_press.dart';

enum NfButtonStyle { primary, light, glass, ghost, danger, surface }

enum NfButtonSize { small, medium, large }

class NfButton extends StatelessWidget {
  const NfButton({
    super.key,
    required this.label,
    this.onPressed,
    this.icon,
    this.trailing,
    this.style = NfButtonStyle.surface,
    this.size = NfButtonSize.medium,
    this.busy = false,
    this.expand = false,
    this.semanticLabel,
  });

  final String label;
  final VoidCallback? onPressed;
  final Widget? icon;

  /// After the label: an arrow saying where it goes. Hidden while [busy].
  final Widget? trailing;
  final NfButtonStyle style;
  final NfButtonSize size;
  final bool busy;
  final bool expand;
  final String? semanticLabel;

  @override
  Widget build(BuildContext context) {
    final (background, foreground, border) = switch (style) {
      NfButtonStyle.primary => (NfColors.accent, NfColors.accentInk, null),
      NfButtonStyle.light => (NfColors.text, const Color(0xFF0B0C0F), null),
      NfButtonStyle.glass => (
        const Color(0x24FFFFFF),
        NfColors.text,
        NfColors.lineStrong,
      ),
      NfButtonStyle.ghost => (
        Colors.transparent,
        NfColors.text2,
        NfColors.lineStrong,
      ),
      NfButtonStyle.danger => (NfColors.dangerSoft, NfColors.danger, null),
      NfButtonStyle.surface => (NfColors.surface2, NfColors.text, null),
    };
    final (height, padding, fontSize) = switch (size) {
      NfButtonSize.small => (34.0, 12.0, 13.0),
      NfButtonSize.medium => (42.0, 16.0, 14.0),
      NfButtonSize.large => (50.0, 22.0, 15.0),
    };
    final enabled = onPressed != null && !busy;
    final content = Row(
      mainAxisSize: expand ? MainAxisSize.max : MainAxisSize.min,
      mainAxisAlignment: MainAxisAlignment.center,
      children: [
        if (busy)
          SizedBox.square(
            dimension: fontSize + 2,
            child: CircularProgressIndicator(strokeWidth: 2, color: foreground),
          )
        else if (icon != null)
          IconTheme.merge(
            data: IconThemeData(color: foreground, size: fontSize + 4),
            child: icon!,
          ),
        if (busy || icon != null) const SizedBox(width: 8),
        Flexible(
          child: Text(
            label,
            maxLines: 1,
            overflow: TextOverflow.ellipsis,
            style: nfText(
              fontSize,
              weight: 600,
              color: foreground,
              letterSpacing: -0.1,
            ),
          ),
        ),
        if (trailing != null && !busy) ...[
          const SizedBox(width: 8),
          IconTheme.merge(
            data: IconThemeData(color: foreground, size: fontSize + 4),
            child: trailing!,
          ),
        ],
      ],
    );
    return Semantics(
      button: true,
      enabled: enabled,
      label: semanticLabel ?? label,
      excludeSemantics: true,
      child: NfPressable(
        builder: (context, onPress) => Opacity(
          opacity: enabled || busy ? 1 : 0.45,
          child: Material(
            color: background,
            shape: StadiumBorder(
              side: border == null
                  ? BorderSide.none
                  : BorderSide(color: border),
            ),
            clipBehavior: Clip.antiAlias,
            child: InkWell(
              onTap: enabled ? onPressed : null,
              onHighlightChanged: onPress,
              child: Container(
                height: height,
                padding: EdgeInsets.symmetric(horizontal: padding),
                child: content,
              ),
            ),
          ),
        ),
      ),
    );
  }
}

class NfIconButton extends StatelessWidget {
  const NfIconButton({
    super.key,
    this.icon,
    this.glyph,
    required this.label,
    this.onPressed,
    this.size = 44,
    this.iconSize = 20,
    this.color = NfColors.text,
    this.background = Colors.transparent,
    this.border,
    this.showTooltip = true,
  });

  /// A translucent button over artwork.
  const NfIconButton.glass({
    super.key,
    required IconData this.icon,
    required this.label,
    this.onPressed,
    this.size = 50,
    this.iconSize = 20,
    this.color = NfColors.text,
    this.showTooltip = true,
  }) : glyph = null,
       background = const Color(0x24FFFFFF),
       border = NfColors.lineStrong;

  final IconData? icon;

  /// Drawn in place of [icon], for a picture an icon can't carry.
  final Widget? glyph;
  final String label;
  final VoidCallback? onPressed;
  final double size;
  final double iconSize;
  final Color color;
  final Color background;
  final Color? border;
  final bool showTooltip;

  @override
  Widget build(BuildContext context) {
    final button = Semantics(
      button: true,
      label: label,
      enabled: onPressed != null,
      excludeSemantics: true,
      child: NfPressable(
        scale: NfMotion.pressScaleSmall,
        builder: (context, onPress) => Opacity(
          opacity: onPressed == null ? 0.4 : 1,
          child: Material(
            color: background,
            shape: CircleBorder(
              side: border == null
                  ? BorderSide.none
                  : BorderSide(color: border!),
            ),
            clipBehavior: Clip.antiAlias,
            child: InkWell(
              onTap: onPressed,
              onHighlightChanged: onPress,
              child: SizedBox.square(
                dimension: size,
                child: Center(
                  child: glyph ?? Icon(icon, size: iconSize, color: color),
                ),
              ),
            ),
          ),
        ),
      ),
    );
    return showTooltip ? Tooltip(message: label, child: button) : button;
  }
}
