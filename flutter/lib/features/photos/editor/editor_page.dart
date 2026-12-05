// SPDX-License-Identifier: AGPL-3.0-only
//
// The full-screen editor for one photo or video, as the web's
// `Editor.svelte`: crop, turn, flip and straighten, the adjustments and the
// filters for a still, a trim for a video. It draws the recipe live from the
// original's preview by the server's formulas; saving hands the recipe to
// the server, which renders the Edited picture the timeline then shows.

import 'dart:async';
import 'dart:ui' as ui;

import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:phosphor_icons/phosphor_icons.dart';
import 'package:signals_flutter/signals_flutter.dart';

import '../../../di.dart';
import '../../../graphql/__generated__/schema.schema.gql.dart';
import '../../../graphql/queries/__generated__/revert_photo_edit.req.gql.dart';
import '../../../graphql/queries/__generated__/save_photo_edit.req.gql.dart';
import '../../../graphql/queries/fragments/__generated__/photo_tile.data.gql.dart';
import '../../../layout/window.dart';
import '../../../services/graphql.dart';
import '../../../services/nav_service.dart';
import '../../../services/toast_service.dart';
import '../../../theme.dart';
import '../../../widgets/nf_button.dart';
import '../photo_details.dart';
import '../photo_tile.dart';
import 'crop_frame.dart';
import 'edit_canvas.dart';
import 'editor_state.dart';
import 'recipe.dart' as r;
import 'trim_bar.dart';

/// Edit [detail]; completes with the photo as saved or reverted, or null
/// when nothing was.
Future<GPhotoTile?> openPhotoEditor(PhotoDetail detail) =>
    getIt<NavService>().pushFullWindow<GPhotoTile>(EditorPage(detail: detail));

class EditorPage extends StatefulWidget {
  const EditorPage({super.key, required this.detail});
  final PhotoDetail detail;

  @override
  State<EditorPage> createState() => _EditorPageState();
}

class _EditorPageState extends State<EditorPage> {
  late final _video = widget.detail.media == GPhotoMedia.VIDEO;
  late final _state = EditorState(
    video: _video,
    saved: r.Recipe.fromServer(widget.detail.edit?.recipe),
  );
  final _image = signal<ui.Image?>(null);
  final _shader = signal<ui.FragmentShader?>(null);
  final _failure = signal<String?>(null);
  final _saving = signal(false);
  final _leaving = signal(false);

  @override
  void initState() {
    super.initState();
    if (!_video) unawaited(_load());
  }

  Future<void> _load() async {
    try {
      final program = await editProgram;
      final image = await loadEditSource(
        photoImage(widget.detail.originalPreviewUrl!),
      );
      if (!mounted) {
        image.dispose();
        return;
      }
      batch(() {
        _shader.value = program.fragmentShader();
        _image.value = image;
        _state.source.value = (image.width, image.height);
      });
    } on Object catch (error) {
      if (mounted) _failure.value = 'The picture didn’t load: $error';
    }
  }

  @override
  void dispose() {
    _image.peek()?.dispose();
    _shader.peek()?.dispose();
    super.dispose();
  }

  Future<void> _save() async {
    if (!_state.dirty.value ||
        (_state.unchanged.value && widget.detail.edit == null)) {
      Navigator.of(context).pop();
      return;
    }
    _saving.value = true;
    final result = await getIt<ToastService>().attempt(
      () => getIt<GraphqlService>().run(
        GSavePhotoEditReq(
          (b) => b.vars
            ..id = widget.detail.workId
            ..recipe = _state.recipe.value.toGraphql().toBuilder(),
        ),
      ),
    );
    if (!mounted) return;
    _saving.value = false;
    if (result != null) Navigator.of(context).pop(result.savePhotoEdit);
  }

  Future<void> _revert() async {
    final was = widget.detail.edit?.recipe;
    final workId = widget.detail.workId;
    _saving.value = true;
    final result = await getIt<ToastService>().attempt(
      () => getIt<GraphqlService>().run(
        GRevertPhotoEditReq((b) => b.vars.id = workId),
      ),
    );
    if (!mounted) return;
    _saving.value = false;
    if (result == null) return;
    Navigator.of(context).pop(result.revertPhotoEdit);
    if (was == null) return;
    getIt<ToastService>().show(
      _video ? 'The whole video is back.' : 'Back to the original.',
      actionLabel: 'Undo',
      action: () => unawaited(
        getIt<ToastService>().attempt(() async {
          await getIt<GraphqlService>().run(
            GSavePhotoEditReq(
              (b) => b.vars
                ..id = workId
                ..recipe = r.Recipe.fromServer(was).toGraphql().toBuilder(),
            ),
          );
          await photoDetails.read(workId);
          photoDetails.follow(workId);
        }),
      ),
    );
  }

  void _cancel() {
    if (_state.dirty.value && !_leaving.value) {
      _leaving.value = true;
      return;
    }
    Navigator.of(context).pop();
  }

  KeyEventResult _onKey(FocusNode _, KeyEvent event) {
    if (event is! KeyDownEvent) return KeyEventResult.ignored;
    final keys = HardwareKeyboard.instance;
    final mod = keys.isControlPressed || keys.isMetaPressed;
    final key = event.logicalKey;
    if (mod && key == LogicalKeyboardKey.keyZ) {
      keys.isShiftPressed ? _state.redo() : _state.undo();
    } else if (mod && key == LogicalKeyboardKey.keyY) {
      _state.redo();
    } else if (key == LogicalKeyboardKey.escape) {
      if (_leaving.value) {
        _leaving.value = false;
      } else {
        _cancel();
      }
    } else {
      return KeyEventResult.ignored;
    }
    return KeyEventResult.handled;
  }

  @override
  Widget build(BuildContext context) => PopScope(
    canPop: false,
    onPopInvokedWithResult: (didPop, _) {
      if (!didPop) _cancel();
    },
    child: Focus(
      autofocus: true,
      onKeyEvent: _onKey,
      child: Scaffold(
        backgroundColor: const Color(0xFF050506),
        body: SafeArea(
          child: Stack(
            children: [
              Column(
                children: [
                  _header(context),
                  Expanded(child: _stage()),
                  _Dock(state: _state, image: _image, shader: _shader),
                ],
              ),
              SignalBuilder(
                builder: (context) => _leaving.value
                    ? Align(
                        alignment: Alignment.topCenter,
                        child: Padding(
                          padding: const EdgeInsets.only(top: 62),
                          child: _LeaveBar(
                            onKeep: () => _leaving.value = false,
                            onDiscard: () => Navigator.of(context).pop(),
                          ),
                        ),
                      )
                    : const SizedBox.shrink(),
              ),
            ],
          ),
        ),
      ),
    ),
  );

  Widget _header(BuildContext context) => Padding(
    padding: const EdgeInsets.symmetric(horizontal: 8, vertical: 6),
    child: SignalBuilder(
      builder: (context) => Row(
        children: [
          NfIconButton(
            icon: PhosphorIconsRegular.x,
            label: 'Cancel',
            onPressed: _cancel,
          ),
          if (!context.windowClass.isCompact) ...[
            const SizedBox(width: 4),
            Text(_video ? 'Trim' : 'Edit', style: NfType.label),
            const SizedBox(width: 10),
          ],
          NfIconButton(
            icon: PhosphorIconsRegular.arrowUUpLeft,
            label: 'Undo',
            onPressed: _state.canUndo.value ? _state.undo : null,
          ),
          NfIconButton(
            icon: PhosphorIconsRegular.arrowUUpRight,
            label: 'Redo',
            onPressed: _state.canRedo.value ? _state.redo : null,
          ),
          if (!_video) _CompareButton(comparing: _state.comparing),
          const Spacer(),
          if (widget.detail.edit != null) ...[
            NfButton(
              label: _video ? 'Keep it all' : 'Revert to original',
              size: NfButtonSize.small,
              onPressed: _saving.value ? null : () => unawaited(_revert()),
            ),
            const SizedBox(width: 8),
          ],
          NfButton(
            label: 'Save',
            size: NfButtonSize.small,
            style: NfButtonStyle.primary,
            busy: _saving.value,
            onPressed: () => unawaited(_save()),
          ),
          const SizedBox(width: 4),
        ],
      ),
    ),
  );

  Widget _stage() => Padding(
    padding: context.windowClass.isCompact
        ? const EdgeInsets.fromLTRB(10, 4, 10, 10)
        : const EdgeInsets.fromLTRB(24, 8, 24, 16),
    child: SignalBuilder(
      builder: (context) {
        if (_failure.value case final failure?) {
          return Center(child: Text(failure, style: NfType.bodyMuted));
        }
        if (_video) {
          final detail = widget.detail;
          return TrimBar(
            url: detail.previewUrl ?? detail.originalUrl ?? '',
            poster: detail.posterUrl ?? detail.thumbUrl,
            trim: _state.recipe.value.trim,
            onChange: _state.setTrim,
            onCommit: _state.land,
          );
        }
        final image = _image.value;
        final shader = _shader.value;
        if (image == null || shader == null) {
          return const Center(child: CircularProgressIndicator());
        }
        final recipe = _state.recipe.value;
        final comparing = _state.comparing.value;
        final cropping = _state.tab.value == EditorTab.crop && !comparing;
        final uniforms = r.EditUniforms.of(
          recipe,
          image.width,
          image.height,
          wholeFrame: cropping,
          plain: comparing,
        );
        return LayoutBuilder(
          builder: (context, constraints) {
            final (w, h) = uniforms.size;
            final scale = [
              constraints.maxWidth / w,
              constraints.maxHeight / h,
            ].reduce((a, b) => a < b ? a : b);
            return Center(
              child: SizedBox(
                width: (w * scale).floorToDouble(),
                height: (h * scale).floorToDouble(),
                child: Stack(
                  fit: StackFit.expand,
                  children: [
                    CustomPaint(
                      painter: EditPainter(
                        shader: shader,
                        image: image,
                        uniforms: uniforms,
                      ),
                    ),
                    if (cropping)
                      CropFrame(
                        crop: recipe.crop ?? r.full,
                        shape: _state.shape,
                        valid: _state.inside,
                        onChange: (crop) =>
                            _state.live(recipe.copyWith(crop: crop)),
                        onCommit: _state.land,
                      ),
                    if (comparing)
                      Positioned(
                        top: 10,
                        left: 10,
                        child: Container(
                          padding: const EdgeInsets.symmetric(
                            horizontal: 10,
                            vertical: 4,
                          ),
                          decoration: BoxDecoration(
                            color: const Color(0x99000000),
                            borderRadius: BorderRadius.circular(NfRadii.pill),
                          ),
                          child: Text('Original', style: NfType.label),
                        ),
                      ),
                  ],
                ),
              ),
            );
          },
        );
      },
    ),
  );
}

/// Held to see the original.
class _CompareButton extends StatelessWidget {
  const _CompareButton({required this.comparing});
  final Signal<bool> comparing;

  @override
  Widget build(BuildContext context) => Tooltip(
    message: 'Hold to see the original',
    child: Semantics(
      button: true,
      label: 'Hold to see the original',
      child: Listener(
        onPointerDown: (_) => comparing.value = true,
        onPointerUp: (_) => comparing.value = false,
        onPointerCancel: (_) => comparing.value = false,
        child: SignalBuilder(
          builder: (context) => Container(
            width: 44,
            height: 44,
            decoration: BoxDecoration(
              shape: BoxShape.circle,
              color: comparing.value ? NfColors.surface3 : Colors.transparent,
            ),
            child: const Icon(PhosphorIconsRegular.eye, size: 20),
          ),
        ),
      ),
    ),
  );
}

class _LeaveBar extends StatelessWidget {
  const _LeaveBar({required this.onKeep, required this.onDiscard});
  final VoidCallback onKeep;
  final VoidCallback onDiscard;

  @override
  Widget build(BuildContext context) => Container(
    margin: const EdgeInsets.symmetric(horizontal: 16),
    padding: const EdgeInsets.symmetric(horizontal: 14, vertical: 10),
    decoration: BoxDecoration(
      color: NfColors.bgOverlay,
      borderRadius: BorderRadius.circular(NfRadii.m),
      border: Border.all(color: NfColors.lineStrong),
    ),
    child: Wrap(
      spacing: 10,
      runSpacing: 8,
      crossAxisAlignment: WrapCrossAlignment.center,
      alignment: WrapAlignment.center,
      children: [
        Text('Leave without saving your changes?', style: NfType.body),
        NfButton(
          label: 'Keep editing',
          size: NfButtonSize.small,
          onPressed: onKeep,
        ),
        NfButton(
          label: 'Discard',
          size: NfButtonSize.small,
          style: NfButtonStyle.danger,
          onPressed: onDiscard,
        ),
      ],
    ),
  );
}

class _Dock extends StatelessWidget {
  const _Dock({required this.state, required this.image, required this.shader});

  final EditorState state;
  final ReadonlySignal<ui.Image?> image;
  final ReadonlySignal<ui.FragmentShader?> shader;

  static const _tabs = [
    (EditorTab.crop, 'Crop', PhosphorIconsRegular.crop),
    (EditorTab.adjust, 'Adjust', PhosphorIconsRegular.slidersHorizontal),
    (EditorTab.filters, 'Filters', PhosphorIconsRegular.magicWand),
  ];

  @override
  Widget build(BuildContext context) {
    if (state.video) return const SizedBox.shrink();
    return Container(
      width: double.infinity,
      constraints: BoxConstraints(
        maxHeight: MediaQuery.sizeOf(context).height * 0.42,
      ),
      decoration: const BoxDecoration(
        color: NfColors.bgRaised,
        border: Border(top: BorderSide(color: NfColors.line)),
      ),
      child: SingleChildScrollView(
        padding: const EdgeInsets.fromLTRB(16, 12, 16, 16),
        child: SignalBuilder(
          builder: (context) {
            final tab = state.tab.value;
            return Column(
              children: [
                Wrap(
                  spacing: 6,
                  alignment: WrapAlignment.center,
                  children: [
                    for (final (id, label, icon) in _tabs)
                      _ToolTab(
                        label: label,
                        icon: icon,
                        on: tab == id,
                        onTap: () => state.tab.value = id,
                      ),
                  ],
                ),
                const SizedBox(height: 12),
                ConstrainedBox(
                  constraints: const BoxConstraints(maxWidth: 760),
                  child: switch (tab) {
                    EditorTab.crop => _CropTools(state: state),
                    EditorTab.adjust => _AdjustTools(state: state),
                    EditorTab.filters => _FilterTools(
                      state: state,
                      image: image.value,
                    ),
                    EditorTab.trim => const SizedBox.shrink(),
                  },
                ),
              ],
            );
          },
        ),
      ),
    );
  }
}

class _ToolTab extends StatelessWidget {
  const _ToolTab({
    required this.label,
    required this.icon,
    required this.on,
    required this.onTap,
  });

  final String label;
  final IconData icon;
  final bool on;
  final VoidCallback onTap;

  @override
  Widget build(BuildContext context) => Semantics(
    selected: on,
    button: true,
    child: Material(
      color: on ? NfColors.accent : Colors.transparent,
      shape: const StadiumBorder(),
      clipBehavior: Clip.antiAlias,
      child: InkWell(
        onTap: onTap,
        child: Padding(
          padding: const EdgeInsets.symmetric(horizontal: 14, vertical: 8),
          child: Row(
            mainAxisSize: MainAxisSize.min,
            children: [
              Icon(
                icon,
                size: 18,
                color: on ? NfColors.accentInk : NfColors.text2,
              ),
              const SizedBox(width: 8),
              Text(
                label,
                style: nfText(
                  14,
                  weight: 600,
                  color: on ? NfColors.accentInk : NfColors.text2,
                ),
              ),
            ],
          ),
        ),
      ),
    ),
  );
}

class _CropTools extends SignalWidget {
  const _CropTools({required this.state});
  final EditorState state;

  @override
  Widget build(BuildContext context) {
    final recipe = state.recipe.value;
    return Column(
      children: [
        Wrap(
          spacing: 8,
          runSpacing: 8,
          alignment: WrapAlignment.center,
          children: [
            NfButton(
              label: 'Rotate',
              size: NfButtonSize.small,
              icon: const Icon(PhosphorIconsRegular.arrowClockwise, size: 16),
              onPressed: state.turn,
            ),
            NfButton(
              label: 'Flip',
              size: NfButtonSize.small,
              icon: const Icon(PhosphorIconsRegular.flipHorizontal, size: 16),
              onPressed: state.flip,
            ),
            NfButton(
              label: 'Flip vertically',
              size: NfButtonSize.small,
              icon: const Icon(PhosphorIconsRegular.flipVertical, size: 16),
              onPressed: () => state.flip(vertical: true),
            ),
            NfButton(
              label: 'Reset',
              size: NfButtonSize.small,
              icon: const Icon(
                PhosphorIconsRegular.arrowCounterClockwise,
                size: 16,
              ),
              onPressed: recipe.geometryChanged ? state.resetGeometry : null,
            ),
          ],
        ),
        const SizedBox(height: 12),
        SingleChildScrollView(
          scrollDirection: Axis.horizontal,
          child: Row(
            children: [
              for (final (label, value) in cropRatios)
                Padding(
                  padding: const EdgeInsets.symmetric(horizontal: 3),
                  child: NfChoiceChip(
                    label: label,
                    selected: state.ratio.value == value,
                    onTap: () => state.pickRatio(value),
                  ),
                ),
            ],
          ),
        ),
        const SizedBox(height: 8),
        AdjustSlider(
          label: 'Straighten',
          value: recipe.straighten,
          min: -r.maxStraighten,
          max: r.maxStraighten,
          scale: 1,
          unit: '°',
          onChanged: state.straighten,
          onCommit: state.land,
        ),
      ],
    );
  }
}

class _AdjustTools extends SignalWidget {
  const _AdjustTools({required this.state});
  final EditorState state;

  @override
  Widget build(BuildContext context) {
    final adjustments = state.recipe.value.adjustments;
    return LayoutBuilder(
      builder: (context, constraints) {
        final columns = (constraints.maxWidth / 240).floor().clamp(1, 3);
        final width = (constraints.maxWidth - (columns - 1) * 28) / columns;
        return Wrap(
          spacing: 28,
          runSpacing: 4,
          children: [
            for (final (key, label) in r.adjustmentLabels)
              SizedBox(
                width: width,
                child: AdjustSlider(
                  label: label,
                  value: adjustments[key],
                  onChanged: (value) => state.adjust(key, value),
                  onCommit: state.land,
                ),
              ),
          ],
        );
      },
    );
  }
}

/// Each filter's swatch is the photo drawn with it, small.
class _FilterTools extends SignalWidget {
  const _FilterTools({required this.state, required this.image});
  final EditorState state;
  final ui.Image? image;

  @override
  Widget build(BuildContext context) {
    final recipe = state.recipe.value;
    final geometry = recipe.copyWith(adjustments: r.neutral);
    return SingleChildScrollView(
      scrollDirection: Axis.horizontal,
      child: Row(
        children: [
          for (final filter in <r.EditFilter?>[null, ...r.editFilters])
            Padding(
              padding: const EdgeInsets.symmetric(horizontal: 6),
              child: _Swatch(
                label: filter?.label ?? 'None',
                on: recipe.filter == filter?.id,
                image: image,
                recipe: geometry.copyWith(
                  adjustments: filter?.adjustments ?? r.neutral,
                ),
                onTap: () => state.pickFilter(filter),
              ),
            ),
        ],
      ),
    );
  }
}

class _Swatch extends StatefulWidget {
  const _Swatch({
    required this.label,
    required this.on,
    required this.image,
    required this.recipe,
    required this.onTap,
  });

  final String label;
  final bool on;
  final ui.Image? image;
  final r.Recipe recipe;
  final VoidCallback onTap;

  @override
  State<_Swatch> createState() => _SwatchState();
}

class _SwatchState extends State<_Swatch> {
  final _shader = signal<ui.FragmentShader?>(null);

  @override
  void initState() {
    super.initState();
    unawaited(
      editProgram.then((program) {
        if (mounted) _shader.value = program.fragmentShader();
      }),
    );
  }

  @override
  void dispose() {
    _shader.peek()?.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) => Semantics(
    button: true,
    selected: widget.on,
    label: widget.label,
    excludeSemantics: true,
    child: GestureDetector(
      onTap: widget.onTap,
      child: Column(
        children: [
          AnimatedContainer(
            duration: NfMotion.fast,
            width: 76,
            height: 76,
            padding: const EdgeInsets.all(2),
            decoration: BoxDecoration(
              borderRadius: BorderRadius.circular(14),
              border: Border.all(
                color: widget.on ? NfColors.accent : Colors.transparent,
                width: 2,
              ),
            ),
            child: ClipRRect(
              borderRadius: BorderRadius.circular(11),
              child: ColoredBox(
                color: NfColors.surface2,
                child: SignalBuilder(
                  builder: (context) {
                    final shader = _shader.value;
                    final image = widget.image;
                    if (shader == null || image == null) {
                      return const SizedBox.expand();
                    }
                    final uniforms = r.EditUniforms.of(
                      widget.recipe,
                      image.width,
                      image.height,
                    );
                    final (w, h) = uniforms.size;
                    return FittedBox(
                      fit: BoxFit.cover,
                      clipBehavior: Clip.hardEdge,
                      child: SizedBox(
                        width: w.toDouble(),
                        height: h.toDouble(),
                        child: CustomPaint(
                          painter: EditPainter(
                            shader: shader,
                            image: image,
                            uniforms: uniforms,
                          ),
                        ),
                      ),
                    );
                  },
                ),
              ),
            ),
          ),
          const SizedBox(height: 6),
          Text(
            widget.label,
            style: nfText(
              12.5,
              weight: 600,
              color: widget.on ? NfColors.text : NfColors.text2,
            ),
          ),
        ],
      ),
    ),
  );
}

/// One adjustment from [min] to [max] around 0, as the web's
/// `AdjustSlider.svelte`: [onChanged] follows the drag, [onCommit] lands it,
/// and a double tap or the reset button puts it back to 0.
class AdjustSlider extends StatelessWidget {
  const AdjustSlider({
    super.key,
    required this.label,
    required this.value,
    required this.onChanged,
    required this.onCommit,
    this.min = -1,
    this.max = 1,
    this.scale = 100,
    this.unit = '',
  });

  final String label;
  final double value;
  final double min;
  final double max;

  /// What the value is shown multiplied by.
  final double scale;
  final String unit;
  final ValueChanged<double> onChanged;
  final VoidCallback onCommit;

  void _reset() {
    if (value == 0) return;
    onChanged(0);
    onCommit();
  }

  @override
  Widget build(BuildContext context) {
    final shown = (value * scale * 10).round() / 10;
    final changed = value != 0;
    final text = shown == shown.roundToDouble()
        ? shown.toStringAsFixed(0)
        : shown.toStringAsFixed(1);
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        SizedBox(
          height: 32,
          child: Row(
            children: [
              Expanded(
                child: Text(
                  label,
                  style: nfText(
                    13.5,
                    color: changed ? NfColors.text : NfColors.text2,
                  ),
                ),
              ),
              Text(
                '${shown > 0 ? '+' : ''}$text$unit',
                style: nfText(
                  13,
                  color: changed ? NfColors.accent : NfColors.text3,
                ).copyWith(fontFeatures: NfType.tabular),
              ),
              Opacity(
                opacity: changed ? 1 : 0,
                child: NfIconButton(
                  icon: PhosphorIconsRegular.arrowCounterClockwise,
                  label: 'Reset ${label.toLowerCase()}',
                  size: 32,
                  iconSize: 16,
                  showTooltip: false,
                  onPressed: changed ? _reset : null,
                ),
              ),
            ],
          ),
        ),
        GestureDetector(
          onDoubleTap: _reset,
          child: SliderTheme(
            data: SliderTheme.of(context).copyWith(
              trackHeight: 4,
              activeTrackColor: NfColors.accent,
              inactiveTrackColor: NfColors.surface3,
              thumbColor: NfColors.text,
              overlayShape: SliderComponentShape.noOverlay,
              thumbShape: const RoundSliderThumbShape(enabledThumbRadius: 8),
              trackShape: const _CenterTrack(),
            ),
            child: Slider(
              value: value.clamp(min, max),
              min: min,
              max: max,
              onChanged: onChanged,
              onChangeEnd: (_) => onCommit(),
              semanticFormatterCallback: (_) => '$text$unit',
            ),
          ),
        ),
      ],
    );
  }
}

/// The track fills from the middle, where nothing changes, toward the value.
class _CenterTrack extends SliderTrackShape with BaseSliderTrackShape {
  const _CenterTrack();

  @override
  void paint(
    PaintingContext context,
    Offset offset, {
    required RenderBox parentBox,
    required SliderThemeData sliderTheme,
    required Animation<double> enableAnimation,
    required Offset thumbCenter,
    Offset? secondaryOffset,
    bool isEnabled = false,
    bool isDiscrete = false,
    required TextDirection textDirection,
  }) {
    final rect = getPreferredRect(
      parentBox: parentBox,
      offset: offset,
      sliderTheme: sliderTheme,
      isEnabled: isEnabled,
      isDiscrete: isDiscrete,
    );
    final radius = Radius.circular(rect.height / 2);
    final canvas = context.canvas
      ..drawRRect(
        RRect.fromRectAndRadius(rect, radius),
        Paint()..color = sliderTheme.inactiveTrackColor ?? NfColors.surface3,
      );
    final middle = rect.center.dx;
    final from = thumbCenter.dx < middle ? thumbCenter.dx : middle;
    final to = thumbCenter.dx < middle ? middle : thumbCenter.dx;
    canvas.drawRRect(
      RRect.fromLTRBR(from, rect.top, to, rect.bottom, radius),
      Paint()..color = sliderTheme.activeTrackColor ?? NfColors.accent,
    );
  }
}
