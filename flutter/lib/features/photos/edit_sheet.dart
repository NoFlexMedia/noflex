// SPDX-License-Identifier: AGPL-3.0-only
//
// Correcting when and where photos were taken, as the web's
// `EditDialog.svelte`. One photo is set to a moment on its own clock;
// several move together by the same amount. Either way each keeps its own
// time zone, so the change goes as a shift.

import 'dart:async';

import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:intl/intl.dart';
import 'package:signals_flutter/signals_flutter.dart';

import '../../di.dart';
import '../../services/nav_service.dart';
import '../../services/toast_service.dart';
import '../../theme.dart';
import '../../widgets/nf_button.dart';
import '../../widgets/nf_field.dart';
import 'photo_actions.dart' as act;
import 'photo_models.dart';

Future<List<RemotePhoto>?> openEditSheet(
  List<RemotePhoto> photos, {
  (double, double)? location,
}) => getIt<NavService>().openSheet<List<RemotePhoto>>(
  (context) => _EditSheet(photos: photos, location: location),
);

/// A photo's own wall-clock time: where it was taken when the camera said,
/// else this device's.
DateTime wallClockOf(RemotePhoto photo) {
  final offset = photo.takenOffsetMinutes;
  if (offset == null) return photo.takenAt.toLocal();
  final at = photo.takenAt.toUtc().add(Duration(minutes: offset));
  // Read as a plain clock reading, not a moment.
  return DateTime(at.year, at.month, at.day, at.hour, at.minute, at.second);
}

/// Minutes from [before] to [after], both clock readings.
int shiftBetween(DateTime before, DateTime after) {
  DateTime plain(DateTime at) =>
      DateTime.utc(at.year, at.month, at.day, at.hour, at.minute);
  return plain(after).difference(plain(before)).inMinutes;
}

enum _Place { keep, set, clear }

class _EditSheet extends StatefulWidget {
  const _EditSheet({required this.photos, this.location});

  final List<RemotePhoto> photos;
  final (double, double)? location;

  @override
  State<_EditSheet> createState() => _EditSheetState();
}

class _EditSheetState extends State<_EditSheet> {
  late final bool _one = widget.photos.length == 1;
  late final DateTime _was = wallClockOf(widget.photos.first);
  late final _when = signal(_was);
  final _days = TextEditingController(text: '0');
  final _hours = TextEditingController(text: '0');
  final _place = signal(_Place.keep);
  late final _latitude = TextEditingController(
    text: widget.location?.$1.toString() ?? '',
  );
  late final _longitude = TextEditingController(
    text: widget.location?.$2.toString() ?? '',
  );
  final _saving = signal(false);
  final _error = signal<String?>(null);

  @override
  void dispose() {
    _days.dispose();
    _hours.dispose();
    _latitude.dispose();
    _longitude.dispose();
    super.dispose();
  }

  Future<void> _pickDate() async {
    final now = _when.value;
    final date = await showDatePicker(
      context: context,
      initialDate: now,
      firstDate: DateTime(1826),
      lastDate: DateTime.now().add(const Duration(days: 366)),
    );
    if (date == null) return;
    _when.value = DateTime(
      date.year,
      date.month,
      date.day,
      now.hour,
      now.minute,
    );
  }

  Future<void> _pickTime() async {
    final now = _when.value;
    final time = await showTimePicker(
      context: context,
      initialTime: TimeOfDay.fromDateTime(now),
    );
    if (time == null) return;
    _when.value = DateTime(
      now.year,
      now.month,
      now.day,
      time.hour,
      time.minute,
    );
  }

  Future<void> _save() async {
    final shift = _one
        ? shiftBetween(_was, _when.value)
        : (int.tryParse(_days.text.trim()) ?? 0) * 1440 +
              (int.tryParse(_hours.text.trim()) ?? 0) * 60;
    (double, double)? location;
    if (_place.value == _Place.set) {
      final lat = double.tryParse(_latitude.text.trim());
      final lon = double.tryParse(_longitude.text.trim());
      if (lat == null || lon == null || lat.abs() > 90 || lon.abs() > 180) {
        _error.value =
            'Latitude goes from −90 to 90, and longitude from −180 to 180.';
        return;
      }
      location = (lat, lon);
    }
    final clear = _place.value == _Place.clear;
    if (shift == 0 && location == null && !clear) {
      Navigator.of(context).pop();
      return;
    }
    _saving.value = true;
    final count = widget.photos.length;
    final saved = await getIt<ToastService>().attempt(
      () => act.edit(
        [for (final photo in widget.photos) photo.workId],
        shiftMinutes: shift == 0 ? null : shift,
        location: location,
        clearLocation: clear,
      ),
      success: _one ? 'Photo updated' : '$count photos updated',
    );
    if (!mounted) return;
    _saving.value = false;
    if (saved != null) Navigator.of(context).pop(saved);
  }

  @override
  Widget build(BuildContext context) => SingleChildScrollView(
    padding: EdgeInsets.fromLTRB(
      22,
      20,
      22,
      22 + MediaQuery.viewInsetsOf(context).bottom,
    ),
    child: SignalBuilder(
      builder: (context) {
        final when = _when.value;
        final offset = widget.photos.first.takenOffsetMinutes;
        return Column(
          mainAxisSize: MainAxisSize.min,
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: [
            Text(
              _one
                  ? 'Edit date and place'
                  : 'Edit ${widget.photos.length} photos',
              style: NfType.sectionTitle,
            ),
            const SizedBox(height: 4),
            Text(
              _one
                  ? 'The time is where it was taken.'
                  : 'Each moves by the same amount, keeping its own time '
                        'zone.',
              style: NfType.small,
            ),
            const SizedBox(height: 18),
            if (_one) ...[
              Text('Taken', style: NfType.label),
              const SizedBox(height: 8),
              Wrap(
                spacing: 8,
                runSpacing: 8,
                crossAxisAlignment: WrapCrossAlignment.center,
                children: [
                  NfButton(
                    label: DateFormat.yMMMEd().format(when),
                    size: NfButtonSize.small,
                    onPressed: () => unawaited(_pickDate()),
                  ),
                  NfButton(
                    label: DateFormat.jm().format(when),
                    size: NfButtonSize.small,
                    onPressed: () => unawaited(_pickTime()),
                  ),
                  if (offset != null)
                    Text(_offsetText(offset), style: NfType.caption),
                ],
              ),
            ] else ...[
              Text('Move by', style: NfType.label),
              const SizedBox(height: 8),
              Row(
                children: [
                  Expanded(
                    child: NfField(
                      controller: _days,
                      label: 'Days',
                      keyboardType: const TextInputType.numberWithOptions(
                        signed: true,
                      ),
                      inputFormatters: [
                        FilteringTextInputFormatter.allow(RegExp(r'^-?\d*')),
                      ],
                    ),
                  ),
                  const SizedBox(width: 12),
                  Expanded(
                    child: NfField(
                      controller: _hours,
                      label: 'Hours',
                      keyboardType: const TextInputType.numberWithOptions(
                        signed: true,
                      ),
                      inputFormatters: [
                        FilteringTextInputFormatter.allow(RegExp(r'^-?\d*')),
                      ],
                    ),
                  ),
                ],
              ),
            ],
            const SizedBox(height: 18),
            Text('Place', style: NfType.label),
            const SizedBox(height: 8),
            Wrap(
              spacing: 6,
              children: [
                for (final (place, label) in const [
                  (_Place.keep, 'Keep'),
                  (_Place.set, 'Set'),
                  (_Place.clear, 'Remove'),
                ])
                  NfChoiceChip(
                    label: label,
                    selected: _place.value == place,
                    onTap: () => _place.value = place,
                  ),
              ],
            ),
            if (_place.value == _Place.set) ...[
              const SizedBox(height: 12),
              Row(
                children: [
                  Expanded(
                    child: NfField(
                      controller: _latitude,
                      label: 'Latitude',
                      keyboardType: const TextInputType.numberWithOptions(
                        signed: true,
                        decimal: true,
                      ),
                    ),
                  ),
                  const SizedBox(width: 12),
                  Expanded(
                    child: NfField(
                      controller: _longitude,
                      label: 'Longitude',
                      keyboardType: const TextInputType.numberWithOptions(
                        signed: true,
                        decimal: true,
                      ),
                    ),
                  ),
                ],
              ),
            ],
            if (_error.value case final error?) ...[
              const SizedBox(height: 10),
              Text(error, style: nfText(13, color: NfColors.danger)),
            ],
            const SizedBox(height: 20),
            Row(
              mainAxisAlignment: MainAxisAlignment.end,
              children: [
                NfButton(
                  label: 'Cancel',
                  style: NfButtonStyle.ghost,
                  onPressed: () => Navigator.of(context).pop(),
                ),
                const SizedBox(width: 10),
                NfButton(
                  label: 'Save',
                  style: NfButtonStyle.primary,
                  busy: _saving.value,
                  onPressed: () => unawaited(_save()),
                ),
              ],
            ),
          ],
        );
      },
    ),
  );
}

String _offsetText(int minutes) {
  final sign = minutes < 0 ? '−' : '+';
  final abs = minutes.abs();
  return 'UTC$sign${(abs ~/ 60).toString().padLeft(2, '0')}:'
      '${(abs % 60).toString().padLeft(2, '0')}';
}
