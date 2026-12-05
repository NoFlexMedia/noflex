// SPDX-License-Identifier: AGPL-3.0-only
//
// Mapbox Vector Tiles, read just far enough to draw: each layer's features
// as their type, their properties and their geometry in tile units. The
// format is a protobuf (github.com/mapbox/vector-tile-spec, version 2); this
// reads the few fields it has without a protobuf library.

import 'dart:convert' show utf8;
import 'dart:io' show gzip;
import 'dart:typed_data';
import 'dart:ui' show Offset;

enum MvtGeometry { unknown, point, line, polygon }

class MvtFeature {
  MvtFeature(this.type, this.properties, this.parts);
  final MvtGeometry type;
  final Map<String, Object?> properties;

  /// Points, a line's runs, or a polygon's rings, in tile units.
  final List<List<Offset>> parts;
}

class MvtLayer {
  MvtLayer(this.name, this.extent, this.features);
  final String name;

  /// Tile units across: 4096 unless the tile says.
  final int extent;
  final List<MvtFeature> features;
}

/// The layers of a tile, gzipped or not; empty for anything unreadable.
Map<String, MvtLayer> decodeMvt(Uint8List bytes) {
  var data = bytes;
  if (data.length > 2 && data[0] == 0x1f && data[1] == 0x8b) {
    data = Uint8List.fromList(gzip.decode(data));
  }
  final layers = <String, MvtLayer>{};
  try {
    final reader = _Reader(data);
    while (!reader.done) {
      final (field, wire) = reader.tag();
      if (field == 3 && wire == 2) {
        final layer = _layer(reader.bytes());
        layers[layer.name] = layer;
      } else {
        reader.skip(wire);
      }
    }
  } on RangeError {
    // A cut-off tile draws what was read of it.
  }
  return layers;
}

MvtLayer _layer(_Reader reader) {
  var name = '';
  var extent = 4096;
  final keys = <String>[];
  final values = <Object?>[];
  final raw = <_Reader>[];
  while (!reader.done) {
    final (field, wire) = reader.tag();
    switch ((field, wire)) {
      case (1, 2):
        name = reader.string();
      case (2, 2):
        raw.add(reader.bytes());
      case (3, 2):
        keys.add(reader.string());
      case (4, 2):
        values.add(_value(reader.bytes()));
      case (5, 0):
        extent = reader.varint();
      default:
        reader.skip(wire);
    }
  }
  return MvtLayer(name, extent, [
    for (final feature in raw) _feature(feature, keys, values),
  ]);
}

Object? _value(_Reader reader) {
  Object? value;
  while (!reader.done) {
    final (field, wire) = reader.tag();
    switch ((field, wire)) {
      case (1, 2):
        value = reader.string();
      case (2, 5):
        value = reader.float32();
      case (3, 1):
        value = reader.float64();
      case (4, 0) || (5, 0):
        value = reader.varint();
      case (6, 0):
        value = _zigzag(reader.varint());
      case (7, 0):
        value = reader.varint() != 0;
      default:
        reader.skip(wire);
    }
  }
  return value;
}

MvtFeature _feature(_Reader reader, List<String> keys, List<Object?> values) {
  var type = MvtGeometry.unknown;
  var tags = const <int>[];
  var geometry = const <int>[];
  while (!reader.done) {
    final (field, wire) = reader.tag();
    switch ((field, wire)) {
      case (2, 2):
        tags = reader.packed();
      case (3, 0):
        type = MvtGeometry.values[reader.varint().clamp(0, 3)];
      case (4, 2):
        geometry = reader.packed();
      default:
        reader.skip(wire);
    }
  }
  final properties = <String, Object?>{};
  for (var i = 0; i + 1 < tags.length; i += 2) {
    if (tags[i] < keys.length && tags[i + 1] < values.length) {
      properties[keys[tags[i]]] = values[tags[i + 1]];
    }
  }
  return MvtFeature(type, properties, _parts(geometry));
}

/// The geometry's commands: MoveTo starts a part, LineTo extends it,
/// ClosePath ends a ring.
List<List<Offset>> _parts(List<int> commands) {
  final parts = <List<Offset>>[];
  var x = 0, y = 0, i = 0;
  List<Offset>? part;
  while (i < commands.length) {
    final command = commands[i] & 0x7, count = commands[i] >> 3;
    i++;
    if (command == 7) continue;
    for (var n = 0; n < count && i + 1 < commands.length; n++) {
      x += _zigzag(commands[i]);
      y += _zigzag(commands[i + 1]);
      i += 2;
      if (command == 1) {
        part = [];
        parts.add(part);
      }
      part?.add(Offset(x.toDouble(), y.toDouble()));
    }
  }
  return parts;
}

int _zigzag(int n) => (n >> 1) ^ -(n & 1);

class _Reader {
  _Reader(this._data, [this._at = 0, int? end]) : _end = end ?? _data.length;
  final Uint8List _data;
  int _at;
  final int _end;

  bool get done => _at >= _end;

  int varint() {
    var result = 0, shift = 0;
    while (true) {
      final byte = _data[_at++];
      result |= (byte & 0x7f) << shift;
      if (byte < 0x80) return result;
      shift += 7;
    }
  }

  (int, int) tag() {
    final key = varint();
    return (key >> 3, key & 0x7);
  }

  _Reader bytes() {
    final length = varint();
    final reader = _Reader(_data, _at, _at + length);
    _at += length;
    return reader;
  }

  String string() {
    final length = varint();
    final text = utf8.decode(
      Uint8List.sublistView(_data, _at, _at + length),
      allowMalformed: true,
    );
    _at += length;
    return text;
  }

  List<int> packed() {
    final inner = bytes();
    return [for (; !inner.done;) inner.varint()];
  }

  double float32() {
    final value = ByteData.sublistView(
      _data,
      _at,
      _at + 4,
    ).getFloat32(0, Endian.little);
    _at += 4;
    return value;
  }

  double float64() {
    final value = ByteData.sublistView(
      _data,
      _at,
      _at + 8,
    ).getFloat64(0, Endian.little);
    _at += 8;
    return value;
  }

  void skip(int wire) {
    switch (wire) {
      case 0:
        varint();
      case 1:
        _at += 8;
      case 2:
        _at += varint();
      case 5:
        _at += 4;
      default:
        throw RangeError('wire type $wire');
    }
  }
}
