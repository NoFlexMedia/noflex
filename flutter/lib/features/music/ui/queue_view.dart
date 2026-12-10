// SPDX-License-Identifier: AGPL-3.0-only
//
// The queue: what played above a quiet divider, the track playing, then
// what's next: the listener's own additions under "Playing next", the rest
// under "From …". Rows drag to reorder and swipe away; Clear empties a
// section, the source's to its end past what's loaded. Save as playlist
// keeps the whole queue.

import 'dart:async';

import 'package:material_ui/material_ui.dart';
import 'package:phosphor_icons/phosphor_icons.dart';
import 'package:signals_flutter/signals_flutter.dart';

import '../../../di.dart';
import '../../../graphql/__generated__/schema.schema.gql.dart';
import '../../../theme.dart';
import '../../../services/nav_service.dart';
import '../../../services/toast_service.dart';
import '../../../utils/format.dart';
import '../../../widgets/nf_button.dart';
import '../../../widgets/nf_chip.dart';
import '../music_models.dart';
import '../music_service.dart';
import 'music_menu.dart';
import 'music_playlists.dart';
import 'music_widgets.dart';
import 'track_row.dart';

/// Where an item moved from [from] to [to] of [section] goes: after the item
/// before it, or after [lead] (what precedes the section) at its top. [to]
/// counts the section without the item, as `onReorderItem` gives it.
int? afterItemFor(List<QueueEntry> section, int from, int to, {int? lead}) {
  final rest = [...section]..removeAt(from);
  final at = to.clamp(0, rest.length);
  return at == 0 ? lead : rest[at - 1].itemId;
}

class QueueView extends StatelessWidget {
  const QueueView({super.key});

  @override
  Widget build(BuildContext context) => SignalBuilder(
    builder: (context) {
      final music = getIt<MusicService>();
      final queue = music.queue.value;
      if (queue == null) return const SizedBox.shrink();
      final sections = queueSections(
        queue.withCurrent(music.currentItemId.value ?? -1),
      );
      final current = sections.current;
      final next = sections.playingNext;
      final rest = sections.fromSource;
      return CustomScrollView(
        slivers: [
          // A queue kept here while the server is away has nowhere to go.
          if (queue.length > 0 && !queue.local)
            const SliverToBoxAdapter(
              child: Align(
                alignment: Alignment.centerRight,
                child: _SaveQueue(),
              ),
            ),
          if (sections.played.isNotEmpty) ...[
            SliverList.builder(
              itemCount: sections.played.length,
              itemBuilder: (context, index) => Opacity(
                opacity: 0.45,
                child: _Row(entry: sections.played[index]),
              ),
            ),
            const SliverToBoxAdapter(
              child: Divider(height: 18, indent: 12, endIndent: 12),
            ),
          ],
          if (current != null)
            SliverToBoxAdapter(child: _Row(entry: current, current: true)),
          if (next.isNotEmpty) ...[
            SliverToBoxAdapter(
              child: _Heading(
                'Playing next',
                onClear: () => unawaited(
                  music.removeAll([for (final e in next) e.itemId]),
                ),
              ),
            ),
            _Section(entries: next, lead: current?.itemId),
          ],
          if (rest.isNotEmpty) ...[
            SliverToBoxAdapter(
              child: _Heading(
                'From ${queue.title}',
                onClear: () =>
                    unawaited(getIt<ToastService>().attempt(music.clearSource)),
              ),
            ),
            _Section(
              entries: rest,
              lead: next.isNotEmpty ? next.last.itemId : current?.itemId,
            ),
          ],
          if (next.isEmpty && rest.isEmpty)
            SliverToBoxAdapter(
              child: Padding(
                padding: const EdgeInsets.all(28),
                child: Text(
                  'Nothing after this. Add tracks with Play next or Add to '
                  'queue from any track’s menu.',
                  textAlign: TextAlign.center,
                  style: NfType.small,
                ),
              ),
            ),
          const SliverToBoxAdapter(child: SizedBox(height: 48)),
        ],
      );
    },
  );
}

class _Section extends StatelessWidget {
  const _Section({required this.entries, this.lead});
  final List<QueueEntry> entries;
  final int? lead;

  @override
  Widget build(BuildContext context) {
    final music = getIt<MusicService>();
    return SliverReorderableList(
      itemCount: entries.length,
      proxyDecorator: _lifted,
      onReorderItem: (from, to) {
        final moving = entries[from];
        unawaited(
          music.move(
            moving.itemId,
            afterItemFor(entries, from, to, lead: lead),
          ),
        );
      },
      itemBuilder: (context, index) {
        final entry = entries[index];
        return Dismissible(
          key: ValueKey(entry.itemId),
          direction: DismissDirection.endToStart,
          background: Container(
            alignment: Alignment.centerRight,
            padding: const EdgeInsets.only(right: 22),
            color: NfColors.dangerSoft,
            child: const Icon(
              PhosphorIconsRegular.trash,
              color: NfColors.danger,
              size: 20,
            ),
          ),
          onDismissed: (_) => unawaited(music.remove(entry.itemId)),
          child: _Row(
            entry: entry,
            handle: ReorderableDragStartListener(
              index: index,
              child: const Padding(
                padding: EdgeInsets.all(10),
                child: Icon(
                  PhosphorIconsRegular.dotsSixVertical,
                  size: 18,
                  color: NfColors.text3,
                ),
              ),
            ),
          ),
        );
      },
    );
  }
}

/// A row picked up to move lifts off the list: a touch larger, on a raised
/// surface with a shadow under it, settling back as it's dropped.
Widget _lifted(Widget child, int index, Animation<double> animation) =>
    AnimatedBuilder(
      animation: animation,
      builder: (context, child) {
        final still = MediaQuery.disableAnimationsOf(context);
        final t = still ? 1.0 : NfMotion.easeOut.transform(animation.value);
        return Transform.scale(
          scale: 1 + 0.03 * t,
          child: Material(
            color: Color.lerp(Colors.transparent, NfColors.bgRaised, t),
            elevation: 10 * t,
            shadowColor: Colors.black,
            borderRadius: BorderRadius.circular(NfRadii.s),
            clipBehavior: Clip.antiAlias,
            child: child,
          ),
        );
      },
      child: child,
    );

class _Heading extends StatelessWidget {
  const _Heading(this.title, {required this.onClear});
  final String title;
  final VoidCallback onClear;

  @override
  Widget build(BuildContext context) => Padding(
    padding: const EdgeInsets.fromLTRB(16, 18, 8, 4),
    child: Row(
      children: [
        Expanded(
          child: Text(
            title,
            maxLines: 1,
            overflow: TextOverflow.ellipsis,
            style: nfText(14, weight: 650, color: NfColors.text2),
          ),
        ),
        TextButton(
          onPressed: onClear,
          child: Text(
            'Clear',
            style: nfText(13, weight: 600, color: NfColors.text2),
          ),
        ),
      ],
    ),
  );
}

class _Row extends StatelessWidget {
  const _Row({required this.entry, this.current = false, this.handle});
  final QueueEntry entry;
  final bool current;
  final Widget? handle;

  @override
  Widget build(BuildContext context) {
    final track = entry.track;
    if (track == null) {
      return const SizedBox.shrink();
    }
    final music = getIt<MusicService>();
    return SignalBuilder(
      builder: (context) => _body(track, music, hidden: !playsThrough(entry)),
    );
  }

  Widget _body(MusicTrack track, MusicService music, {required bool hidden}) {
    return Material(
      type: MaterialType.transparency,
      child: InkWell(
        onTap: current ? null : () => unawaited(music.skipTo(entry.itemId)),
        onLongPress: () => unawaited(openMusicMenu(track.work, track: track)),
        child: Padding(
          padding: const EdgeInsets.fromLTRB(12, 6, 4, 6),
          child: Row(
            children: [
              Stack(
                alignment: Alignment.center,
                children: [
                  Opacity(
                    opacity: hidden ? hiddenArtOpacity : 1,
                    child: MusicArt(
                      work: track.work,
                      size: 42,
                      radius: NfRadii.xs,
                    ),
                  ),
                  if (current)
                    Container(
                      width: 42,
                      height: 42,
                      decoration: BoxDecoration(
                        color: NfColors.bgOverlay,
                        borderRadius: BorderRadius.circular(NfRadii.xs),
                      ),
                      alignment: Alignment.center,
                      child: SignalBuilder(
                        builder: (context) =>
                            PlayingGlyph(playing: music.playing.value),
                      ),
                    ),
                ],
              ),
              const SizedBox(width: 12),
              Expanded(
                child: Column(
                  crossAxisAlignment: CrossAxisAlignment.start,
                  children: [
                    Text(
                      track.title,
                      maxLines: 1,
                      overflow: TextOverflow.ellipsis,
                      style: nfText(
                        14,
                        weight: 600,
                        color: current
                            ? NfColors.accent
                            : hidden
                            ? NfColors.text3
                            : NfColors.text,
                      ),
                    ),
                    Text(
                      track.artistCredit,
                      maxLines: 1,
                      overflow: TextOverflow.ellipsis,
                      style: NfType.caption,
                    ),
                  ],
                ),
              ),
              if (entry.origin == GQueueOrigin.DJ ||
                  entry.origin == GQueueOrigin.AUTOPLAY)
                Padding(
                  padding: const EdgeInsets.only(right: 8),
                  child: NfChip(
                    entry.origin == GQueueOrigin.DJ ? 'DJ' : 'Autoplay',
                    icon: entry.origin == GQueueOrigin.DJ
                        ? PhosphorIconsRegular.headphones
                        : PhosphorIconsRegular.infinity,
                    look: NfChipLook.outline,
                  ),
                ),
              if (hidden) ...[const HiddenMark(), const SizedBox(width: 8)],
              if (track.durationMs > 0)
                Text(
                  timecode(track.durationMs),
                  style: nfText(
                    12.5,
                    color: NfColors.text3,
                    features: NfType.tabular,
                  ),
                ),
              ?handle,
              if (handle == null) const SizedBox(width: 12),
            ],
          ),
        ),
      ),
    );
  }
}

/// Keeps the whole queue, in order, as a new playlist named after its
/// source unless the listener names it otherwise.
class _SaveQueue extends StatelessWidget {
  const _SaveQueue();

  Future<void> _save() async {
    final music = getIt<MusicService>();
    final title = await promptText(
      title: 'Save as playlist',
      label: 'Name',
      hint: 'Everything in the queue, in this order',
      action: 'Save',
      initial: music.queue.peek()?.title ?? '',
    );
    if (title == null) return;
    final id = await getIt<ToastService>().attempt(
      () => music.saveQueueAsPlaylist(title),
    );
    if (id == null) return;
    getIt<ToastService>().show(
      'Saved as “$title”',
      kind: ToastKind.success,
      actionLabel: 'View',
      action: () {
        rootNavigatorKey.currentState?.popUntil((route) => route.isFirst);
        unawaited(getIt<NavService>().push<void>(MusicPlaylistPage(id: id)));
      },
    );
  }

  @override
  Widget build(BuildContext context) => Padding(
    padding: const EdgeInsets.only(top: 4, right: 4),
    child: NfButton(
      label: 'Save as playlist',
      size: NfButtonSize.small,
      style: NfButtonStyle.ghost,
      icon: const Icon(PhosphorIconsRegular.floppyDisk, size: 15),
      onPressed: () => unawaited(_save()),
    ),
  );
}
