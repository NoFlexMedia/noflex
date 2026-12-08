// SPDX-License-Identifier: AGPL-3.0-only
//
// What the reader asks of each format (EPUB, PDF, comic archives): turn
// pages, jump, search, and say where it is. Places are what the web reader keeps too:
// an EPUB CFI, or `page:N` for a PDF or comic, so a book opens where it was
// left on any device.

import 'dart:async';
import 'dart:convert';
import 'dart:io';
import 'dart:math' as math;

import 'package:flutter/widgets.dart';
import 'package:shared_preferences/shared_preferences.dart';
import 'package:signals_flutter/signals_flutter.dart';

import '../../../theme.dart';

enum ReaderTheme { dark, sepia, light }

enum ReaderFont { sans, serif }

/// The reader's paper and ink, the one place the app is light: a book's own
/// colours, picked by the reader. Ported from the web's `--paper-*` tokens.
abstract final class Paper {
  static const dark = Color(0xFF111214);
  static const darkInk = Color(0xFFD8D9D3);
  static const darkLink = Color(0xFF9FC7FF);
  static const sepia = Color(0xFFF3E9D2);
  static const sepiaInk = Color(0xFF4B3A2A);
  static const sepiaLink = Color(0xFF8A4B14);
  static const light = Color(0xFFFBFAF6);
  static const lightInk = Color(0xFF1D1E20);
  static const lightLink = Color(0xFF1F5FBF);

  /// A search's match, over any paper.
  static const mark = Color(0x61FFD600);

  static Color of(ReaderTheme theme) => switch (theme) {
    ReaderTheme.dark => dark,
    ReaderTheme.sepia => sepia,
    ReaderTheme.light => light,
  };

  static Color inkOf(ReaderTheme theme) => switch (theme) {
    ReaderTheme.dark => darkInk,
    ReaderTheme.sepia => sepiaInk,
    ReaderTheme.light => lightInk,
  };

  static Color linkOf(ReaderTheme theme) => switch (theme) {
    ReaderTheme.dark => darkLink,
    ReaderTheme.sepia => sepiaLink,
    ReaderTheme.light => lightLink,
  };
}

@immutable
class ReaderSettings {
  const ReaderSettings({
    this.theme = ReaderTheme.dark,
    this.scale = 1,
    this.lineHeight = 1.6,
    this.margin = 1,
    this.font = ReaderFont.serif,
    this.spread = true,
  });

  factory ReaderSettings.fromJson(Map<String, dynamic> json) => ReaderSettings(
    theme: ReaderTheme.values.asNameMap()[json['theme']] ?? ReaderTheme.dark,
    scale: (json['scale'] as num?)?.toDouble() ?? 1,
    lineHeight: (json['lineHeight'] as num?)?.toDouble() ?? 1.6,
    margin: (json['margin'] as num?)?.toDouble() ?? 1,
    font: ReaderFont.values.asNameMap()[json['font']] ?? ReaderFont.serif,
    spread: json['spread'] as bool? ?? true,
  );

  final ReaderTheme theme;

  /// Text size, or a page's zoom, as a share of the default: 1 is 100%.
  final double scale;
  final double lineHeight;

  /// Space around the text, from 0 (narrow) to 2 (wide).
  final double margin;
  final ReaderFont font;

  /// Two pages side by side where the window is wide enough ([spreadFits]).
  final bool spread;

  ReaderSettings copyWith({
    ReaderTheme? theme,
    double? scale,
    double? lineHeight,
    double? margin,
    ReaderFont? font,
    bool? spread,
  }) => ReaderSettings(
    theme: theme ?? this.theme,
    scale: scale ?? this.scale,
    lineHeight: lineHeight ?? this.lineHeight,
    margin: margin ?? this.margin,
    font: font ?? this.font,
    spread: spread ?? this.spread,
  );

  /// What changes where the words fall on a page; the theme doesn't.
  bool laysOutLike(ReaderSettings other) =>
      scale == other.scale &&
      lineHeight == other.lineHeight &&
      margin == other.margin &&
      font == other.font &&
      spread == other.spread;

  /// Whether a window of [size] shows two pages, as the web's reader decides:
  /// a phone never does. Text needs only a landscape window; a fixed page
  /// half the width of one barely wider than tall would be too small.
  bool spreadFits(Size size, {required bool reflows}) =>
      spread &&
      size.width >= 900 &&
      (reflows ? size.height < size.width : size.width > size.height * 1.2);

  Map<String, dynamic> toJson() => {
    'theme': theme.name,
    'scale': scale,
    'lineHeight': lineHeight,
    'margin': margin,
    'font': font.name,
    'spread': spread,
  };

  Color get paper => Paper.of(theme);
  Color get ink => Paper.inkOf(theme);
  Color get link => Paper.linkOf(theme);

  /// Inter for sans; each platform's own book face for serif. Flutter
  /// doesn't resolve the generic `serif` everywhere, so each is named.
  String? get fontFamily => font == ReaderFont.sans
      ? 'Inter'
      : Platform.isAndroid
      ? 'serif'
      : Platform.isLinux
      ? 'DejaVu Serif'
      : 'Georgia';
  List<String> get fontFallback => font == ReaderFont.sans
      ? const []
      : const ['Noto Serif', 'Liberation Serif', 'Times New Roman', 'serif'];
}

/// The reader's settings, kept per device as on the web.
class ReaderPrefs {
  static const _key = 'noflex.reader';
  static final settings = signal(const ReaderSettings());
  static var _loaded = false;

  static Future<void> load() async {
    if (_loaded) return;
    _loaded = true;
    try {
      final prefs = await SharedPreferences.getInstance();
      final raw = prefs.getString(_key);
      if (raw != null) {
        settings.value = ReaderSettings.fromJson(
          (jsonDecode(raw) as Map).cast<String, dynamic>(),
        );
      }
    } on Exception {
      // The defaults it is.
    }
  }

  static void set(ReaderSettings next) {
    settings.value = next;
    unawaited(() async {
      try {
        final prefs = await SharedPreferences.getInstance();
        await prefs.setString(_key, jsonEncode(next.toJson()));
      } on Exception {
        // Kept for this session.
      }
    }());
  }
}

class TocItem {
  const TocItem(this.label, this.target, this.depth);
  final String label;

  /// What [BookView.goTo] takes.
  final String target;
  final int depth;
}

@immutable
class ReaderLocation {
  const ReaderLocation({
    required this.locator,
    required this.fraction,
    this.section = '',
    this.detail = '',
    this.atStart = false,
    this.atEnd = false,
  });

  /// What the server keeps: an EPUB CFI, or `page:N` for a PDF or comic.
  final String locator;

  /// How far through the book, 0 to 1; exactly 1 on the last page.
  final double fraction;

  /// The chapter or section showing, where the book names one.
  final String section;

  /// "Page 12 of 300", or how many pages are left in the chapter.
  final String detail;
  final bool atStart;
  final bool atEnd;
}

/// A match of a search in the book, with the words around it.
@immutable
class SearchHit {
  const SearchHit({
    required this.target,
    required this.section,
    required this.before,
    required this.match,
    required this.after,
  });

  /// What [BookView.goTo] takes to show it, marked.
  final String target;

  /// The chapter or page it's in.
  final String section;
  final String before;
  final String match;
  final String after;
}

/// "chapter 3" from "  chapter\n 3 ".
String squash(String text) => text.replaceAll(RegExp(r'\s+'), ' ').trim();

/// [hit] in [text], with up to [size] characters either side cut at a word,
/// as the web's reader shows it.
SearchHit excerpt(
  String text,
  int at,
  int length, {
  required String target,
  required String section,
  int size = 48,
}) {
  var before = text.substring(math.max(0, at - size), at);
  var after = text.substring(
    math.min(text.length, at + length),
    math.min(text.length, at + length + size),
  );
  if (at - size > 0) before = '…${before.replaceFirst(RegExp(r'^\S*\s'), '')}';
  if (at + length + size < text.length) {
    after = '${after.replaceFirst(RegExp(r'\s\S*$'), '')}…';
  }
  return SearchHit(
    target: target,
    section: section,
    before: squash(before) + (RegExp(r'\s$').hasMatch(before) ? ' ' : ''),
    match: text.substring(at, at + length),
    after: (RegExp(r'^\s').hasMatch(after) ? ' ' : '') + squash(after),
  );
}

/// Where [needle] (already lower case) is in [text], ignoring case; offsets
/// count in [text] itself.
Iterable<int> matchesIn(String text, String needle) sync* {
  var haystack = text.toLowerCase();
  // Lower-casing a few letters changes their length, which would shift every
  // offset after them: such a text is matched as written.
  if (haystack.length != text.length) haystack = text;
  var at = haystack.indexOf(needle);
  while (at >= 0) {
    yield at;
    at = haystack.indexOf(needle, at + needle.length);
  }
}

/// One open book in one format.
abstract class BookView {
  /// Null until the book has said where it is.
  ReadonlySignal<ReaderLocation?> get location;
  ReadonlySignal<List<TocItem>> get toc;

  /// Draws into [size] with [settings], at [locator], else [fraction], else
  /// the start.
  Future<void> start(
    Size size,
    ReaderSettings settings, {
    String? locator,
    double? fraction,
  });

  /// The page [delta] away from the current one (-1, 0 or 1), or null when
  /// there's none that way.
  Widget? page(BuildContext context, int delta);
  bool canTurn(int delta);

  /// Makes the page [delta] away the current one.
  Future<void> turn(int delta);

  /// A table of contents entry's, a page's or a search hit's target; a hit
  /// is marked on its page until [clearSearch].
  Future<void> goTo(String target);
  Future<void> goToFraction(double fraction);

  /// Lays out again for a new size or new settings, keeping the place.
  Future<void> relayout(Size size, ReaderSettings settings);

  /// Bumps whenever [page] would draw something else.
  ReadonlySignal<int> get revision;

  /// Whether the text-only settings (size, spacing, font) mean anything.
  bool get reflows;

  /// Whether [search] finds anything in this format.
  bool get searchable;

  /// Every match of [query], in the book's order. Cancelling the
  /// subscription stops the search.
  Stream<SearchHit> search(String query);

  /// Takes a search's mark off the page.
  void clearSearch();
  void dispose();
}

/// A fixed page is zoomed in, so a drag pans it instead of turning it.
final pageZoomed = signal(false);

String pageLocator(int page) => 'page:$page';

int? parsePage(String? locator) {
  final match = RegExp(r'^page:(\d+)$').firstMatch(locator ?? '');
  return match == null ? null : int.parse(match.group(1)!);
}

/// Natural order for file names: page2 before page10.
int naturally(String a, String b) {
  final pattern = RegExp(r'(\d+)|(\D+)');
  final left = pattern.allMatches(a.toLowerCase()).toList();
  final right = pattern.allMatches(b.toLowerCase()).toList();
  for (var i = 0; i < left.length && i < right.length; i++) {
    final x = left[i];
    final y = right[i];
    final int order;
    if (x.group(1) != null && y.group(1) != null) {
      order = BigInt.parse(x.group(1)!).compareTo(BigInt.parse(y.group(1)!));
    } else {
      order = x.group(0)!.compareTo(y.group(0)!);
    }
    if (order != 0) return order;
  }
  return left.length.compareTo(right.length);
}

/// The quiet line a page carries at its top or foot.
TextStyle pageMarginText(ReaderSettings settings) => nfText(
  11.5,
  color: settings.ink.withValues(alpha: 0.5),
  letterSpacing: 0.2,
);
