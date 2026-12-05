// SPDX-License-Identifier: AGPL-3.0-only
//
// The pieces of an album's likes and comments: a heart with its count, one
// comment, the box for writing one, and a photo's comments beside it in the
// viewer, as the web's `components/photos/social/`.

import 'dart:async';

import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:intl/intl.dart';
import 'package:phosphor_icons/phosphor_icons.dart';
import 'package:signals_flutter/signals_flutter.dart';

import '../../../di.dart';
import '../../../graphql/queries/fragments/__generated__/album_comment_fields.data.gql.dart';
import '../../../services/session.dart';
import '../../../theme.dart';
import '../../../utils/format.dart';
import '../../../widgets/nf_button.dart';
import '../../../widgets/nf_state.dart';
import 'album_social.dart';

String? get _me => getIt<SessionService>().viewer.value?.id;

/// A heart with its count for [thread]; [solid] on a page, plain over a
/// photo.
class LikeButton extends StatelessWidget {
  const LikeButton({
    super.key,
    required this.thread,
    this.solid = false,
    this.color = NfColors.text,
  });

  final AlbumThread thread;
  final bool solid;
  final Color color;

  @override
  Widget build(BuildContext context) => SignalBuilder(
    builder: (context) {
      final likes = thread.likes.value;
      final liked = likes?.liked ?? false;
      final label = likes != null && likes.count > 0
          ? 'Liked by ${likedBy(likes, _me)}'
          : 'Like';
      final still = MediaQuery.disableAnimationsOf(context);
      return Tooltip(
        message: label,
        child: Semantics(
          button: true,
          toggled: liked,
          label: liked ? 'Unlike. $label' : 'Like. $label',
          excludeSemantics: true,
          child: Opacity(
            opacity: likes == null ? 0.5 : 1,
            child: Material(
              color: solid ? NfColors.surface2 : Colors.transparent,
              shape: const StadiumBorder(),
              clipBehavior: Clip.antiAlias,
              child: InkWell(
                onTap: likes == null
                    ? null
                    : () => unawaited(thread.toggleLike()),
                child: Container(
                  height: 44,
                  constraints: const BoxConstraints(minWidth: 44),
                  padding: const EdgeInsets.symmetric(horizontal: 10),
                  alignment: Alignment.center,
                  child: Row(
                    mainAxisSize: MainAxisSize.min,
                    children: [
                      TweenAnimationBuilder<double>(
                        key: ValueKey(liked),
                        tween: Tween(begin: liked && !still ? 0.6 : 1, end: 1),
                        duration: const Duration(milliseconds: 420),
                        curve: NfMotion.spring,
                        builder: (context, scale, child) =>
                            Transform.scale(scale: scale, child: child),
                        child: Icon(
                          liked
                              ? PhosphorIconsFill.heart
                              : PhosphorIconsRegular.heart,
                          size: 20,
                          color: liked ? NfColors.danger : color,
                        ),
                      ),
                      if (likes != null && likes.count > 0) ...[
                        const SizedBox(width: 6),
                        Text(
                          '${likes.count}',
                          style: nfText(
                            14,
                            weight: 600,
                            color: liked ? NfColors.danger : color,
                          ).copyWith(fontFeatures: NfType.tabular),
                        ),
                      ],
                    ],
                  ),
                ),
              ),
            ),
          ),
        ),
      );
    },
  );
}

/// "Liked by you and Ana", with its heart.
class LikedBy extends StatelessWidget {
  const LikedBy({super.key, required this.thread});
  final AlbumThread thread;

  @override
  Widget build(BuildContext context) => SignalBuilder(
    builder: (context) {
      final likes = thread.likes.value;
      if (likes == null || likes.count == 0) return const SizedBox.shrink();
      return Padding(
        padding: const EdgeInsets.only(bottom: 8),
        child: Row(
          children: [
            const Icon(
              PhosphorIconsFill.heart,
              size: 15,
              color: NfColors.danger,
            ),
            const SizedBox(width: 6),
            Expanded(
              child: Text(
                'Liked by ${likedBy(likes, _me)}',
                style: NfType.small,
              ),
            ),
          ],
        ),
      );
    },
  );
}

/// One comment; [about] sits above its text, for what it's about.
class CommentView extends StatelessWidget {
  const CommentView({
    super.key,
    required this.comment,
    this.onDelete,
    this.about,
  });

  final GAlbumCommentFields comment;
  final VoidCallback? onDelete;
  final Widget? about;

  @override
  Widget build(BuildContext context) {
    final name = comment.author?.name ?? 'Someone';
    return Row(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        Avatar(name: name, mine: comment.mine),
        const SizedBox(width: 10),
        Expanded(
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              Wrap(
                spacing: 8,
                crossAxisAlignment: WrapCrossAlignment.center,
                children: [
                  Text(
                    comment.mine ? 'You' : name,
                    style: nfText(13.5, weight: 650),
                  ),
                  if (comment.formerMember)
                    Container(
                      padding: const EdgeInsets.symmetric(
                        horizontal: 7,
                        vertical: 1,
                      ),
                      decoration: BoxDecoration(
                        color: NfColors.surface2,
                        borderRadius: BorderRadius.circular(NfRadii.pill),
                      ),
                      child: Text(
                        'Former member',
                        style: nfText(11, weight: 600, color: NfColors.text3),
                      ),
                    ),
                  Tooltip(
                    message: DateFormat.yMMMd().add_jm().format(
                      comment.at.toLocal(),
                    ),
                    child: Text(ago(comment.at), style: NfType.caption),
                  ),
                ],
              ),
              if (about != null) ...[const SizedBox(height: 3), about!],
              const SizedBox(height: 3),
              SelectableText(comment.body, style: nfText(14.5, height: 1.45)),
            ],
          ),
        ),
        if (comment.canDelete && onDelete != null)
          NfIconButton(
            icon: PhosphorIconsRegular.trash,
            label: 'Delete comment',
            size: 32,
            iconSize: 16,
            color: NfColors.text3,
            onPressed: onDelete,
          ),
      ],
    );
  }
}

class Avatar extends StatelessWidget {
  const Avatar({super.key, required this.name, this.mine = false});
  final String name;
  final bool mine;

  @override
  Widget build(BuildContext context) => Container(
    width: 30,
    height: 30,
    alignment: Alignment.center,
    decoration: BoxDecoration(
      shape: BoxShape.circle,
      color: mine ? NfColors.surface3 : null,
      gradient: mine
          ? null
          : const LinearGradient(colors: [NfColors.accent, Color(0xFF8DE2C5)]),
    ),
    child: Text(
      name.isEmpty ? '?' : name.characters.first.toUpperCase(),
      style: nfText(
        11.5,
        weight: 700,
        color: mine ? NfColors.text : NfColors.accentInk,
      ),
    ),
  );
}

/// A comment box: Enter sends, Shift+Enter starts a new line. [onSend]
/// says whether it went; what was typed stays if not.
class Composer extends StatefulWidget {
  const Composer({
    super.key,
    required this.onSend,
    required this.busy,
    this.placeholder = 'Add a comment',
  });

  final Future<bool> Function(String body) onSend;
  final ReadonlySignal<bool> busy;
  final String placeholder;

  @override
  State<Composer> createState() => _ComposerState();
}

class _ComposerState extends State<Composer> {
  final _text = TextEditingController();
  final _focus = FocusNode();
  final _length = signal(0);
  final _blank = signal(true);

  @override
  void initState() {
    super.initState();
    _text.addListener(() {
      _length.value = _text.text.characters.length;
      _blank.value = _text.text.trim().isEmpty;
    });
    _focus.onKeyEvent = (node, event) {
      if (event is KeyDownEvent &&
          event.logicalKey == LogicalKeyboardKey.enter &&
          !HardwareKeyboard.instance.isShiftPressed) {
        unawaited(_submit());
        return KeyEventResult.handled;
      }
      return KeyEventResult.ignored;
    };
  }

  @override
  void dispose() {
    _text.dispose();
    _focus.dispose();
    super.dispose();
  }

  bool get _ready =>
      !_blank.value && _length.value <= maxComment && !widget.busy.value;

  Future<void> _submit() async {
    if (!_ready) return;
    if (await widget.onSend(_text.text.trim())) _text.clear();
    if (mounted) _focus.requestFocus();
  }

  @override
  Widget build(BuildContext context) => Container(
    padding: const EdgeInsets.fromLTRB(14, 4, 6, 4),
    decoration: BoxDecoration(
      color: NfColors.surface2,
      borderRadius: BorderRadius.circular(NfRadii.l),
      border: Border.all(color: NfColors.line),
    ),
    child: SignalBuilder(
      builder: (context) {
        final left = maxComment - _length.value;
        final ready = _ready;
        return Row(
          crossAxisAlignment: CrossAxisAlignment.end,
          children: [
            Expanded(
              child: TextField(
                controller: _text,
                focusNode: _focus,
                minLines: 1,
                maxLines: 5,
                maxLength: maxComment,
                textCapitalization: TextCapitalization.sentences,
                style: NfType.body,
                decoration: InputDecoration(
                  hintText: widget.placeholder,
                  border: InputBorder.none,
                  counterText: '',
                  isDense: true,
                  contentPadding: const EdgeInsets.symmetric(vertical: 10),
                ),
              ),
            ),
            if (left < 200)
              Padding(
                padding: const EdgeInsets.only(bottom: 12, left: 6),
                child: Text(
                  '$left',
                  style: nfText(
                    12,
                    color: left < 0 ? NfColors.danger : NfColors.text3,
                  ),
                ),
              ),
            const SizedBox(width: 6),
            Padding(
              padding: const EdgeInsets.only(bottom: 2),
              child: widget.busy.value
                  ? const SizedBox(
                      width: 36,
                      height: 36,
                      child: Padding(
                        padding: EdgeInsets.all(10),
                        child: CircularProgressIndicator(strokeWidth: 2),
                      ),
                    )
                  : NfIconButton(
                      icon: PhosphorIconsFill.paperPlaneRight,
                      label: 'Send',
                      size: 36,
                      iconSize: 18,
                      color: ready ? NfColors.accentInk : NfColors.text3,
                      background: ready ? NfColors.accent : Colors.transparent,
                      onPressed: ready ? () => unawaited(_submit()) : null,
                    ),
            ),
          ],
        );
      },
    ),
  );
}

/// The comments on one photo in an album, newest at the bottom by the box.
class PhotoThread extends StatefulWidget {
  const PhotoThread({super.key, required this.thread});
  final AlbumThread thread;

  @override
  State<PhotoThread> createState() => _PhotoThreadState();
}

class _PhotoThreadState extends State<PhotoThread> {
  final _scroll = ScrollController();
  late void Function() _stop;

  @override
  void initState() {
    super.initState();
    _follow();
  }

  @override
  void didUpdateWidget(PhotoThread old) {
    super.didUpdateWidget(old);
    if (!identical(old.thread, widget.thread)) {
      _stop();
      _follow();
    }
  }

  /// Newest at the bottom, by the box: keep it in view as they come.
  void _follow() {
    _stop = effect(() {
      widget.thread.comments.value?.length;
      WidgetsBinding.instance.addPostFrameCallback((_) {
        if (!_scroll.hasClients) return;
        unawaited(
          _scroll.animateTo(
            _scroll.position.maxScrollExtent,
            duration: NfMotion.base,
            curve: NfMotion.easeOut,
          ),
        );
      });
    });
  }

  @override
  void dispose() {
    _stop();
    _scroll.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final thread = widget.thread;
    return Padding(
      padding: EdgeInsets.fromLTRB(
        18,
        16,
        18,
        18 + MediaQuery.viewInsetsOf(context).bottom,
      ),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          Text('Comments', style: NfType.sectionTitle),
          const SizedBox(height: 10),
          LikedBy(thread: thread),
          Expanded(
            child: SignalBuilder(
              builder: (context) {
                final comments = thread.comments.value;
                if (comments == null) {
                  if (thread.error.value case final error?) {
                    return NfState.error(
                      title: 'The comments couldn’t load',
                      message: error,
                      retry: () => unawaited(thread.load()),
                    );
                  }
                  return const NfSkeletonRows(count: 3, height: 44);
                }
                if (comments.isEmpty) {
                  return const NfState(
                    icon: PhosphorIconsRegular.chatCircle,
                    title: 'No comments yet',
                    message:
                        'Everyone in the album sees what you say about this '
                        'photo.',
                  );
                }
                return ListView.separated(
                  controller: _scroll,
                  itemCount: comments.length,
                  separatorBuilder: (_, _) => const SizedBox(height: 16),
                  itemBuilder: (context, index) => CommentView(
                    comment: comments[index],
                    onDelete: () => unawaited(thread.remove(comments[index])),
                  ),
                );
              },
            ),
          ),
          const SizedBox(height: 12),
          Composer(
            onSend: thread.send,
            busy: thread.sending,
            placeholder: 'Comment on this photo',
          ),
        ],
      ),
    );
  }
}
