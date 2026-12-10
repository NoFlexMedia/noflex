// SPDX-License-Identifier: AGPL-3.0-only
//
// The one quiet line crediting quoted text where it shows (DESIGN.md's
// Music): "From Wikipedia · CC BY-SA 4.0" under a biography or description,
// "Lyrics from LRCLIB" under lyrics found online. The source's name links its
// page and the license its terms, as the license asks.

import 'dart:async';

import 'package:material_ui/material_ui.dart';
import 'package:url_launcher/url_launcher.dart';

import '../di.dart';
import '../services/toast_service.dart';
import '../theme.dart';

/// Where quoted text is from, as the server's `TextSource` gives it.
class QuotedSource {
  const QuotedSource({
    required this.name,
    this.url,
    this.license,
    this.licenseUrl,
  });

  final String name;
  final String? url;
  final String? license;
  final String? licenseUrl;
}

class SourceCredit extends StatelessWidget {
  const SourceCredit({
    super.key,
    required this.source,
    this.lead = 'From',
    this.textAlign = TextAlign.start,
  });

  final QuotedSource source;

  /// What precedes the name: "From", or "Lyrics from".
  final String lead;
  final TextAlign textAlign;

  @override
  Widget build(BuildContext context) {
    final style = nfText(12, color: NfColors.text3, height: 1.35);
    final license = source.license;
    return Wrap(
      alignment: switch (textAlign) {
        TextAlign.center => WrapAlignment.center,
        TextAlign.end || TextAlign.right => WrapAlignment.end,
        _ => WrapAlignment.start,
      },
      crossAxisAlignment: WrapCrossAlignment.center,
      children: [
        Text('$lead ', style: style),
        _Link(text: source.name, url: source.url, style: style),
        if (license != null && license.isNotEmpty) ...[
          Text(' · ', style: style),
          _Link(text: license, url: source.licenseUrl, style: style),
        ],
      ],
    );
  }
}

/// A part of the line that opens its page in the browser, when it has one.
class _Link extends StatelessWidget {
  const _Link({required this.text, required this.url, required this.style});

  final String text;
  final String? url;
  final TextStyle style;

  Future<void> _open(Uri link) async {
    var opened = false;
    try {
      opened = await launchUrl(link, mode: LaunchMode.externalApplication);
    } on Exception {
      // Reported below, as for a refusal.
    }
    if (!opened) getIt<ToastService>().show('Couldn’t open ${link.host}');
  }

  @override
  Widget build(BuildContext context) {
    final link = Uri.tryParse(url ?? '');
    final label = Text(text, style: style);
    if (link == null || !link.isScheme('https') && !link.isScheme('http')) {
      return label;
    }
    return Semantics(
      link: true,
      child: InkWell(
        borderRadius: BorderRadius.circular(NfRadii.xs),
        onTap: () => unawaited(_open(link)),
        child: Text(
          text,
          style: style.copyWith(
            decoration: TextDecoration.underline,
            decorationColor: NfColors.text3.withValues(alpha: 0.5),
          ),
        ),
      ),
    );
  }
}
