// SPDX-License-Identifier: AGPL-3.0-only

import 'package:material_ui/material_ui.dart';
import 'package:flutter/services.dart';

import '../theme.dart';
import 'voice_input.dart';

class NfField extends StatelessWidget {
  const NfField({
    super.key,
    required this.controller,
    this.label,
    this.labelTrailing,
    this.hint,
    this.obscure = false,
    this.keyboardType,
    this.textCapitalization = TextCapitalization.none,
    this.textInputAction,
    this.onSubmitted,
    this.onChanged,
    this.autofillHints,
    this.autofocus = false,
    this.focusNode,
    this.prefixIcon,
    this.suffix,
    this.autocorrect = true,
    this.maxLines = 1,
    this.inputFormatters,
    this.voice = false,
  });

  final TextEditingController controller;
  final String? label;

  /// Sits at the end of the label's row, for a control about the field.
  final Widget? labelTrailing;
  final String? hint;
  final bool obscure;
  final TextInputType? keyboardType;
  final TextCapitalization textCapitalization;
  final TextInputAction? textInputAction;
  final ValueChanged<String>? onSubmitted;
  final ValueChanged<String>? onChanged;
  final Iterable<String>? autofillHints;
  final bool autofocus;
  final FocusNode? focusNode;
  final Widget? prefixIcon;
  final Widget? suffix;
  final bool autocorrect;
  final int maxLines;
  final List<TextInputFormatter>? inputFormatters;

  /// A microphone at the end that fills the field by voice, where the
  /// platform can (DESIGN.md, Voice input): for free text, never a
  /// password or a number.
  final bool voice;

  @override
  Widget build(BuildContext context) {
    OutlineInputBorder border(Color color) => OutlineInputBorder(
      borderRadius: BorderRadius.circular(NfRadii.m),
      borderSide: BorderSide(color: color),
    );
    return Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      mainAxisSize: MainAxisSize.min,
      children: [
        if (label != null) ...[
          if (labelTrailing == null)
            Text(label!, style: nfText(13, weight: 600, color: NfColors.text2))
          else
            SizedBox(
              height: 28,
              child: Row(
                children: [
                  Expanded(
                    child: Text(
                      label!,
                      style: nfText(13, weight: 600, color: NfColors.text2),
                    ),
                  ),
                  labelTrailing!,
                ],
              ),
            ),
          SizedBox(height: labelTrailing == null ? 6 : 4),
        ],
        TextField(
          controller: controller,
          obscureText: obscure,
          keyboardType: keyboardType,
          textCapitalization: textCapitalization,
          textInputAction: textInputAction,
          onSubmitted: onSubmitted,
          onChanged: onChanged,
          autofillHints: autofillHints,
          autofocus: autofocus,
          focusNode: focusNode,
          autocorrect: autocorrect,
          enableSuggestions: autocorrect,
          maxLines: maxLines,
          inputFormatters: inputFormatters,
          style: NfType.body,
          decoration: InputDecoration(
            hintText: hint,
            hintStyle: nfText(15, color: NfColors.text3),
            isDense: true,
            filled: true,
            fillColor: NfColors.surface,
            prefixIcon: prefixIcon,
            suffixIcon: voice && VoiceInputButton.engine.supported
                ? Row(
                    mainAxisSize: MainAxisSize.min,
                    children: [
                      ?suffix,
                      VoiceInputButton(
                        controller: controller,
                        onChanged: onChanged,
                      ),
                      const SizedBox(width: 4),
                    ],
                  )
                : suffix,
            contentPadding: const EdgeInsets.symmetric(
              horizontal: 14,
              vertical: 13,
            ),
            enabledBorder: border(NfColors.lineStrong),
            focusedBorder: border(NfColors.focus),
          ),
        ),
      ],
    );
  }
}
