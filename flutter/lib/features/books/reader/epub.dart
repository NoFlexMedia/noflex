// SPDX-License-Identifier: AGPL-3.0-only
//
// An EPUB, unzipped and read into runs of styled text the reader lays out
// itself, a screen a page. A book's chapters become blocks (paragraphs,
// headings, list items, images) that remember which element and text node
// each character came from, so a page's start is an EPUB CFI down to the
// character, the same place the web reader writes and finds.

import 'dart:convert';
import 'dart:typed_data';
import 'dart:ui' as ui;

import 'package:archive/archive.dart';
import 'package:path/path.dart' as p;
import 'package:xml/xml.dart';
import 'package:xml/xml_events.dart';

// ---- the package ---------------------------------------------------------------

class EpubSection {
  const EpubSection({
    required this.index,
    required this.id,
    required this.href,
    required this.size,
  });

  final int index;

  /// The spine item's idref, as a CFI's spine step names it.
  final String id;

  /// Within the archive.
  final String href;

  /// Its bytes, uncompressed, for how far through the book a place is.
  final int size;
}

class EpubTocEntry {
  const EpubTocEntry(this.label, this.section, this.fragment, this.depth);
  final String label;
  final int section;
  final String? fragment;
  final int depth;
}

class EpubPackage {
  EpubPackage._(this._files, this.title, this.sections, this.toc);

  /// Reads the package document and its table of contents. Throws a
  /// [FormatException] for anything that isn't an EPUB.
  factory EpubPackage.open(Archive archive) {
    final files = {for (final file in archive.files) file.name: file};
    String read(String name) {
      final file = files[name];
      if (file == null) throw FormatException('$name is missing');
      return utf8.decode(file.content, allowMalformed: true);
    }

    final container = parseLenient(read('META-INF/container.xml'));
    final rootfile = container.descendantElements
        .where((e) => e.localName == 'rootfile')
        .map((e) => attr(e, 'full-path'))
        .nonNulls
        .firstOrNull;
    if (rootfile == null) throw const FormatException('No package document');
    final opf = parseLenient(read(rootfile));
    final base = p.posix.dirname(rootfile);
    String resolve(String href) => _resolve(base, href);

    final manifest = <String, ({String href, String type, String props})>{};
    for (final item in opf.descendantElements.where(
      (e) => e.localName == 'item',
    )) {
      final id = attr(item, 'id');
      final href = attr(item, 'href');
      if (id == null || href == null) continue;
      manifest[id] = (
        href: resolve(href),
        type: attr(item, 'media-type') ?? '',
        props: attr(item, 'properties') ?? '',
      );
    }
    final spineElement = opf.descendantElements
        .where((e) => e.localName == 'spine')
        .firstOrNull;
    final sections = <EpubSection>[];
    for (final ref
        in spineElement?.childElements.where((e) => e.localName == 'itemref') ??
            const <XmlElement>[]) {
      final id = attr(ref, 'idref');
      final item = manifest[id];
      if (id == null || item == null || !files.containsKey(item.href)) {
        continue;
      }
      sections.add(
        EpubSection(
          index: sections.length,
          id: id,
          href: item.href,
          size: files[item.href]!.size,
        ),
      );
    }
    if (sections.isEmpty) throw const FormatException('Nothing to read');
    final title =
        opf.descendantElements
            .where((e) => e.localName == 'title')
            .map((e) => e.innerText.trim())
            .where((text) => text.isNotEmpty)
            .firstOrNull ??
        '';

    int? sectionOf(String href) {
      for (final section in sections) {
        if (section.href == href) return section.index;
      }
      return null;
    }

    final toc = <EpubTocEntry>[];
    void add(String label, String target, int depth, String base) {
      final hash = target.indexOf('#');
      final path = _resolve(
        base,
        hash < 0 ? target : target.substring(0, hash),
      );
      final section = sectionOf(path);
      final clean = label.replaceAll(RegExp(r'\s+'), ' ').trim();
      if (section == null || clean.isEmpty) return;
      toc.add(
        EpubTocEntry(
          clean,
          section,
          hash < 0 ? null : Uri.decodeComponent(target.substring(hash + 1)),
          depth,
        ),
      );
    }

    // EPUB 3's navigation document, else EPUB 2's NCX.
    final nav = manifest.values
        .where((item) => item.props.split(' ').contains('nav'))
        .firstOrNull;
    if (nav != null && files.containsKey(nav.href)) {
      final doc = parseLenient(read(nav.href));
      final tocNav =
          doc.descendantElements
              .where((e) => e.localName == 'nav' && attr(e, 'type') == 'toc')
              .firstOrNull ??
          doc.descendantElements.where((e) => e.localName == 'nav').firstOrNull;
      void walk(XmlElement list, int depth) {
        for (final li in list.childElements.where((e) => e.localName == 'li')) {
          final link = li.childElements
              .where((e) => e.localName == 'a' || e.localName == 'span')
              .firstOrNull;
          final href = link == null ? null : attr(link, 'href');
          if (link != null && href != null) {
            add(link.innerText, href, depth, p.posix.dirname(nav.href));
          }
          for (final nested in li.childElements.where(
            (e) => e.localName == 'ol' || e.localName == 'ul',
          )) {
            walk(nested, depth + 1);
          }
        }
      }

      final list = tocNav?.childElements
          .where((e) => e.localName == 'ol' || e.localName == 'ul')
          .firstOrNull;
      if (list != null) walk(list, 0);
    }
    if (toc.isEmpty) {
      final ncxId = spineElement == null ? null : attr(spineElement, 'toc');
      final ncx =
          manifest[ncxId] ??
          manifest.values
              .where((item) => item.type == 'application/x-dtbncx+xml')
              .firstOrNull;
      if (ncx != null && files.containsKey(ncx.href)) {
        final doc = parseLenient(read(ncx.href));
        void walk(XmlElement parent, int depth) {
          for (final point in parent.childElements.where(
            (e) => e.localName == 'navPoint',
          )) {
            final label = point.descendantElements
                .where((e) => e.localName == 'text')
                .firstOrNull
                ?.innerText;
            final src = point.childElements
                .where((e) => e.localName == 'content')
                .map((e) => attr(e, 'src'))
                .nonNulls
                .firstOrNull;
            if (label != null && src != null) {
              add(label, src, depth, p.posix.dirname(ncx.href));
            }
            walk(point, depth + 1);
          }
        }

        final map = doc.descendantElements
            .where((e) => e.localName == 'navMap')
            .firstOrNull;
        if (map != null) walk(map, 0);
      }
    }
    return EpubPackage._(files, title, sections, toc);
  }

  final Map<String, ArchiveFile> _files;
  final String title;
  final List<EpubSection> sections;
  final List<EpubTocEntry> toc;

  late final int totalSize = sections.fold(0, (sum, s) => sum + s.size);

  /// Bytes before each section, for fractions.
  late final List<int> sizeBefore = () {
    var sum = 0;
    return [
      for (final section in sections)
        () {
          final before = sum;
          sum += section.size;
          return before;
        }(),
    ];
  }();

  Uint8List? bytesOf(String path) => _files[path]?.content;

  String? textOf(String path) {
    final bytes = bytesOf(path);
    return bytes == null ? null : utf8.decode(bytes, allowMalformed: true);
  }

  /// [section]'s blocks, with its images measured.
  Future<EpubChapter> chapter(int section) async {
    final entry = sections[section];
    final text = textOf(entry.href) ?? '';
    final doc = parseLenient(text);
    final css = StyleSheet();
    for (final link in doc.descendantElements.where(
      (e) =>
          e.localName == 'link' &&
          (attr(e, 'rel') ?? '').contains('stylesheet'),
    )) {
      final href = attr(link, 'href');
      if (href == null) continue;
      final source = textOf(_resolve(p.posix.dirname(entry.href), href));
      if (source != null) css.add(source);
    }
    for (final style in doc.descendantElements.where(
      (e) => e.localName == 'style',
    )) {
      css.add(style.innerText);
    }
    final chapter = ChapterBuilder(
      section: section,
      base: p.posix.dirname(entry.href),
      css: css,
    ).build(doc);
    for (final block in chapter.blocks) {
      final path = block.image;
      if (path == null) continue;
      final bytes = bytesOf(path);
      if (bytes == null) continue;
      block.imageBytes = bytes;
      block.imageSize = await _imageSize(bytes);
    }
    return chapter;
  }
}

Future<ui.Size?> _imageSize(Uint8List bytes) async {
  try {
    final buffer = await ui.ImmutableBuffer.fromUint8List(bytes);
    final descriptor = await ui.ImageDescriptor.encoded(buffer);
    final size = ui.Size(
      descriptor.width.toDouble(),
      descriptor.height.toDouble(),
    );
    descriptor.dispose();
    buffer.dispose();
    return size;
  } on Object {
    // An image Flutter can't decode (SVG among them) takes no room.
    return null;
  }
}

String _resolve(String base, String href) {
  final path = Uri.decodeFull(href.split('#').first.split('?').first);
  if (path.isEmpty) return base;
  return p.posix.normalize(p.posix.join(base, path));
}

/// XHTML as XML, with HTML's named entities; failing that, as loosely as the
/// parser goes, since books in the wild don't always close their tags.
XmlDocument parseLenient(String text) {
  try {
    return XmlDocument.parse(
      text,
      entityMapping: const XmlDefaultEntityMapping.html5(),
    );
  } on Object {
    try {
      return XmlDocument(
        const XmlNodeDecoder().convert(
          parseEvents(
            text,
            entityMapping: const XmlDefaultEntityMapping.html5(),
          ).toList(),
        ),
      );
    } on Object {
      // Past saving as markup: its words, at least.
      final words = text
          .replaceAll(RegExp(r'<[^>]*>'), ' ')
          .replaceAll(RegExp(r'\s+'), ' ')
          .trim();
      final doc = XmlDocument.parse('<html><body><p></p></body></html>');
      doc.findAllElements('p').first.children.add(XmlText(words));
      return doc;
    }
  }
}

/// An attribute by its local name, whatever its namespace (`xlink:href`,
/// `epub:type`).
String? attr(XmlElement element, String local) {
  for (final attribute in element.attributes) {
    if (attribute.name.local == local) return attribute.value;
  }
  return null;
}

// ---- the little CSS the reader honours -----------------------------------------

/// A book's own rules for what the reader can't do without: hiding things,
/// centring them, italics and bold by class. Everything else is the reader's.
class StyleSheet {
  final _rules = <String, Map<String, String>>{};

  void add(String source) {
    final cleaned = source.replaceAll(RegExp(r'/\*.*?\*/', dotAll: true), '');
    for (final match in RegExp(r'([^{}@]+)\{([^{}]*)\}').allMatches(cleaned)) {
      final declarations = <String, String>{};
      for (final part in match.group(2)!.split(';')) {
        final colon = part.indexOf(':');
        if (colon < 0) continue;
        declarations[part.substring(0, colon).trim().toLowerCase()] = part
            .substring(colon + 1)
            .replaceAll('!important', '')
            .trim()
            .toLowerCase();
      }
      for (final selector in match.group(1)!.split(',')) {
        final key = selector.trim().toLowerCase();
        // Only a tag, a class or a tag with a class: anything more specific
        // would need a cascade this reader doesn't keep.
        if (!RegExp(r'^[a-z0-9]*(\.[a-z0-9_-]+)?$').hasMatch(key) ||
            key.isEmpty) {
          continue;
        }
        (_rules[key] ??= {}).addAll(declarations);
      }
    }
  }

  /// What applies to [element]: its tag's rules, its classes', then its own
  /// `style`.
  Map<String, String> of(XmlElement element) {
    final tag = element.localName.toLowerCase();
    final out = <String, String>{...?_rules[tag]};
    for (final name in (attr(element, 'class') ?? '').split(RegExp(r'\s+'))) {
      if (name.isEmpty) continue;
      final lower = name.toLowerCase();
      out.addAll(_rules['.$lower'] ?? const {});
      out.addAll(_rules['$tag.$lower'] ?? const {});
    }
    final inline = attr(element, 'style');
    if (inline != null) {
      for (final part in inline.split(';')) {
        final colon = part.indexOf(':');
        if (colon < 0) continue;
        out[part.substring(0, colon).trim().toLowerCase()] = part
            .substring(colon + 1)
            .trim()
            .toLowerCase();
      }
    }
    return out;
  }
}

// ---- a chapter as blocks -------------------------------------------------------

enum BlockKind { text, image, rule }

enum BlockAlign { start, center, end, justify }

/// A stretch of a block's text with one look.
class Run {
  Run(
    this.text, {
    this.italic = false,
    this.bold = false,
    this.mono = false,
    this.scale = 1,
    this.raise = 0,
    this.href,
  });

  String text;
  final bool italic;
  final bool bold;
  final bool mono;

  /// Of the block's size, for `small`, `sup` and `sub`.
  final double scale;

  /// Superscript (1) or subscript (-1).
  final int raise;
  final String? href;

  bool sameLook(Run other) =>
      italic == other.italic &&
      bold == other.bold &&
      mono == other.mono &&
      scale == other.scale &&
      raise == other.raise &&
      href == other.href;
}

/// Where a stretch of a block's text came from: one text node, and for each
/// character of the block's text, its offset in that node.
class TextSource {
  TextSource(this.node, this.start, this.raw);
  final XmlText node;

  /// Where it starts in the block's text.
  final int start;

  /// Each character's offset in the node, after whitespace collapsed.
  final List<int> raw;
  int get end => start + raw.length;
}

class Block {
  Block(this.kind);

  final BlockKind kind;
  final runs = <Run>[];
  final sources = <TextSource>[];
  BlockAlign align = BlockAlign.start;

  /// Heading level, 1 to 6, or 0.
  int heading = 0;

  /// Nesting of quotes and lists, each a step in from the margin.
  int indent = 0;
  bool preformatted = false;

  /// The element an image or a rule came from.
  XmlElement? element;
  String? image;
  Uint8List? imageBytes;
  ui.Size? imageSize;

  String get text => runs.map((run) => run.text).join();
  late final int length = runs.fold(0, (sum, run) => sum + run.text.length);
}

class EpubChapter {
  EpubChapter({
    required this.section,
    required this.blocks,
    required this.ids,
    required this.textSpots,
    required this.elementSpots,
    required this.body,
  });

  final int section;
  final List<Block> blocks;

  /// Where each element id falls, for links and the table of contents.
  final Map<String, ({int block, int offset})> ids;
  final Map<XmlText, ({int block, TextSource source})> textSpots;
  final Map<XmlElement, ({int block, int offset})> elementSpots;
  final XmlElement? body;

  /// The CFI steps into the chapter for a place in a block, after `!/4`.
  String cfiPath(int block, int offset) {
    final target = blocks[block];
    for (final source in target.sources) {
      if (offset >= source.start && offset < source.end) {
        return '${_elementPath(source.node.parentElement)}'
            '/${_textStep(source.node)}:${source.raw[offset - source.start]}';
      }
    }
    // An image or a rule, or a list's bullet: its element, or the first text
    // after the place.
    final element = target.element;
    if (element != null) return _elementPath(element);
    final next = target.sources.firstOrNull;
    if (next != null) {
      return '${_elementPath(next.node.parentElement)}'
          '/${_textStep(next.node)}:${next.raw.first}';
    }
    return '';
  }

  String _elementPath(XmlElement? element) {
    final steps = <String>[];
    var current = element;
    while (current != null && current != body) {
      final parent = current.parentElement;
      if (parent == null) break;
      final index = parent.childElements.toList().indexOf(current);
      final id = attr(current, 'id');
      steps.add('/${(index + 1) * 2}${id == null ? '' : '[$id]'}');
      current = parent;
    }
    return steps.reversed.join();
  }

  static int _textStep(XmlText node) {
    var elements = 0;
    for (final sibling in node.parent?.children ?? const <XmlNode>[]) {
      if (identical(sibling, node)) break;
      if (sibling is XmlElement) elements++;
    }
    return elements * 2 + 1;
  }

  /// Where a CFI's steps (after the body's) and offset land.
  ({int block, int offset})? resolve(
    List<({int index, String? id})> steps,
    int? offset,
  ) {
    var element = body;
    if (element == null) return null;
    for (final step in steps) {
      if (step.index.isOdd) {
        final before = (step.index - 1) ~/ 2;
        var elements = 0;
        for (final child in element!.children) {
          if (child is XmlElement) {
            elements++;
          } else if (child is XmlText && elements == before) {
            final spot = textSpots[child];
            if (spot == null) break;
            final source = spot.source;
            final raw = offset ?? 0;
            var at = 0;
            while (at < source.raw.length - 1 && source.raw[at + 1] <= raw) {
              at++;
            }
            return (block: spot.block, offset: source.start + at);
          }
        }
        break;
      }
      final byId = step.id == null
          ? null
          : body!.descendantElements
                .where((e) => attr(e, 'id') == step.id)
                .firstOrNull;
      final children = element!.childElements.toList();
      final index = step.index ~/ 2 - 1;
      final child =
          byId ??
          (index >= 0 && index < children.length ? children[index] : null);
      if (child == null) break;
      element = child;
    }
    return _spotOfElement(element);
  }

  ({int block, int offset})? _spotOfElement(XmlElement? element) {
    var current = element;
    while (current != null) {
      final spot = elementSpots[current];
      if (spot != null) return spot;
      current = current.parentElement;
    }
    return blocks.isEmpty ? null : (block: 0, offset: 0);
  }
}

const _blockTags = {
  'p',
  'div',
  'section',
  'article',
  'header',
  'footer',
  'main',
  'aside',
  'nav',
  'figure',
  'figcaption',
  'blockquote',
  'pre',
  'h1',
  'h2',
  'h3',
  'h4',
  'h5',
  'h6',
  'li',
  'ul',
  'ol',
  'dl',
  'dt',
  'dd',
  'table',
  'tr',
  'thead',
  'tbody',
  'tfoot',
  'caption',
  'address',
  'center',
  'hgroup',
  'body',
};
const _skipTags = {'head', 'script', 'style', 'title', 'noscript', 'template'};

/// Walks a chapter's body into blocks.
class ChapterBuilder {
  ChapterBuilder({
    required this.section,
    required this.base,
    required this.css,
  });

  final int section;
  final String base;
  final StyleSheet css;

  final _blocks = <Block>[];
  final _ids = <String, ({int block, int offset})>{};
  final _textSpots = <XmlText, ({int block, TextSource source})>{};
  final _elementSpots = <XmlElement, ({int block, int offset})>{};
  final _pendingElements = <XmlElement>[];
  final _pendingIds = <String>[];
  Block? _open;

  EpubChapter build(XmlDocument doc) {
    final body = doc.descendantElements
        .where((e) => e.localName == 'body')
        .firstOrNull;
    if (body != null) {
      _walk(body, const _Look(), const _Frame());
    }
    _flush();
    // What's left with nothing after it belongs to the end.
    for (final element in _pendingElements) {
      _elementSpots[element] = (
        block: _blocks.isEmpty ? 0 : _blocks.length - 1,
        offset: 0,
      );
    }
    for (final id in _pendingIds) {
      _ids[id] = (block: _blocks.isEmpty ? 0 : _blocks.length - 1, offset: 0);
    }
    return EpubChapter(
      section: section,
      blocks: _blocks,
      ids: _ids,
      textSpots: _textSpots,
      elementSpots: _elementSpots,
      body: body,
    );
  }

  /// Marks [element] (and its id) as starting at the next text written.
  void _mark(XmlElement element) {
    _pendingElements.add(element);
    final id = attr(element, 'id');
    if (id != null) _pendingIds.add(id);
  }

  void _settleMarks(int block, int offset) {
    for (final element in _pendingElements) {
      _elementSpots[element] = (block: block, offset: offset);
    }
    for (final id in _pendingIds) {
      _ids[id] = (block: block, offset: offset);
    }
    _pendingElements.clear();
    _pendingIds.clear();
  }

  Block _block(_Frame frame) {
    final open = _open;
    if (open != null) return open;
    final block = Block(BlockKind.text)
      ..align = frame.align
      ..heading = frame.heading
      ..indent = frame.indent
      ..preformatted = frame.pre;
    _open = block;
    if (frame.bullet != null && !frame.bulletUsed.used) {
      frame.bulletUsed.used = true;
      block.runs.add(Run(frame.bullet!));
    }
    return block;
  }

  void _flush() {
    final open = _open;
    _open = null;
    if (open == null) return;
    // Trailing whitespace goes; a block of nothing but a bullet does too.
    final text = open.text;
    final total = text.trimRight().length;
    var remove = text.length - total;
    while (remove > 0 && open.runs.isNotEmpty) {
      final last = open.runs.last;
      if (last.text.length <= remove) {
        remove -= last.text.length;
        open.runs.removeLast();
      } else {
        last.text = last.text.substring(0, last.text.length - remove);
        remove = 0;
      }
    }
    for (final source in open.sources) {
      if (source.end > total) {
        source.raw.removeRange(
          (total - source.start).clamp(0, source.raw.length),
          source.raw.length,
        );
      }
    }
    open.sources.removeWhere((source) => source.raw.isEmpty);
    if (open.sources.isEmpty) return;
    _blocks.add(open);
    final index = _blocks.length - 1;
    for (final source in open.sources) {
      _textSpots[source.node] = (block: index, source: source);
    }
  }

  void _addImage(XmlElement element, String? src, _Frame frame) {
    _flush();
    final block = Block(BlockKind.image)
      ..element = element
      ..align = BlockAlign.center
      ..image = src == null ? null : _resolve(base, src);
    _blocks.add(block);
    _settleMarks(_blocks.length - 1, 0);
    _elementSpots[element] = (block: _blocks.length - 1, offset: 0);
  }

  void _walk(XmlElement element, _Look look, _Frame frame) {
    final tag = element.localName.toLowerCase();
    if (_skipTags.contains(tag)) return;
    final style = css.of(element);
    if (style['display'] == 'none' || attr(element, 'hidden') != null) return;

    if (tag == 'img' || tag == 'image') {
      _mark(element);
      _addImage(element, attr(element, 'src') ?? attr(element, 'href'), frame);
      return;
    }
    if (tag == 'hr') {
      _flush();
      _blocks.add(Block(BlockKind.rule)..element = element);
      _settleMarks(_blocks.length - 1, 0);
      _elementSpots[element] = (block: _blocks.length - 1, offset: 0);
      return;
    }
    if (tag == 'br') {
      final block = _block(frame);
      block.runs.add(Run('\n'));
      return;
    }

    final isBlock = _blockTags.contains(tag) || style['display'] == 'block';
    var nextLook = look.copyWith(
      italic:
          look.italic ||
          const {'em', 'i', 'cite', 'var', 'dfn'}.contains(tag) ||
          style['font-style'] == 'italic' ||
          style['font-style'] == 'oblique',
      bold:
          look.bold ||
          const {'strong', 'b', 'th', 'dt'}.contains(tag) ||
          style['font-weight'] == 'bold' ||
          (int.tryParse(style['font-weight'] ?? '') ?? 400) >= 600,
      mono:
          look.mono || const {'code', 'kbd', 'samp', 'tt', 'pre'}.contains(tag),
      scale: tag == 'small'
          ? look.scale * 0.85
          : tag == 'sup' || tag == 'sub'
          ? look.scale * 0.72
          : look.scale,
      raise: tag == 'sup'
          ? 1
          : tag == 'sub'
          ? -1
          : look.raise,
      href: tag == 'a' ? attr(element, 'href') ?? look.href : look.href,
    );
    if (style['font-style'] == 'normal') {
      nextLook = nextLook.copyWith(italic: false);
    }
    if (style['font-weight'] == 'normal') {
      nextLook = nextLook.copyWith(bold: false);
    }

    var nextFrame = frame;
    if (isBlock) {
      _flush();
      final align = switch (style['text-align']) {
        'center' => BlockAlign.center,
        'right' || 'end' => BlockAlign.end,
        'justify' => BlockAlign.justify,
        'left' || 'start' => BlockAlign.start,
        _ => tag == 'center' ? BlockAlign.center : frame.align,
      };
      final heading = tag.length == 2 && tag.startsWith('h')
          ? int.tryParse(tag.substring(1)) ?? 0
          : frame.heading;
      nextFrame = frame.copyWith(
        align: align,
        heading: heading,
        indent:
            frame.indent +
            (tag == 'blockquote' || tag == 'ul' || tag == 'ol' || tag == 'dd'
                ? 1
                : 0),
        pre: frame.pre || tag == 'pre',
        ordered: tag == 'ol' ? true : (tag == 'ul' ? false : frame.ordered),
        counter: tag == 'ol' || tag == 'ul' ? _Counter() : frame.counter,
        // A list item's paragraphs share its one bullet.
        bullet: tag == 'li'
            ? (frame.ordered ? '${++frame.counter.value}. ' : '• ')
            : frame.bullet,
        bulletUsed: tag == 'li' ? _Used() : frame.bulletUsed,
      );
      if (heading > 0) nextLook = nextLook.copyWith(bold: true);
    }
    _mark(element);

    for (final child in element.children) {
      if (child is XmlElement) {
        _walk(child, nextLook, nextFrame);
      } else if (child is XmlText) {
        _text(child, nextLook, nextFrame);
      }
    }
    if (isBlock) _flush();
  }

  void _text(XmlText node, _Look look, _Frame frame) {
    final value = node.value;
    final out = StringBuffer();
    final raw = <int>[];
    final block = _open;
    // Whitespace runs collapse to one space, and none starts a block.
    var lastSpace =
        block == null ||
        block.runs.isEmpty ||
        block.text.endsWith(' ') ||
        block.text.endsWith('\n');
    for (var i = 0; i < value.length; i++) {
      final char = value[i];
      final space = char == ' ' || char == '\n' || char == '\t' || char == '\r';
      if (frame.pre) {
        out.write(char == '\r' ? '' : char);
        if (char != '\r') raw.add(i);
        continue;
      }
      if (space) {
        if (lastSpace) continue;
        out.write(' ');
        raw.add(i);
        lastSpace = true;
      } else {
        out.write(char);
        raw.add(i);
        lastSpace = false;
      }
    }
    if (raw.isEmpty) return;
    final target = _block(frame);
    final start = target.runs.fold(0, (sum, run) => sum + run.text.length);
    final run = Run(
      out.toString(),
      italic: look.italic,
      bold: look.bold,
      mono: look.mono,
      scale: look.scale,
      raise: look.raise,
      href: look.href,
    );
    final last = target.runs.lastOrNull;
    if (last != null && last.sameLook(run)) {
      last.text += run.text;
    } else {
      target.runs.add(run);
    }
    target.sources.add(TextSource(node, start, raw));
    _settleMarks(_blocks.length, start);
  }
}

class _Look {
  const _Look({
    this.italic = false,
    this.bold = false,
    this.mono = false,
    this.scale = 1,
    this.raise = 0,
    this.href,
  });

  final bool italic;
  final bool bold;
  final bool mono;
  final double scale;
  final int raise;
  final String? href;

  _Look copyWith({
    bool? italic,
    bool? bold,
    bool? mono,
    double? scale,
    int? raise,
    String? href,
  }) => _Look(
    italic: italic ?? this.italic,
    bold: bold ?? this.bold,
    mono: mono ?? this.mono,
    scale: scale ?? this.scale,
    raise: raise ?? this.raise,
    href: href ?? this.href,
  );
}

class _Counter {
  int value = 0;
}

class _Used {
  bool used = false;
}

class _Frame {
  const _Frame({
    this.align = BlockAlign.start,
    this.heading = 0,
    this.indent = 0,
    this.pre = false,
    this.ordered = false,
    this.counter = const _NoCounter(),
    this.bullet,
    this.bulletUsed = const _NoUse(),
  });

  final BlockAlign align;
  final int heading;
  final int indent;
  final bool pre;
  final bool ordered;
  final _Counter counter;
  final String? bullet;
  final _Used bulletUsed;

  _Frame copyWith({
    BlockAlign? align,
    int? heading,
    int? indent,
    bool? pre,
    bool? ordered,
    _Counter? counter,
    String? bullet,
    _Used? bulletUsed,
  }) => _Frame(
    align: align ?? this.align,
    heading: heading ?? this.heading,
    indent: indent ?? this.indent,
    pre: pre ?? this.pre,
    ordered: ordered ?? this.ordered,
    counter: counter ?? this.counter,
    bullet: bullet,
    bulletUsed: bulletUsed ?? this.bulletUsed,
  );
}

class _NoCounter implements _Counter {
  const _NoCounter();
  @override
  int get value => 0;
  @override
  set value(int _) {}
}

class _NoUse implements _Used {
  const _NoUse();
  @override
  bool get used => true;
  @override
  set used(bool _) {}
}

// ---- CFIs ----------------------------------------------------------------------

class ParsedCfi {
  const ParsedCfi({
    required this.spine,
    required this.spineId,
    required this.steps,
    required this.offset,
  });

  final int spine;
  final String? spineId;
  final List<({int index, String? id})> steps;
  final int? offset;
}

/// `epubcfi(/6/14[ch3]!/4/2/10/1:345)`: its spine item, its steps into the
/// chapter's body, and a character offset.
ParsedCfi? parseCfi(String cfi) {
  final match = RegExp(r'^epubcfi\((.+)\)$').firstMatch(cfi);
  if (match == null) return null;
  final parts = match.group(1)!.split('!');
  final step = RegExp(r'/(\d+)(?:\[([^\]]*)\])?');
  final outer = step.allMatches(parts.first).toList();
  if (outer.isEmpty) return null;
  final inner = parts.length > 1
      ? [
          for (final found in step.allMatches(parts[1]))
            (
              index: int.parse(found.group(1)!),
              id: (found.group(2)?.isEmpty ?? true) ? null : found.group(2),
            ),
        ]
      : <({int index, String? id})>[];
  // The first inner step is the body (/4) the chapter's root stands for.
  if (inner.isNotEmpty) inner.removeAt(0);
  final offset = parts.length > 1
      ? RegExp(r':(\d+)(?:\[[^\]]*\])?$').firstMatch(parts[1])
      : null;
  final last = outer.last;
  return ParsedCfi(
    spine: int.parse(last.group(1)!) ~/ 2 - 1,
    spineId: (last.group(2)?.isEmpty ?? true) ? null : last.group(2),
    steps: inner,
    offset: offset == null ? null : int.parse(offset.group(1)!),
  );
}

String spineStep(EpubSection section) =>
    '/6/${(section.index + 1) * 2}[${section.id}]';
