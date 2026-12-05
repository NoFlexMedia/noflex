// SPDX-License-Identifier: AGPL-3.0-only
//
// An album's activity and comments, oldest at the top, with a box for
// commenting on the album, as the web's `AlbumPanel.svelte`: beside the
// album with room, in a sheet on a phone. Entries by others since the viewer
// last looked are marked new.

import 'dart:async';

import 'package:flutter/material.dart';
import 'package:phosphor_icons/phosphor_icons.dart';
import 'package:signals_flutter/signals_flutter.dart';

import '../../../di.dart';
import '../../../graphql/__generated__/schema.schema.gql.dart';
import '../../../graphql/queries/fragments/__generated__/album_activity_fields.data.gql.dart';
import '../../../services/session.dart';
import '../../../theme.dart';
import '../../../utils/format.dart';
import '../../../widgets/nf_state.dart';
import '../albums_page.dart' show ThumbSquare;
import 'album_social.dart';
import 'photo_thread.dart';

class AlbumPanel extends StatefulWidget {
  const AlbumPanel({
    super.key,
    required this.social,
    required this.onOpen,
    this.since,
    this.heading = true,
  });

  final AlbumSocial social;

  /// What counts as new is after this.
  final DateTime? since;

  /// Show a photo an entry is about.
  final void Function(String workId) onOpen;
  final bool heading;

  @override
  State<AlbumPanel> createState() => _AlbumPanelState();
}

class _AlbumPanelState extends State<AlbumPanel> {
  final _scroll = ScrollController();
  late final void Function() _stop;

  @override
  void initState() {
    super.initState();
    // The newest is at the bottom, by the box.
    _stop = effect(() {
      widget.social.feed.data.value?.length;
      WidgetsBinding.instance.addPostFrameCallback((_) {
        if (_scroll.hasClients) {
          _scroll.jumpTo(_scroll.position.maxScrollExtent);
        }
      });
    });
  }

  @override
  void dispose() {
    _stop();
    _scroll.dispose();
    super.dispose();
  }

  static String _said(GAlbumActivityFields entry, String? me) {
    final who = entry.actor?.id == me ? 'You' : entry.actor?.name ?? 'Someone';
    final count = entry.itemCount;
    return switch (entry.kind) {
      GAlbumActivityKind.ADDED =>
        '$who added $count ${count == 1 ? 'photo' : 'photos'}',
      GAlbumActivityKind.JOINED => '$who joined',
      GAlbumActivityKind.LEFT => '$who left',
      GAlbumActivityKind.LIKED =>
        '$who liked ${count > 0 ? 'a photo' : 'the album'}',
      _ => '',
    };
  }

  @override
  Widget build(BuildContext context) {
    final social = widget.social;
    final me = getIt<SessionService>().viewer.value?.id;
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        if (widget.heading) ...[
          Text('Activity', style: NfType.sectionTitle),
          const SizedBox(height: 10),
        ],
        LikedBy(thread: social.album),
        Expanded(
          child: SignalBuilder(
            builder: (context) {
              final feed = social.feed.data.value;
              if (feed == null) {
                if (social.feed.error.value case final error?) {
                  return NfState.error(
                    title: 'The activity couldn’t load',
                    message: error.toString(),
                    retry: social.feed.refetch,
                  );
                }
                return const NfSkeletonRows(count: 5, height: 44);
              }
              if (feed.isEmpty) {
                return const NfState(
                  icon: PhosphorIconsRegular.chatsCircle,
                  title: 'Nothing yet',
                  message:
                      'Photos added, likes and comments show here for '
                      'everyone in the album.',
                );
              }
              final entries = feed.reversed.toList();
              final since = widget.since;
              final firstNew = since == null
                  ? null
                  : entries
                        .where(
                          (entry) =>
                              entry.actor?.id != me && entry.at.isAfter(since),
                        )
                        .firstOrNull
                        ?.id;
              return ListView(
                controller: _scroll,
                padding: const EdgeInsets.symmetric(vertical: 4),
                children: [
                  for (final entry in entries) ...[
                    if (entry.id == firstNew) const _NewMark(),
                    Padding(
                      padding: const EdgeInsets.only(bottom: 16),
                      child: entry.comment != null
                          ? CommentView(
                              comment: entry.comment!,
                              onDelete: () =>
                                  unawaited(deleteComment(entry.comment!)),
                              about: entry.items.isEmpty
                                  ? null
                                  : _About(
                                      item: entry.items.first,
                                      onOpen: widget.onOpen,
                                    ),
                            )
                          : _Event(
                              said: _said(entry, me),
                              entry: entry,
                              onOpen: widget.onOpen,
                            ),
                    ),
                  ],
                ],
              );
            },
          ),
        ),
        const SizedBox(height: 12),
        Composer(
          onSend: social.album.send,
          busy: social.album.sending,
          placeholder: 'Comment on the album',
        ),
      ],
    );
  }
}

class _NewMark extends StatelessWidget {
  const _NewMark();

  @override
  Widget build(BuildContext context) => Padding(
    padding: const EdgeInsets.only(bottom: 16),
    child: Semantics(
      label: 'New since you last looked',
      child: Row(
        children: [
          const Expanded(child: Divider(color: NfColors.accentSoft)),
          Padding(
            padding: const EdgeInsets.symmetric(horizontal: 10),
            child: Text(
              'NEW',
              style: nfText(11, weight: 700, color: NfColors.accent),
            ),
          ),
          const Expanded(child: Divider(color: NfColors.accentSoft)),
        ],
      ),
    ),
  );
}

class _Event extends StatelessWidget {
  const _Event({required this.said, required this.entry, required this.onOpen});
  final String said;
  final GAlbumActivityFields entry;
  final void Function(String workId) onOpen;

  @override
  Widget build(BuildContext context) {
    final liked = entry.kind == GAlbumActivityKind.LIKED;
    return Row(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        SizedBox(
          width: 30,
          height: 30,
          child: Center(
            child: liked
                ? const Icon(
                    PhosphorIconsFill.heart,
                    size: 12,
                    color: NfColors.danger,
                  )
                : Container(
                    width: 6,
                    height: 6,
                    decoration: const BoxDecoration(
                      color: NfColors.text3,
                      shape: BoxShape.circle,
                    ),
                  ),
          ),
        ),
        const SizedBox(width: 10),
        Expanded(
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              Padding(
                padding: const EdgeInsets.only(top: 6),
                child: Text.rich(
                  TextSpan(
                    children: [
                      TextSpan(text: '$said  '),
                      TextSpan(text: ago(entry.at), style: NfType.caption),
                    ],
                  ),
                  style: nfText(13.5, color: NfColors.text2),
                ),
              ),
              if (entry.items.isNotEmpty) ...[
                const SizedBox(height: 8),
                Wrap(
                  spacing: 4,
                  runSpacing: 4,
                  children: [
                    for (final item in entry.items)
                      Semantics(
                        button: true,
                        label: 'Show this photo',
                        child: GestureDetector(
                          onTap: () => onOpen(item.workId),
                          child: SizedBox.square(
                            dimension: 52,
                            child: ThumbSquare(
                              thumbUrl: item.thumbUrl,
                              thumbhash: item.thumbhash,
                              radius: NfRadii.xs,
                            ),
                          ),
                        ),
                      ),
                  ],
                ),
              ],
            ],
          ),
        ),
      ],
    );
  }
}

/// The photo a comment is about.
class _About extends StatelessWidget {
  const _About({required this.item, required this.onOpen});
  final GAlbumActivityFields_items item;
  final void Function(String workId) onOpen;

  @override
  Widget build(BuildContext context) => Semantics(
    button: true,
    label: 'Show the photo it’s about',
    child: GestureDetector(
      onTap: () => onOpen(item.workId),
      child: Row(
        mainAxisSize: MainAxisSize.min,
        children: [
          SizedBox.square(
            dimension: 40,
            child: ThumbSquare(
              thumbUrl: item.thumbUrl,
              thumbhash: item.thumbhash,
              radius: NfRadii.xs,
            ),
          ),
          const SizedBox(width: 8),
          Text('on a photo', style: NfType.caption),
        ],
      ),
    ),
  );
}
