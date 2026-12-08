// SPDX-License-Identifier: AGPL-3.0-only

import 'package:material_ui/material_ui.dart';
import 'package:phosphor_icons/phosphor_icons.dart';
import 'package:signals_flutter/signals_flutter.dart';

import '../../di.dart';
import '../../theme.dart';
import '../../utils/format.dart';
import '../../widgets/nf_button.dart';
import '../../widgets/nf_state.dart';
import 'backup/upload_queue.dart';
import 'photos_service.dart';

/// How files picked here or shared from another app are going: sent of all,
/// what failed, and the quota when it stopped them.
class UploadTray extends SignalWidget {
  const UploadTray({super.key, this.queue});

  /// The library's own uploads unless given another (the Locked Folder's).
  final UploadQueue? queue;

  @override
  Widget build(BuildContext context) {
    final queue = this.queue ?? getIt<PhotosService>().uploads;
    final items = queue.items.value;
    if (items.isEmpty) return const SizedBox.shrink();
    final summary = UploadSummary.of(items);
    final halted = queue.halted.value;
    final busy = queue.busy.value;
    // In the library, but not in the album they were sent into: apart from
    // what didn't upload at all.
    final notAdded = summary.notAdded;
    final title = halted != null
        ? 'Your Photos storage is full'
        : busy
        ? 'Uploading ${summary.done + summary.skipped + summary.failed + 1} '
              'of ${summary.total}'
        : summary.failed > 0
        ? '${summary.failed} couldn’t be uploaded'
        : notAdded > 0
        ? '$notAdded couldn’t be added to the album'
        : 'Uploaded ${summary.done} of ${summary.total}';
    final detail =
        halted ??
        [
          if (summary.bytes > 0)
            '${summary.sentBytes > 0 ? bytes(summary.sentBytes) : '0 B'} of ${bytes(summary.bytes)}',
          if (summary.skipped > 0) '${summary.skipped} already there',
          if (summary.restored > 0)
            '${summary.restored} ${summary.restored == 1 ? 'original' : 'originals'} restored',
          if (!busy && summary.failed > 0) ...[
            items
                    .firstWhere((item) => item.status == UploadStatus.failed)
                    .error ??
                '',
            if (notAdded > 0) '$notAdded not added to the album',
          ] else if (!busy && notAdded > 0)
            'In your library, not the album: '
                '${items.firstWhere((item) => item.albumError != null).albumError}',
        ].join(' · ');
    final problem =
        halted != null || (!busy && (summary.failed + notAdded) > 0);
    return SafeArea(
      top: false,
      child: Container(
        margin: const EdgeInsets.all(12),
        padding: const EdgeInsets.fromLTRB(16, 12, 8, 12),
        decoration: BoxDecoration(
          color: NfColors.bgRaised,
          borderRadius: BorderRadius.circular(NfRadii.l),
          border: Border.all(color: NfColors.lineStrong),
        ),
        child: Column(
          mainAxisSize: MainAxisSize.min,
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: [
            Row(
              children: [
                Icon(
                  problem
                      ? PhosphorIconsRegular.warningCircle
                      : busy
                      ? PhosphorIconsRegular.cloudArrowUp
                      : PhosphorIconsRegular.checkCircle,
                  size: 20,
                  color: halted != null ? NfColors.warning : NfColors.text2,
                ),
                const SizedBox(width: 12),
                Expanded(
                  child: Column(
                    crossAxisAlignment: CrossAxisAlignment.start,
                    children: [
                      Text(title, style: NfType.label),
                      if (detail.isNotEmpty)
                        Text(
                          detail,
                          style: NfType.caption,
                          maxLines: 2,
                          overflow: TextOverflow.ellipsis,
                        ),
                    ],
                  ),
                ),
                if (problem)
                  NfButton(
                    label: 'Retry',
                    size: NfButtonSize.small,
                    onPressed: queue.retry,
                  ),
                if (busy)
                  NfIconButton(
                    icon: PhosphorIconsRegular.x,
                    label: 'Stop uploading',
                    onPressed: queue.cancel,
                  )
                else
                  NfIconButton(
                    icon: PhosphorIconsRegular.x,
                    label: 'Dismiss',
                    onPressed: queue.clear,
                  ),
              ],
            ),
            if (busy && halted == null && summary.bytes > 0) ...[
              const SizedBox(height: 10),
              Padding(
                padding: const EdgeInsets.only(right: 8),
                child: NfProgressBar(value: summary.sentBytes / summary.bytes),
              ),
            ],
          ],
        ),
      ),
    );
  }
}
