// SPDX-License-Identifier: AGPL-3.0-only
//
// How a request's or a problem report's status reads as a chip: a port of
// lib/ts/status.ts, held to the same cases by test/status_chip_test.dart
// reading lib/status-cases.json. Change both together.

import 'package:flutter/widgets.dart';
import 'package:phosphor_icons/phosphor_icons.dart';

/// A chip's colour, from the shared tokens (DESIGN.md, Chips and badges).
enum ChipTone { neutral, progress, success, warning, danger }

/// A status as a chip: [short] for compact chips on cards and in lists,
/// [label] for regular ones and for assistive tech, a tone, a Phosphor icon by
/// its kebab-case name, and a download's [progress] for the meter.
@immutable
class StatusChipData {
  const StatusChipData(
    this.short,
    this.label,
    this.tone,
    this.icon, {
    this.progress,
  });

  final String short;
  final String label;
  final ChipTone tone;
  final String icon;
  final double? progress;

  IconData get iconData => chipIcons[icon] ?? PhosphorIconsRegular.circleDashed;
}

const _request = {
  'PENDING': StatusChipData(
    'Pending',
    'Pending approval',
    ChipTone.warning,
    'hourglass',
  ),
  'APPROVED': StatusChipData(
    'Approved',
    'Approved',
    ChipTone.progress,
    'check',
  ),
  // Handed to the service, which looks when it's due: to the viewer, it's
  // being looked for.
  'SUBMITTED': StatusChipData(
    'Searching',
    'Searching',
    ChipTone.progress,
    'magnifying-glass',
  ),
  'SEARCHING': StatusChipData(
    'Searching',
    'Searching',
    ChipTone.progress,
    'magnifying-glass',
  ),
  'AWAITING_RELEASE': StatusChipData(
    'Unreleased',
    'Waiting for release',
    ChipTone.warning,
    'calendar-blank',
  ),
  'QUEUED': StatusChipData('Queued', 'Queued', ChipTone.progress, 'queue'),
  'DOWNLOADING': StatusChipData(
    'Downloading',
    'Downloading',
    ChipTone.progress,
    'download-simple',
  ),
  'IMPORTING': StatusChipData(
    'Importing',
    'Importing',
    ChipTone.progress,
    'tray-arrow-down',
  ),
  'PARTIALLY_AVAILABLE': StatusChipData(
    'Partly available',
    'Partly available',
    ChipTone.success,
    'circle-half',
  ),
  'AVAILABLE': StatusChipData(
    'Available',
    'Available',
    ChipTone.success,
    'check-circle',
  ),
  'FAILED': StatusChipData(
    'Failed',
    'Failed',
    ChipTone.danger,
    'warning-circle',
  ),
  'REJECTED': StatusChipData(
    'Rejected',
    'Rejected',
    ChipTone.danger,
    'prohibit',
  ),
  'CANCELLED': StatusChipData(
    'Cancelled',
    'Cancelled',
    ChipTone.neutral,
    'x-circle',
  ),
};

const _report = {
  'OPEN': StatusChipData('Open', 'Open', ChipTone.warning, 'flag'),
  'RESOLVED': StatusChipData(
    'Resolved',
    'Resolved',
    ChipTone.success,
    'check-circle',
  ),
};

StatusChipData _unknown(String status) =>
    StatusChipData(status, status, ChipTone.neutral, 'circle-dashed');

/// A request's chip by its status's name (`GRequestStatus.name`). A download
/// with progress reads "Downloading 40%", and "40%" beside its icon and meter
/// where it's compact, so a narrow card cuts nothing that moves; never 100%
/// until it is.
StatusChipData requestChip(String status, {double? progress}) {
  final entry = _request[status] ?? _unknown(status);
  if (status != 'DOWNLOADING' || progress == null) return entry;
  final clamped = progress.clamp(0.0, 1.0);
  final percent = '${(clamped * 100).floor()}%';
  return StatusChipData(
    percent,
    '${entry.label} $percent',
    entry.tone,
    entry.icon,
    progress: clamped,
  );
}

/// A problem report's chip by its status's name.
StatusChipData reportChip(String status) => _report[status] ?? _unknown(status);

/// The icons the table names.
const chipIcons = {
  'calendar-blank': PhosphorIconsRegular.calendarBlank,
  'check': PhosphorIconsRegular.check,
  'check-circle': PhosphorIconsRegular.checkCircle,
  'circle-dashed': PhosphorIconsRegular.circleDashed,
  'circle-half': PhosphorIconsRegular.circleHalf,
  'download-simple': PhosphorIconsRegular.downloadSimple,
  'flag': PhosphorIconsRegular.flag,
  'hourglass': PhosphorIconsRegular.hourglass,
  'magnifying-glass': PhosphorIconsRegular.magnifyingGlass,
  'prohibit': PhosphorIconsRegular.prohibit,
  'queue': PhosphorIconsRegular.queue,
  'tray-arrow-down': PhosphorIconsRegular.trayArrowDown,
  'warning-circle': PhosphorIconsRegular.warningCircle,
  'x-circle': PhosphorIconsRegular.xCircle,
};
