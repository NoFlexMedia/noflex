// SPDX-License-Identifier: AGPL-3.0-only
//
// Settings → Playback → Music: how this device plays music. Everything here
// is per device (MusicSettings), as it's about this connection and these
// speakers.

import 'dart:async';

import 'package:material_ui/material_ui.dart';
import 'package:phosphor_icons/phosphor_icons.dart';
import 'package:signals_flutter/signals_flutter.dart';

import '../../../di.dart';
import '../../../graphql/__generated__/schema.schema.gql.dart';
import '../../../theme.dart';
import '../../../widgets/nf_chip.dart';
import '../../../widgets/nf_overlays.dart';
import '../../account/account_widgets.dart';
import '../engine/audio_chain.dart';
import '../engine/music_engine.dart';
import '../engine/usb_bit_perfect.dart';
import '../music_service.dart';
import '../music_settings.dart';
import 'eq_editor.dart';
import 'hidden_tracks.dart';

String? _qualityHint(GAudioQuality quality) => switch (quality) {
  GAudioQuality.ORIGINAL => 'The track’s own format',
  GAudioQuality.HIGH => 'Aims to sound like the original.',
  _ => null,
};

/// What the equalizer row says it's set to.
String eqSummary(EqSettings eq) {
  if (!eq.enabled) return 'Off';
  return eqPresets
          .where((preset) => preset.id == eq.preset)
          .firstOrNull
          ?.name ??
      'Custom';
}

class MusicSettingsPanel extends StatefulWidget {
  const MusicSettingsPanel({super.key});

  @override
  State<MusicSettingsPanel> createState() => _MusicSettingsPanelState();
}

class _MusicSettingsPanelState extends State<MusicSettingsPanel> {
  final _devices = signal<List<AudioOutput>>(const []);
  final _usb = signal<List<UsbBitPerfectOutput>>(const []);

  MusicSettings get _settings => getIt<MusicService>().settings;

  @override
  void initState() {
    super.initState();
    switch (outputSupport) {
      case OutputSupport.desktop:
        unawaited(_loadDevices());
      case OutputSupport.usbDac:
        unawaited(bitPerfectOutputs().then((found) => _usb.value = found));
      case OutputSupport.none:
        break;
    }
  }

  Future<void> _loadDevices() async {
    try {
      _devices.value = await getIt<MusicService>().outputDevices();
    } on Object {
      // The system's choice is still on offer.
    }
  }

  void _update(MusicPrefs Function(MusicPrefs prefs) change) =>
      _settings.update(change);

  void _output(OutputConfig Function(OutputConfig output) change) =>
      _update((prefs) => prefs.copyWith(output: change(prefs.output)));

  Future<void> _pickQuality(
    String title,
    GAudioQuality current,
    MusicPrefs Function(MusicPrefs prefs, GAudioQuality quality) apply,
  ) async {
    final choice = await pickOption<GAudioQuality>(
      title: title,
      selected: current,
      options: [
        for (final quality in qualityChoices)
          NfOption(
            quality,
            qualityLabel(quality),
            detail: _qualityHint(quality),
          ),
      ],
    );
    if (choice != null) _update((prefs) => apply(prefs, choice));
  }

  String _deviceName(String name) {
    if (name == 'auto') return 'System default';
    return _devices.value
            .where((device) => device.name == name)
            .firstOrNull
            ?.description ??
        name;
  }

  Future<void> _pickDevice(String current) async {
    if (_devices.value.isEmpty) await _loadDevices();
    final choice = await pickOption<String>(
      title: 'Output device',
      selected: current,
      options: [
        const NfOption('auto', 'System default'),
        for (final device in _devices.value)
          if (device.name != 'auto')
            NfOption(device.name, device.description, detail: device.name),
      ],
    );
    if (choice != null) _output((output) => _copy(output, device: choice));
  }

  @override
  Widget build(BuildContext context) => AccountPanel(
    icon: PhosphorIconsRegular.musicNotes,
    title: 'Music',
    detail: 'These stay on this device',
    child: SignalBuilder(
      builder: (context) {
        final prefs = _settings.prefs.value;
        final output = prefs.output;
        final fadesOff = !output.crossfades;
        final wifi = streamingQuality(prefs, unmetered: true);
        final mobile = streamingQuality(prefs, unmetered: false);
        return Column(
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: [
            _PickRow(
              title: 'Quality on Wi-Fi',
              selection: qualityLabel(wifi),
              value: output.bitPerfect
                  ? 'For bit-perfect output'
                  : qualityDetail(audioOptions(wifi)),
              onTap: output.bitPerfect
                  ? null
                  : () => _pickQuality(
                      'Quality on Wi-Fi',
                      wifi,
                      (prefs, quality) => prefs.copyWith(wifiQuality: quality),
                    ),
            ),
            _PickRow(
              title: 'Quality on mobile data',
              selection: qualityLabel(mobile),
              value: output.bitPerfect
                  ? 'For bit-perfect output'
                  : qualityDetail(audioOptions(mobile)),
              onTap: output.bitPerfect
                  ? null
                  : () => _pickQuality(
                      'Quality on mobile data',
                      mobile,
                      (prefs, quality) =>
                          prefs.copyWith(mobileQuality: quality),
                    ),
            ),
            _PickRow(
              title: 'Downloads',
              selection: qualityLabel(prefs.downloadQuality),
              value: qualityDetail(audioOptions(prefs.downloadQuality)),
              onTap: () => _pickQuality(
                'Download quality',
                prefs.downloadQuality,
                (prefs, quality) => prefs.copyWith(downloadQuality: quality),
              ),
            ),
            _PickRow(
              title: 'Keep recently played',
              value: cacheLabel(prefs.cacheBytes),
              onTap: () => unawaited(_pickCache(prefs.cacheBytes)),
            ),
            const Divider(height: 24),
            AccountToggle(
              title: 'Autoplay',
              detail:
                  'When a queue runs out, keep going with music like it. '
                  'Each queue can turn it off in Now playing.',
              value: prefs.autoplay,
              onChanged: (on) =>
                  _update((prefs) => prefs.copyWith(autoplay: on)),
            ),
            // Yours on every device, unlike the rest of the panel.
            _PickRow(
              title: 'Hidden tracks',
              value: 'What you’ve asked not to play, to play again',
              onTap: () => unawaited(openHiddenTracks()),
            ),
            const Divider(height: 24),
            AccountToggle(
              title: 'Sweet fades',
              detail: fadesOff
                  ? 'Off while output is ${output.bitPerfect ? 'bit-perfect' : 'exclusive'}: '
                        'a fade plays two tracks at once.'
                  : 'Blend one track into the next where they’d meet '
                        'abruptly. Albums meant to flow stay gapless.',
              value: prefs.sweetFades && !fadesOff,
              onChanged: fadesOff
                  ? null
                  : (on) => _update((prefs) => prefs.copyWith(sweetFades: on)),
            ),
            if (prefs.sweetFades && !fadesOff) ...[
              const SizedBox(height: 6),
              Text('Longest overlap', style: nfText(13.5, weight: 550)),
              const SizedBox(height: 8),
              Wrap(
                spacing: 6,
                runSpacing: 6,
                children: [
                  for (final ms in overlapChoicesMs)
                    NfChip(
                      '${ms ~/ 1000} s',
                      size: NfChipSize.regular,
                      selected: prefs.maxOverlapMs == ms,
                      onTap: () =>
                          _update((prefs) => prefs.copyWith(maxOverlapMs: ms)),
                    ),
                ],
              ),
            ],
            const Divider(height: 24),
            Text('Loudness leveling', style: nfText(14.5, weight: 550)),
            const SizedBox(height: 2),
            Text(
              output.bitPerfect
                  ? 'Off while output is bit-perfect.'
                  : 'Plays tracks at one level. Automatic keeps an album’s '
                        'quiet and loud songs as mastered while it plays in '
                        'order, and levels each track otherwise.',
              style: NfType.caption,
            ),
            const SizedBox(height: 8),
            Wrap(
              spacing: 6,
              runSpacing: 6,
              children: [
                for (final mode in LevelingMode.values)
                  NfChip(
                    levelingLabel(mode),
                    size: NfChipSize.regular,
                    selected: prefs.leveling == mode,
                    enabled: !output.bitPerfect,
                    onTap: () =>
                        _update((prefs) => prefs.copyWith(leveling: mode)),
                  ),
              ],
            ),
            const SizedBox(height: 10),
            _PickRow(
              title: 'Equalizer',
              value: output.bitPerfect
                  ? 'Off while output is bit-perfect'
                  : eqSummary(prefs.eq),
              onTap: () => unawaited(openEqualizer()),
            ),
            const Divider(height: 24),
            ..._outputRows(output),
            const Divider(height: 24),
            AccountToggle(
              title: 'Play music from your other devices',
              detail: 'This device shows in Connect while the app is open.',
              value: prefs.receive,
              onChanged: (on) =>
                  _update((prefs) => prefs.copyWith(receive: on)),
            ),
          ],
        );
      },
    ),
  );

  List<Widget> _outputRows(OutputConfig output) {
    const bitPerfectDetail =
        'Sends every sample as stored: asks for the original file, and turns '
        'off leveling, the equalizer and sweet fades.';
    switch (outputSupport) {
      case OutputSupport.desktop:
        return [
          _PickRow(
            title: 'Output device',
            value: _deviceName(output.device),
            onTap: () => unawaited(_pickDevice(output.device)),
          ),
          AccountToggle(
            title: 'Exclusive mode',
            detail:
                'Takes the device for NoFlex alone, so nothing else mixes '
                'in. Other apps go quiet while music plays.',
            value: output.exclusive,
            onChanged: (on) =>
                _output((output) => _copy(output, exclusive: on)),
          ),
          AccountToggle(
            title: 'Match sample rate',
            detail:
                'Opens the device at each track’s own rate rather than '
                'converting it. A change of rate can leave a short gap.',
            value: output.matchRate || output.bitPerfect,
            onChanged: output.bitPerfect
                ? null
                : (on) => _output((output) => _copy(output, matchRate: on)),
          ),
          AccountToggle(
            title: 'Bit-perfect',
            detail: bitPerfectDetail,
            value: output.bitPerfect,
            onChanged: (on) =>
                _output((output) => _copy(output, bitPerfect: on)),
          ),
        ];
      case OutputSupport.usbDac:
        final usb = _usb.value;
        if (usb.isEmpty && !output.bitPerfect) {
          return [
            Text('Bit-perfect output', style: nfText(14.5, weight: 550)),
            const SizedBox(height: 2),
            Text(
              'Plug in a USB DAC that plays bit-perfect (Android 14 and '
              'later) to send it music untouched.',
              style: NfType.caption,
            ),
          ];
        }
        return [
          AccountToggle(
            title: usb.isEmpty
                ? 'Bit-perfect to a USB DAC'
                : 'Bit-perfect to ${usb.first.name}',
            detail: bitPerfectDetail,
            value: output.bitPerfect,
            onChanged: (on) =>
                _output((output) => _copy(output, bitPerfect: on)),
          ),
        ];
      case OutputSupport.none:
        return [
          Text('Output', style: nfText(14.5, weight: 550)),
          const SizedBox(height: 2),
          Text(
            'iOS mixes all audio itself, so bit-perfect and exclusive output '
            'aren’t available here.',
            style: NfType.caption,
          ),
        ];
    }
  }
}

OutputConfig _copy(
  OutputConfig output, {
  String? device,
  bool? exclusive,
  bool? bitPerfect,
  bool? matchRate,
}) => OutputConfig(
  device: device ?? output.device,
  exclusive: exclusive ?? output.exclusive,
  bitPerfect: bitPerfect ?? output.bitPerfect,
  matchRate: matchRate ?? output.matchRate,
);

/// A setting that opens a picker: its name, what it's set to, and a caret.
extension on _MusicSettingsPanelState {
  /// How much recently streamed music stays on the device, to play again
  /// without the network.
  Future<void> _pickCache(int current) async {
    final choice = await pickOption<int>(
      title: 'Keep recently played',
      subtitle:
          'Tracks you’ve streamed play again from the device, '
          'oldest let go first.',
      selected: current,
      options: [
        for (final bytes in cacheChoicesBytes)
          NfOption(bytes, cacheLabel(bytes)),
      ],
    );
    if (choice != null) _update((prefs) => prefs.copyWith(cacheBytes: choice));
  }
}

class _PickRow extends StatelessWidget {
  const _PickRow({
    required this.title,
    required this.value,
    this.selection,
    this.onTap,
  });

  final String title;
  final String value;
  final String? selection;
  final VoidCallback? onTap;

  @override
  Widget build(BuildContext context) => InkWell(
    onTap: onTap,
    borderRadius: BorderRadius.circular(NfRadii.s),
    child: Padding(
      padding: const EdgeInsets.symmetric(vertical: 8),
      child: Row(
        children: [
          Expanded(
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.stretch,
              children: [
                Wrap(
                  spacing: 8,
                  alignment: WrapAlignment.spaceBetween,
                  crossAxisAlignment: WrapCrossAlignment.center,
                  children: [
                    Text(title, style: nfText(14.5, weight: 550)),
                    if (selection != null)
                      Text(selection!, style: NfType.small),
                  ],
                ),
                const SizedBox(height: 2),
                Text(value, style: NfType.caption),
              ],
            ),
          ),
          if (onTap != null) ...[
            const SizedBox(width: 6),
            const Icon(
              PhosphorIconsRegular.caretRight,
              size: 16,
              color: NfColors.text3,
            ),
          ],
        ],
      ),
    ),
  );
}
