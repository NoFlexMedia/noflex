// SPDX-License-Identifier: AGPL-3.0-only
//
// Where the viewer's photos were taken, on the map the server proxies, as
// the web's `PlacesMap.svelte` shows it with MapLibre. Everything comes from
// this server's `/photos/map/` route, signed in, so the map's host never sees
// the viewer: the style, its shaded-relief raster, and the vector tiles over
// it at every zoom, which this draws itself (water, land, boundaries, roads
// and place names, in the style's colours) rather than
// bringing a map library in for one page. Photos are dots, gathered into
// counted clusters where they crowd. Tapping a dot or a cluster picks its
// photos, for the page to show beside the map; only the viewer zooms it.

import 'dart:async';
import 'dart:collection';
import 'dart:convert';
import 'dart:io';
import 'dart:math' as math;
import 'dart:typed_data';
import 'dart:ui' as ui;

import 'package:flutter/gestures.dart';
import 'package:material_ui/material_ui.dart';
import 'package:phosphor_icons/phosphor_icons.dart';
import 'package:signals_flutter/signals_flutter.dart';

import '../../../di.dart';
import '../../../services/tokens.dart';
import '../../../theme.dart';
import '../../../widgets/nf_button.dart';
import 'mvt.dart';

typedef MapPoint = ({String workId, double latitude, double longitude});

const _scheme = 'noflex-map://';
const _tilePixels = 256.0;
const _maxZoom = 17.0;

/// Web Mercator, as shares of the world from its top-left.
Offset mercator(double latitude, double longitude) {
  final lat = latitude.clamp(-85.05112878, 85.05112878) * math.pi / 180;
  return Offset(
    (longitude + 180) / 360,
    (1 - math.log(math.tan(lat) + 1 / math.cos(lat)) / math.pi) / 2,
  );
}

/// Points within [radius] pixels of each other, gathered greedily, the
/// first of each gathering standing for it.
List<({Offset at, List<int> members})> clusterPoints(
  List<Offset> screen,
  double radius,
) {
  final clusters = <({Offset at, List<int> members})>[];
  final taken = List.filled(screen.length, false);
  for (var i = 0; i < screen.length; i++) {
    if (taken[i]) continue;
    final members = [i];
    taken[i] = true;
    for (var j = i + 1; j < screen.length; j++) {
      if (!taken[j] && (screen[j] - screen[i]).distance <= radius) {
        taken[j] = true;
        members.add(j);
      }
    }
    var sum = Offset.zero;
    for (final member in members) {
      sum += screen[member];
    }
    clusters.add((at: sum / members.length.toDouble(), members: members));
  }
  return clusters;
}

/// A dot's radius, by how many photos it gathers.
double _radius(int count) => count == 1
    ? 8.0
    : count < 10
    ? 16.0
    : count < 100
    ? 22.0
    : 28.0;

class PlacesMap extends StatefulWidget {
  const PlacesMap({
    super.key,
    required this.styleUrl,
    required this.attribution,
    required this.points,
    this.selected,
    this.onSelect,
  });

  final String styleUrl;
  final String attribution;
  final List<MapPoint> points;

  /// The photos picked, whose dots stand out while the rest step back.
  final Set<String>? selected;

  /// A dot or a cluster tapped: the photos under it.
  final void Function(List<String> workIds)? onSelect;

  @override
  State<PlacesMap> createState() => _PlacesMapState();
}

class _Sources {
  const _Sources({
    this.raster,
    this.rasterMax = 6,
    this.vector,
    this.vectorMax = 14,
  });
  final String? raster;
  final int rasterMax;
  final String? vector;
  final int vectorMax;
}

class _PlacesMapState extends State<PlacesMap> {
  final _center = signal(const Offset(0.5, 0.5));
  final _zoom = signal(1.0);
  final _sources = signal<_Sources?>(null);
  final _failed = signal<String?>(null);

  /// Bumped as tiles arrive, to draw them.
  final _arrived = signal(0);
  final _raster = <String, ui.Image?>{};
  final _vector = <String, _VectorTile?>{};
  final _asked = <String>{};
  final _queue = Queue<String>();
  var _inFlight = 0;
  final _client = HttpClient();
  late List<Offset> _world = _project(widget.points);
  Size _size = Size.zero;
  var _fitted = false;
  double _startZoom = 1;
  final _labels = <String, TextPainter>{};

  @override
  void initState() {
    super.initState();
    unawaited(_loadStyle());
  }

  static List<Offset> _project(List<MapPoint> points) => [
    for (final point in points) mercator(point.latitude, point.longitude),
  ];

  @override
  void didUpdateWidget(PlacesMap old) {
    super.didUpdateWidget(old);
    // Read again after a change: the view stays where the viewer left it.
    if (!identical(old.points, widget.points)) {
      _world = _project(widget.points);
    }
  }

  @override
  void dispose() {
    _client.close(force: true);
    for (final image in _raster.values) {
      image?.dispose();
    }
    for (final painter in _labels.values) {
      painter.dispose();
    }
    super.dispose();
  }

  String _url(String path) {
    final tokens = getIt<TokenStore>();
    if (path.startsWith(_scheme)) {
      return tokens.absolute('/photos/map/${path.substring(_scheme.length)}');
    }
    return tokens.absolute(path);
  }

  Future<Uint8List> _fetch(String path) async {
    final request = await _client.getUrl(Uri.parse(_url(path)));
    getIt<TokenStore>().authHeaders.forEach(request.headers.set);
    final response = await request.close();
    final bytes = await response.fold<BytesBuilder>(
      BytesBuilder(copy: false),
      (builder, chunk) => builder..add(chunk),
    );
    if (response.statusCode != HttpStatus.ok) {
      throw HttpException('the map answered ${response.statusCode}');
    }
    return bytes.takeBytes();
  }

  Future<void> _loadStyle() async {
    try {
      final style = jsonDecode(
        utf8.decode(await _fetch(widget.styleUrl)),
      ) as Map<String, dynamic>;
      final sources = (style['sources'] as Map).cast<String, dynamic>();
      String? raster;
      var rasterMax = 6;
      String? vector;
      var vectorMax = 14;
      for (final source in sources.values.cast<Map<String, dynamic>>()) {
        if (source['type'] == 'raster' && raster == null) {
          raster = (source['tiles'] as List?)?.firstOrNull as String?;
          rasterMax = (source['maxzoom'] as num?)?.toInt() ?? 6;
        } else if (source['type'] == 'vector' && vector == null) {
          var described = source;
          if (source['tiles'] == null && source['url'] is String) {
            described = jsonDecode(
              utf8.decode(await _fetch(source['url'] as String)),
            ) as Map<String, dynamic>;
          }
          vector = (described['tiles'] as List?)?.firstOrNull as String?;
          vectorMax = (described['maxzoom'] as num?)?.toInt() ?? 14;
        }
      }
      if (!mounted) return;
      _sources.value = _Sources(
        raster: raster,
        rasterMax: rasterMax,
        vector: vector,
        vectorMax: vectorMax,
      );
    } on Object catch (error) {
      if (mounted) _failed.value = '$error';
    }
  }

  void _fit(Size size) {
    if (_fitted || size.isEmpty || _world.isEmpty) return;
    _fitted = true;
    var left = 1.0, top = 1.0, right = 0.0, bottom = 0.0;
    for (final at in _world) {
      left = math.min(left, at.dx);
      right = math.max(right, at.dx);
      top = math.min(top, at.dy);
      bottom = math.max(bottom, at.dy);
    }
    const padding = 60.0;
    final spanX = math.max(right - left, 1e-9);
    final spanY = math.max(bottom - top, 1e-9);
    final zoom = _world.length == 1
        ? 3.0
        : math.min(
            12.0,
            math.log(
                  math.min(
                    (size.width - padding * 2) / (spanX * _tilePixels),
                    (size.height - padding * 2) / (spanY * _tilePixels),
                  ),
                ) /
                math.ln2,
          );
    batch(() {
      _center.value = Offset((left + right) / 2, (top + bottom) / 2);
      _zoom.value = zoom.clamp(0.0, _maxZoom);
    });
  }

  double get _worldPixels => _tilePixels * math.pow(2, _zoom.value);

  Offset _toScreen(Offset world) {
    final scale = _worldPixels;
    var dx = world.dx - _center.value.dx;
    // The copy of the world nearest the centre.
    dx -= dx.roundToDouble();
    return Offset(
      dx * scale + _size.width / 2,
      (world.dy - _center.value.dy) * scale + _size.height / 2,
    );
  }

  void _zoomAt(double next, Offset focal) {
    final zoom = next.clamp(0.0, _maxZoom);
    final before = _worldPixels;
    final after = _tilePixels * math.pow(2, zoom);
    final fromCenter = focal - _size.center(Offset.zero);
    final anchor = _center.value + fromCenter / before;
    batch(() {
      _zoom.value = zoom;
      _center.value = _clampCenter(anchor - fromCenter / after);
    });
  }

  /// Round the world east and west; not past the poles.
  Offset _clampCenter(Offset center) =>
      Offset(center.dx - center.dx.floorToDouble(), center.dy.clamp(0.0, 1.0));

  void _pan(Offset delta) =>
      _center.value = _clampCenter(_center.value - delta / _worldPixels);

  // ---- Tiles ----

  void _want(String key) {
    if (_asked.contains(key)) return;
    _asked.add(key);
    _queue.add(key);
    _pump();
  }

  void _pump() {
    while (_inFlight < 6 && _queue.isNotEmpty) {
      final key = _queue.removeLast();
      _inFlight++;
      unawaited(
        _load(key).whenComplete(() {
          _inFlight--;
          if (mounted) _pump();
        }),
      );
    }
  }

  Future<void> _load(String key) async {
    final sources = _sources.value;
    if (sources == null) return;
    final [kind, z, x, y] = key.split('/');
    final template = kind == 'r' ? sources.raster : sources.vector;
    if (template == null) return;
    final path = template
        .replaceAll('{z}', z)
        .replaceAll('{x}', x)
        .replaceAll('{y}', y);
    try {
      final bytes = await _fetch(path);
      if (kind == 'r') {
        final codec = await ui.instantiateImageCodec(bytes);
        final frame = await codec.getNextFrame();
        codec.dispose();
        _keep(_raster, key, frame.image, (image) => image?.dispose());
      } else {
        _keep(_vector, key, _VectorTile.of(decodeMvt(bytes)), (_) {});
      }
    } on Object {
      if (kind == 'r') {
        _raster[key] = null;
      } else {
        _vector[key] = null;
      }
    }
    if (mounted) _arrived.value++;
  }

  /// The newest tiles stay; past a few hundred the oldest go.
  void _keep<T>(
    Map<String, T> cache,
    String key,
    T value,
    void Function(T value) drop,
  ) {
    cache[key] = value;
    while (cache.length > 300) {
      final oldest = cache.keys.first;
      drop(cache.remove(oldest) as T);
      _asked.remove(oldest);
    }
  }

  /// Tiles covering the view at [z]: x wraps, y doesn't.
  List<(int, int, int)> _cover(int z) {
    final count = 1 << z;
    final tile = _worldPixels / count;
    final center = _center.value;
    final left = center.dx * _worldPixels - _size.width / 2;
    final top = center.dy * _worldPixels - _size.height / 2;
    final x0 = (left / tile).floor(),
        x1 = ((left + _size.width) / tile).floor();
    final y0 = math.max(0, (top / tile).floor());
    final y1 = math.min(count - 1, ((top + _size.height) / tile).floor());
    return [
      for (var y = y0; y <= y1; y++)
        for (var x = x0; x <= x1; x++) (z, x, y),
    ];
  }

  // ---- Touch ----

  void _tap(Offset at) {
    final hits = [
      for (final cluster in _clusters())
        if ((cluster.at - at).distance <= _radius(cluster.members.length) + 8)
          cluster,
    ]..sort((a, b) => (a.at - at).distance.compareTo((b.at - at).distance));
    if (hits.isEmpty) return;
    widget.onSelect?.call([
      for (final member in hits.first.members) widget.points[member].workId,
    ]);
  }

  List<({Offset at, List<int> members})> _clusters() =>
      clusterPoints([for (final world in _world) _toScreen(world)], 44);

  @override
  Widget build(BuildContext context) => ClipRRect(
    borderRadius: BorderRadius.circular(NfRadii.l),
    child: DecoratedBox(
      decoration: BoxDecoration(
        color: NfColors.surface,
        border: Border.all(color: NfColors.line),
      ),
      child: LayoutBuilder(
        builder: (context, constraints) {
          _size = constraints.biggest;
          _fit(_size);
          return Stack(
            children: [
              Positioned.fill(
                child: Listener(
                  onPointerSignal: (event) {
                    if (event is PointerScrollEvent) {
                      _zoomAt(
                        _zoom.value - event.scrollDelta.dy * 0.003,
                        event.localPosition,
                      );
                    }
                  },
                  child: GestureDetector(
                    onScaleStart: (_) => _startZoom = _zoom.value,
                    onScaleUpdate: (details) {
                      _pan(details.focalPointDelta);
                      if (details.pointerCount > 1) {
                        _zoomAt(
                          _startZoom + math.log(details.scale) / math.ln2,
                          details.localFocalPoint,
                        );
                      }
                    },
                    onTapUp: (details) => _tap(details.localPosition),
                    onDoubleTapDown: (details) =>
                        _zoomAt(_zoom.value + 1, details.localPosition),
                    onDoubleTap: () {},
                    child: SignalBuilder(builder: _paint),
                  ),
                ),
              ),
              SignalBuilder(
                builder: (context) => switch (_failed.value) {
                  final failed? => Center(
                    child: Padding(
                      padding: const EdgeInsets.all(20),
                      child: Text(
                        'The map couldn’t load: $failed',
                        style: NfType.caption,
                        textAlign: TextAlign.center,
                      ),
                    ),
                  ),
                  null => const SizedBox.shrink(),
                },
              ),
              Positioned(
                top: 10,
                right: 10,
                child: Column(
                  children: [
                    NfIconButton(
                      icon: PhosphorIconsRegular.plus,
                      label: 'Zoom in',
                      size: 36,
                      iconSize: 16,
                      background: NfColors.bgRaised,
                      onPressed: () =>
                          _zoomAt(_zoom.value + 1, _size.center(Offset.zero)),
                    ),
                    const SizedBox(height: 6),
                    NfIconButton(
                      icon: PhosphorIconsRegular.minus,
                      label: 'Zoom out',
                      size: 36,
                      iconSize: 16,
                      background: NfColors.bgRaised,
                      onPressed: () =>
                          _zoomAt(_zoom.value - 1, _size.center(Offset.zero)),
                    ),
                  ],
                ),
              ),
              Positioned(
                right: 0,
                bottom: 0,
                child: Container(
                  padding: const EdgeInsets.symmetric(
                    horizontal: 6,
                    vertical: 2,
                  ),
                  color: const Color(0xB3FFFFFF),
                  child: Text(
                    widget.attribution.replaceAll(RegExp(r'<[^>]*>'), ''),
                    style: nfText(10.5, color: const Color(0xFF333333)),
                  ),
                ),
              ),
            ],
          );
        },
      ),
    ),
  );

  Widget _paint(BuildContext context) {
    _arrived.value;
    final selected = widget.selected;
    final sources = _sources.value;
    final zoom = _zoom.value;
    _center.value;
    final rasterTiles = <(Rect, ui.Image)>[];
    final vectorTiles = <(Rect, Rect?, _VectorTile)>[];
    if (sources != null && !_size.isEmpty) {
      if (sources.raster != null) {
        final z = zoom.floor().clamp(0, sources.rasterMax);
        for (final (tz, x, y) in _cover(z)) {
          final count = 1 << tz;
          final key = 'r/$tz/${x % count}/$y';
          _want(key);
          final image = _raster[key];
          if (image != null) rasterTiles.add((_tileRect(tz, x, y), image));
        }
      }
      // From the world view in: the relief alone reads as a blank page.
      if (sources.vector != null) {
        final z = zoom.floor().clamp(0, sources.vectorMax);
        for (final (tz, x, y) in _cover(z)) {
          final count = 1 << tz;
          final key = 'v/$tz/${x % count}/$y';
          _want(key);
          final tile = _vector[key];
          if (tile != null) {
            vectorTiles.add((_tileRect(tz, x, y), null, tile));
            continue;
          }
          // Until it's here, its parent's part of it stands in.
          for (var up = 1; up <= 3 && tz - up >= 0; up++) {
            final pz = tz - up, px = x >> up, py = y >> up;
            final parent = _vector['v/$pz/${px % (1 << pz)}/$py'];
            if (parent == null) continue;
            vectorTiles.add((
              _tileRect(pz, px, py),
              _tileRect(tz, x, y),
              parent,
            ));
            break;
          }
        }
      }
    }
    final clusters = _clusters();
    return CustomPaint(
      size: Size.infinite,
      painter: _MapPainter(
        zoom: zoom,
        raster: rasterTiles,
        vector: vectorTiles,
        clusters: [
          for (final cluster in clusters)
            (
              cluster.at,
              cluster.members.length,
              selected == null
                  ? null
                  : cluster.members.any(
                      (member) =>
                          selected.contains(widget.points[member].workId),
                    ),
            ),
        ],
        label: _label,
      ),
    );
  }

  Rect _tileRect(int z, int x, int y) {
    final size = _worldPixels / (1 << z);
    final center = _center.value;
    final left = x * size - center.dx * _worldPixels + _size.width / 2;
    final top = y * size - center.dy * _worldPixels + _size.height / 2;
    return Rect.fromLTWH(left, top, size, size);
  }

  TextPainter _label(String text, _LabelKind kind) =>
      _labels.putIfAbsent('${kind.name}:$text', () {
        final style = TextStyle(
          fontFamily: 'Inter',
          fontSize: kind.size,
          fontWeight: kind == _LabelKind.country
              ? FontWeight.w600
              : FontWeight.w500,
          color: kind == _LabelKind.state
              ? const Color(0xFF333333)
              : const Color(0xFF000000),
          shadows: const [
            Shadow(color: Color(0xFFFFFFFF), blurRadius: 2),
            Shadow(color: Color(0xFFFFFFFF), blurRadius: 3),
          ],
        );
        return TextPainter(
          text: TextSpan(text: text, style: style),
          textDirection: TextDirection.ltr,
          maxLines: 1,
        )..layout();
      });
}

enum _LabelKind {
  country(14),
  state(12),
  city(13),
  town(12),
  village(11);

  const _LabelKind(this.size);
  final double size;
}

/// A vector tile made ready to draw: one path for each kind of thing.
class _VectorTile {
  _VectorTile(this.extent, this.fills, this.lines, this.labels);

  factory _VectorTile.of(Map<String, MvtLayer> layers) {
    var extent = 4096;
    final fills = <String, Path>{};
    final lines = <String, Path>{};
    final labels = <({Offset at, String text, _LabelKind kind, int rank})>[];
    void add(Map<String, Path> into, String group, MvtFeature feature) {
      final path = into.putIfAbsent(group, Path.new);
      for (final part in feature.parts) {
        if (part.isEmpty) continue;
        path.moveTo(part.first.dx, part.first.dy);
        for (final point in part.skip(1)) {
          path.lineTo(point.dx, point.dy);
        }
        if (feature.type == MvtGeometry.polygon) path.close();
      }
    }

    for (final layer in layers.values) {
      extent = layer.extent;
      for (final feature in layer.features) {
        final kind = feature.properties['class'];
        switch (layer.name) {
          case 'water' when feature.type == MvtGeometry.polygon:
            add(fills, 'water', feature);
          case 'park' when feature.type == MvtGeometry.polygon:
            add(fills, 'park', feature);
          case 'landcover' when feature.type == MvtGeometry.polygon:
            if (kind == 'wood' || kind == 'forest') add(fills, 'wood', feature);
            if (kind == 'grass') add(fills, 'grass', feature);
            if (kind == 'ice' || kind == 'glacier') add(fills, 'ice', feature);
            if (kind == 'sand') add(fills, 'sand', feature);
          case 'landuse' when feature.type == MvtGeometry.polygon:
            if (kind == 'residential' ||
                kind == 'suburb' ||
                kind == 'neighbourhood') {
              add(fills, 'residential', feature);
            }
          case 'building' when feature.type == MvtGeometry.polygon:
            add(fills, 'building', feature);
          case 'waterway' when feature.type == MvtGeometry.line:
            add(lines, 'waterway', feature);
          case 'boundary' when feature.type == MvtGeometry.line:
            if (feature.properties['maritime'] == 1) break;
            final level = feature.properties['admin_level'];
            if (level is int && level <= 2) add(lines, 'country', feature);
            if (level is int && level > 2 && level <= 4) {
              add(lines, 'state', feature);
            }
          case 'transportation' when feature.type == MvtGeometry.line:
            switch (kind) {
              case 'motorway':
                add(lines, 'motorway', feature);
              case 'trunk' || 'primary':
                add(lines, 'major', feature);
              case 'secondary' || 'tertiary':
                add(lines, 'secondary', feature);
              case 'minor' || 'service':
                add(lines, 'minor', feature);
            }
          case 'place' when feature.type == MvtGeometry.point:
            final name =
                feature.properties['name:latin'] ?? feature.properties['name'];
            final label = switch (kind) {
              'country' => _LabelKind.country,
              'state' => _LabelKind.state,
              'city' => _LabelKind.city,
              'town' => _LabelKind.town,
              'village' => _LabelKind.village,
              _ => null,
            };
            final rank = feature.properties['rank'];
            if (name is String && label != null && feature.parts.isNotEmpty) {
              labels.add((
                at: feature.parts.first.first,
                text: name,
                kind: label,
                rank: rank is int ? rank : 99,
              ));
            }
        }
      }
    }
    labels.sort(
      (a, b) => a.kind.index != b.kind.index
          ? a.kind.index.compareTo(b.kind.index)
          : a.rank.compareTo(b.rank),
    );
    return _VectorTile(extent, fills, lines, labels);
  }

  final int extent;
  final Map<String, Path> fills;
  final Map<String, Path> lines;
  final List<({Offset at, String text, _LabelKind kind, int rank})> labels;
}

/// The Liberty style's colours, for what's drawn of it.
const _fillColors = {
  'residential': Color(0xD6DCD7D6),
  'wood': Color(0x66A3E28E),
  'grass': Color(0x4DB0D59A),
  'park': Color(0xB3D8E8C8),
  'ice': Color(0xCCE0ECEC),
  'sand': Color(0xFFF7EFC3),
  'water': Color(0xFF9EBDFF),
  'building': Color(0xFFDCD8D2),
};

/// Each line's colour, and its width at zoom 6, 10 and 14.
const _lineStyles = {
  'waterway': (Color(0xFFA0C8F0), [0.0, 0.5, 1.5]),
  'minor': (Color(0xFFFFFFFF), [0.0, 0.0, 2.5]),
  'secondary': (Color(0xFFFFEEAA), [0.0, 1.0, 3.5]),
  'major': (Color(0xFFFFEEAA), [0.6, 2.0, 5.0]),
  'motorway': (Color(0xFFFFCC88), [0.8, 2.4, 6.0]),
  'state': (Color(0xFFB3B3B3), [0.6, 1.0, 1.4]),
  'country': (Color(0xFF686770), [1.0, 1.6, 2.2]),
};

class _MapPainter extends CustomPainter {
  _MapPainter({
    required this.zoom,
    required this.raster,
    required this.vector,
    required this.clusters,
    required this.label,
  });

  final double zoom;
  final List<(Rect, ui.Image)> raster;

  /// Each tile's place on screen, the part of it to draw (null: all of
  /// it), and the tile.
  final List<(Rect, Rect?, _VectorTile)> vector;

  /// Where each is, how many it holds, and whether it's picked (null with
  /// nothing picked).
  final List<(Offset, int, bool?)> clusters;
  final TextPainter Function(String text, _LabelKind kind) label;

  double _width(List<double> at) {
    if (zoom <= 6) return at[0];
    if (zoom <= 10) return at[0] + (at[1] - at[0]) * (zoom - 6) / 4;
    return at[1] + (at[2] - at[1]) * ((zoom - 10) / 4).clamp(0.0, 2.0);
  }

  @override
  void paint(Canvas canvas, Size size) {
    canvas.drawRect(
      Offset.zero & size,
      Paint()..color = const Color(0xFFF8F4F0),
    );
    // The world's shaded relief fades as roads and towns take over.
    final reliefOpacity = (0.6 - 0.5 * (zoom / 6)).clamp(0.1, 0.6);
    final relief = Paint()
      ..filterQuality = FilterQuality.low
      ..color = Color.fromRGBO(0, 0, 0, reliefOpacity);
    for (final (rect, image) in raster) {
      canvas.drawImageRect(
        image,
        Rect.fromLTWH(0, 0, image.width.toDouble(), image.height.toDouble()),
        rect.inflate(0.5),
        relief,
      );
    }
    final placed = <Rect>[];
    final labels = <(Offset, TextPainter)>[];
    for (final (rect, clip, tile) in vector) {
      final scale = rect.width / tile.extent;
      canvas
        ..save()
        ..clipRect(clip ?? rect)
        ..translate(rect.left, rect.top)
        ..scale(scale);
      for (final MapEntry(:key, :value) in _fillColors.entries) {
        if (key == 'building' && zoom < 14) continue;
        final path = tile.fills[key];
        if (path != null) canvas.drawPath(path, Paint()..color = value);
      }
      for (final MapEntry(:key, :value) in _lineStyles.entries) {
        final path = tile.lines[key];
        final width = _width(value.$2);
        if (path == null || width <= 0) continue;
        canvas.drawPath(
          path,
          Paint()
            ..style = PaintingStyle.stroke
            ..strokeWidth = width / scale
            ..strokeCap = StrokeCap.round
            ..strokeJoin = StrokeJoin.round
            ..color = value.$1,
        );
      }
      canvas.restore();
      if (clip != null) continue;
      for (final place in tile.labels) {
        final shown = switch (place.kind) {
          _LabelKind.country => zoom < 7,
          _LabelKind.state => zoom >= 4 && zoom < 9,
          _LabelKind.city => zoom >= 4,
          _LabelKind.town => zoom >= 8,
          _LabelKind.village => zoom >= 11,
        };
        if (!shown) continue;
        final at = rect.topLeft + place.at * scale;
        if (!(Offset.zero & size).contains(at)) continue;
        final painter = label(place.text, place.kind);
        final box = Rect.fromCenter(
          center: at,
          width: painter.width + 8,
          height: painter.height + 4,
        );
        if (placed.any(box.overlaps)) continue;
        placed.add(box);
        labels.add((box.topLeft + const Offset(4, 2), painter));
      }
    }
    for (final (at, painter) in labels) {
      painter.paint(canvas, at);
    }
    const ink = Color(0xFF0B0C10);
    // Picked ones last, over the rest.
    final ordered = [
      for (final cluster in clusters)
        if (cluster.$3 != true) cluster,
      for (final cluster in clusters)
        if (cluster.$3 == true) cluster,
    ];
    for (final (at, count, picked) in ordered) {
      final radius = _radius(count);
      final dim = picked == false;
      // Stepped back but opaque, so the map's names don't show through.
      final fill = Paint()
        ..color = dim
            ? Color.lerp(NfColors.accent, const Color(0xFFC9CCC2), 0.7)!
            : NfColors.accent;
      final ring = Paint()
        ..color = picked == true ? Colors.white : ink
        ..style = PaintingStyle.stroke
        ..strokeWidth = picked == true ? 4 : 3;
      if (picked == true) {
        canvas.drawCircle(
          at,
          radius + 6,
          Paint()..color = NfColors.accent.withValues(alpha: 0.3),
        );
      }
      canvas
        ..drawCircle(at, radius, fill)
        ..drawCircle(at, radius, ring);
      if (count > 1) {
        final text = TextPainter(
          text: TextSpan(
            text: count > 999 ? '${count ~/ 1000}k' : '$count',
            style: nfText(
              12.5,
              weight: 700,
              color: dim ? const Color(0xFF55584F) : ink,
            ),
          ),
          textDirection: TextDirection.ltr,
        )..layout();
        text.paint(canvas, at - Offset(text.width / 2, text.height / 2));
        text.dispose();
      }
    }
  }

  @override
  bool shouldRepaint(_MapPainter old) => true;
}
