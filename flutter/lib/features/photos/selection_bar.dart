// SPDX-License-Identifier: AGPL-3.0-only
//
// What can be done to the photos picked, over the top of the page, as the
// web's `ActionBar.svelte`. On a phone the first few show and the rest wait
// behind More.

import 'dart:async';

import 'package:material_ui/material_ui.dart';
import 'package:phosphor_icons/phosphor_icons.dart';

import '../../layout/window.dart';
import '../../theme.dart';
import '../../widgets/nf_button.dart';
import '../../widgets/nf_overlays.dart';

/// One thing to do to photos: on the selection bar, or in the viewer.
class PhotoAction {
  const PhotoAction({
    required this.key,
    required this.label,
    required this.icon,
    required this.run,
    this.danger = false,
    this.lit = false,
  });

  final String key;
  final String label;
  final IconData icon;
  final Future<void> Function() run;
  final bool danger;

  /// On already, as a favorite's heart is.
  final bool lit;
}

/// How many actions show before More, by width.
int _shown(WindowClass size) => switch (size) {
  WindowClass.compact => 3,
  WindowClass.medium => 6,
  _ => 12,
};

Future<void> runFromMenu(String title, List<PhotoAction> actions) async {
  final chosen = await pickOption<PhotoAction>(
    title: title,
    options: [
      for (final action in actions)
        NfOption(
          action,
          action.label,
          leading: Icon(
            action.icon,
            size: 20,
            color: action.danger ? NfColors.danger : NfColors.text2,
          ),
        ),
    ],
  );
  if (chosen != null) await chosen.run();
}

class SelectionBar extends StatelessWidget {
  const SelectionBar({
    super.key,
    required this.count,
    required this.actions,
    required this.onClear,
    this.busy = false,
  });

  final int count;
  final List<PhotoAction> actions;
  final VoidCallback onClear;
  final bool busy;

  @override
  Widget build(BuildContext context) {
    final limit = _shown(context.windowClass);
    final shown = actions.length > limit + 1
        ? actions.take(limit).toList()
        : actions;
    final rest = actions.skip(shown.length).toList();
    return Material(
      color: NfColors.bgRaised,
      child: SafeArea(
        bottom: false,
        child: Container(
          height: 60,
          padding: EdgeInsets.symmetric(horizontal: context.gutter - 8),
          decoration: const BoxDecoration(
            border: Border(bottom: BorderSide(color: NfColors.line)),
          ),
          child: Row(
            children: [
              NfIconButton(
                icon: PhosphorIconsRegular.x,
                label: 'Clear the selection',
                onPressed: onClear,
              ),
              const SizedBox(width: 4),
              Expanded(
                child: Text(
                  '$count selected',
                  style: nfText(15, weight: 650),
                  maxLines: 1,
                  overflow: TextOverflow.ellipsis,
                ),
              ),
              if (busy)
                const Padding(
                  padding: EdgeInsets.symmetric(horizontal: 8),
                  child: SizedBox(
                    width: 18,
                    height: 18,
                    child: CircularProgressIndicator(strokeWidth: 2),
                  ),
                ),
              for (final action in shown)
                NfIconButton(
                  icon: action.icon,
                  label: action.label,
                  color: action.danger ? NfColors.danger : NfColors.text,
                  onPressed: busy ? null : () => unawaited(action.run()),
                ),
              if (rest.isNotEmpty)
                NfIconButton(
                  icon: PhosphorIconsRegular.dotsThreeVertical,
                  label: 'More',
                  onPressed: busy
                      ? null
                      : () => unawaited(runFromMenu('$count selected', rest)),
                ),
            ],
          ),
        ),
      ),
    );
  }
}
