// SPDX-License-Identifier: AGPL-3.0-only

import 'package:material_ui/material_ui.dart';

import '../../theme.dart';
import '../../widgets/nf_chip.dart';
import '../../widgets/nf_state.dart';

/// A titled block of settings, the web's `.panel` with its `.panel-head`.
class AccountPanel extends StatelessWidget {
  const AccountPanel({
    super.key,
    required this.icon,
    required this.title,
    required this.child,
    this.mark,
    this.detail,
    this.trailing,
    this.trailingFits = false,
    this.bare = false,
  });

  final IconData icon;

  /// Takes the icon's place: a logo that needs more room than a square.
  final Widget? mark;
  final String title;
  final String? detail;
  final Widget? trailing;

  /// [trailing] is small enough to stay beside the title on a phone: an icon
  /// button or a figure. A labelled button or a pill goes under the title
  /// there instead, as on the web, or it squeezes the title into a sliver.
  final bool trailingFits;
  final Widget child;

  /// Without its frame, inside something framed already (a setup guide's
  /// fold), so it isn't a card inside a card.
  final bool bare;

  @override
  Widget build(BuildContext context) => bare
      ? LayoutBuilder(builder: _build)
      : NfPanel(
          padding: const EdgeInsets.all(18),
          child: LayoutBuilder(builder: _build),
        );

  Widget _build(BuildContext context, BoxConstraints constraints) {
    final narrow = constraints.maxWidth <= 480;
    final below = !trailingFits && narrow;
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        Row(
          // A heading that wraps there keeps its glyph beside the title.
          crossAxisAlignment: narrow && detail != null
              ? CrossAxisAlignment.start
              : CrossAxisAlignment.center,
          children: [
            if (mark case final mark?)
              Container(
                height: 38,
                padding: const EdgeInsets.symmetric(horizontal: 9),
                alignment: Alignment.center,
                decoration: BoxDecoration(
                  color: NfColors.surface2,
                  borderRadius: BorderRadius.circular(11),
                ),
                child: mark,
              )
            else
              AccountGlyph(icon: icon),
            const SizedBox(width: 12),
            Expanded(
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.start,
                children: [
                  Text(title, style: nfText(15.5, weight: 650)),
                  if (detail != null) ...[
                    const SizedBox(height: 2),
                    Text(detail!, style: NfType.caption),
                  ],
                  if (below && trailing != null) ...[
                    const SizedBox(height: 8),
                    trailing!,
                  ],
                ],
              ),
            ),
            if (!below && trailing != null) ...[
              const SizedBox(width: 8),
              trailing!,
            ],
          ],
        ),
        const SizedBox(height: 16),
        child,
      ],
    );
  }
}

class AccountGlyph extends StatelessWidget {
  const AccountGlyph({
    super.key,
    required this.icon,
    this.highlighted = false,
    this.color = NfColors.text2,
    this.background = NfColors.surface2,
  });

  final IconData icon;
  final bool highlighted;
  final Color color;
  final Color background;

  @override
  Widget build(BuildContext context) => Container(
    width: 38,
    height: 38,
    decoration: BoxDecoration(
      color: highlighted ? NfColors.accentSoft : background,
      borderRadius: BorderRadius.circular(NfRadii.m),
    ),
    child: Icon(icon, size: 18, color: highlighted ? NfColors.accent : color),
  );
}

/// One thing in a panel's list: a device, a session, a server.
class AccountRow extends StatelessWidget {
  const AccountRow({
    super.key,
    required this.title,
    this.icon,
    this.isCurrent = false,
    this.currentLabel,
    this.detail,
    this.trailing,
  });

  final String title;
  final IconData? icon;
  final bool isCurrent;
  final String? currentLabel;
  final String? detail;
  final Widget? trailing;

  @override
  Widget build(BuildContext context) => Padding(
    padding: const EdgeInsets.symmetric(vertical: 8),
    child: Row(
      children: [
        if (icon != null) ...[
          AccountGlyph(icon: icon!, highlighted: isCurrent),
          const SizedBox(width: 12),
        ],
        Expanded(
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              Wrap(
                spacing: 8,
                runSpacing: 4,
                crossAxisAlignment: WrapCrossAlignment.center,
                children: [
                  Text(title, style: nfText(14.5, weight: 600)),
                  if (isCurrent && currentLabel != null)
                    NfChip(currentLabel!, tone: ChipTone.progress),
                ],
              ),
              if (detail != null) ...[
                const SizedBox(height: 2),
                Text(detail!, style: NfType.caption),
              ],
            ],
          ),
        ),
        if (trailing != null) ...[const SizedBox(width: 8), trailing!],
      ],
    ),
  );
}

/// A setting that's on or off, with its explanation.
class AccountToggle extends StatelessWidget {
  const AccountToggle({
    super.key,
    required this.title,
    required this.value,
    required this.onChanged,
    this.detail,
  });

  final String title;
  final String? detail;
  final bool value;
  final ValueChanged<bool>? onChanged;

  @override
  Widget build(BuildContext context) => Padding(
    padding: const EdgeInsets.symmetric(vertical: 4),
    child: Row(
      children: [
        Expanded(
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              Text(title, style: nfText(14.5, weight: 550)),
              if (detail != null) ...[
                const SizedBox(height: 2),
                Text(detail!, style: NfType.caption),
              ],
            ],
          ),
        ),
        const SizedBox(width: 12),
        Switch(value: value, onChanged: onChanged),
      ],
    ),
  );
}

/// Panels stacked to a readable width, however wide the window is.
class AccountColumn extends StatelessWidget {
  const AccountColumn({super.key, required this.children});
  final List<Widget> children;

  @override
  Widget build(BuildContext context) => Align(
    alignment: Alignment.topLeft,
    child: ConstrainedBox(
      constraints: const BoxConstraints(maxWidth: accountMaxWidth),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          for (final (index, child) in children.indexed) ...[
            if (index > 0) const SizedBox(height: 14),
            child,
          ],
        ],
      ),
    ),
  );
}

const accountMaxWidth = 680.0;
