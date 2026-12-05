// SPDX-License-Identifier: AGPL-3.0-only
//
// The editor's recipe as it's changed, with every landed change undoable,
// as the web's `Editor.svelte` keeps it. A slider or a drag changes the
// recipe live and lands once, when it's let go, so undo steps over a whole
// drag rather than each frame of it.

import 'package:signals_flutter/signals_flutter.dart';

import 'recipe.dart' as r;

enum EditorTab { crop, adjust, filters, trim }

/// The crop's aspect presets, the web's: null is free, and "Original" the
/// source's own shape.
const cropRatios = <(String, double?)>[
  ('Free', null),
  ('Original', -1),
  ('Square', 1),
  ('4:5', 4 / 5),
  ('5:4', 5 / 4),
  ('3:2', 3 / 2),
  ('2:3', 2 / 3),
  ('16:9', 16 / 9),
  ('9:16', 9 / 16),
];

class EditorState {
  EditorState({required this.video, r.Recipe saved = const r.Recipe()})
    : saved = saved,
      recipe = signal(saved),
      tab = signal(video ? EditorTab.trim : EditorTab.crop);

  final bool video;

  /// What the photo had when the editor opened.
  final r.Recipe saved;
  final Signal<r.Recipe> recipe;
  final _past = signal<List<r.Recipe>>(const []);
  final _future = signal<List<r.Recipe>>(const []);
  final Signal<EditorTab> tab;

  /// The crop preset picked: a ratio, -1 for the source's own, null free.
  final ratio = signal<double?>(null);

  /// Held to see the original.
  final comparing = signal(false);

  /// The source's size, once it's loaded; geometry waits for it.
  final source = signal<(int, int)?>(null);

  r.Recipe? _before;

  late final canUndo = computed(() => _past.value.isNotEmpty);
  late final canRedo = computed(() => _future.value.isNotEmpty);
  late final dirty = computed(() => !recipe.value.same(saved));

  /// Saving this would change nothing a viewer sees.
  late final unchanged = computed(
    () => video ? recipe.value.trim == null : !recipe.value.changesPixels,
  );

  /// A change made at once, as a button makes it.
  void change(r.Recipe next) => batch(() {
    _past.value = [..._past.value, recipe.value];
    _future.value = const [];
    recipe.value = next;
  });

  /// A change still under way, as a drag makes it.
  void live(r.Recipe next) {
    _before ??= recipe.value;
    recipe.value = next;
  }

  /// The change under way is let go: one step to undo.
  void land() {
    final before = _before;
    _before = null;
    if (before == null || before.same(recipe.value)) return;
    batch(() {
      _past.value = [..._past.value, before];
      _future.value = const [];
    });
  }

  void undo() {
    final past = _past.value;
    if (past.isEmpty) return;
    batch(() {
      _future.value = [recipe.value, ..._future.value];
      recipe.value = past.last;
      _past.value = past.sublist(0, past.length - 1);
    });
  }

  void redo() {
    final future = _future.value;
    if (future.isEmpty) return;
    batch(() {
      _past.value = [..._past.value, recipe.value];
      recipe.value = future.first;
      _future.value = future.sublist(1);
    });
  }

  double _pixelRatio(double value) {
    if (value != -1) return value;
    final size = source.value;
    return size == null ? 1 : size.$1 / size.$2;
  }

  /// Width over height in shares of the frame, for locking the crop box.
  double? get shape {
    final ratio = this.ratio.value;
    final size = source.value;
    if (ratio == null || size == null) return null;
    final (tw, th) = r.turned(recipe.value, size.$1, size.$2);
    return _pixelRatio(ratio) * th / tw;
  }

  bool inside(r.Crop crop) {
    final size = source.value;
    return size == null || r.inside(recipe.value, size.$1, size.$2, crop);
  }

  void pickRatio(double? value) {
    ratio.value = value;
    final size = source.value;
    if (size == null) return;
    final current = recipe.value;
    change(
      current.copyWith(
        crop: r.withRatio(
          current,
          size.$1,
          size.$2,
          current.crop ?? r.full,
          value == null ? null : _pixelRatio(value),
        ),
      ),
    );
  }

  /// Straightening shrinks the crop to keep it on the picture.
  void straighten(double degrees) {
    final current = recipe.value;
    final next = current.copyWith(straighten: degrees);
    final size = source.value;
    live(
      size == null
          ? next
          : next.copyWith(
              crop: r.fit(next, size.$1, size.$2, current.crop ?? r.full),
            ),
    );
  }

  void turn() => change(r.turnClockwise(recipe.value));

  void flip({bool vertical = false}) =>
      change(r.mirror(recipe.value, vertical: vertical));

  void resetGeometry() => batch(() {
    ratio.value = null;
    change(
      recipe.value.copyWith(
        rotate: 0,
        flipHorizontal: false,
        flipVertical: false,
        straighten: 0,
        crop: null,
      ),
    );
  });

  void adjust(String key, double value) => live(
    recipe.value.copyWith(
      adjustments: recipe.value.adjustments.withValue(key, value),
    ),
  );

  void pickFilter(r.EditFilter? filter) => change(
    recipe.value.copyWith(
      filter: filter?.id,
      adjustments: filter?.adjustments ?? r.neutral,
    ),
  );

  void setTrim(r.Trim? trim) => live(recipe.value.copyWith(trim: trim));
}
