// SPDX-License-Identifier: AGPL-3.0-only
//
// Likes and comments in a shared album, on the album itself or on one photo
// in it, as the web's `lib/photos/social.svelte.ts`: read, liked and written
// here so the album page and the viewer behave alike. The album's activity
// is followed live, and every thread read again as it changes.

import 'dart:async';

import 'package:ferry/ferry.dart';
import 'package:flutter/foundation.dart';
import 'package:signals_flutter/signals_flutter.dart';

import '../../../di.dart';
import '../../../graphql/queries/__generated__/comment_on_photo_album.req.gql.dart';
import '../../../graphql/queries/__generated__/delete_photo_album_comment.req.gql.dart';
import '../../../graphql/queries/__generated__/mark_photo_album_seen.req.gql.dart';
import '../../../graphql/queries/__generated__/photo_album_feed.req.gql.dart';
import '../../../graphql/queries/__generated__/photo_album_feed_updates.req.gql.dart';
import '../../../graphql/queries/__generated__/photo_album_thread.req.gql.dart';
import '../../../graphql/queries/__generated__/set_photo_album_like.req.gql.dart';
import '../../../graphql/queries/fragments/__generated__/album_activity_fields.data.gql.dart';
import '../../../graphql/queries/fragments/__generated__/album_comment_fields.data.gql.dart';
import '../../../graphql/queries/fragments/__generated__/album_likes_fields.data.gql.dart';
import '../../../graphql/query.dart';
import '../../../services/graphql.dart';
import '../../../services/toast_service.dart';
import '../../../widgets/nf_overlays.dart';

/// The longest comment, in characters; the server holds to it too.
const maxComment = 2000;

typedef Person = ({String id, String name});

@immutable
class Likes {
  const Likes({required this.count, required this.liked, required this.people});

  factory Likes.of(GAlbumLikesFields likes) => Likes(
    count: likes.count,
    liked: likes.liked,
    people: [
      for (final person in likes.people) (id: person.id, name: person.name),
    ],
  );

  final int count;
  final bool liked;

  /// Longest-standing like first.
  final List<Person> people;
}

/// "Ana", "you and Ana", "you, Ana and 3 others".
String likedBy(Likes likes, String? viewerId) {
  final names = [
    for (final person in likes.people)
      person.id == viewerId ? 'you' : person.name,
  ];
  // You first, as people read their own name fastest.
  final yours = names.remove('you');
  if (yours) names.insert(0, 'you');
  if (names.length <= 2) return names.join(' and ');
  final rest = names.length - 2;
  return '${names.take(2).join(', ')} and $rest ${rest == 1 ? 'other' : 'others'}';
}

/// Likes and comments on album [albumId] as a whole, or on [workId] in it.
class AlbumThread {
  AlbumThread(this.albumId, [this.workId]);

  final String albumId;
  final String? workId;
  final likes = signal<Likes?>(null);
  final comments = signal<List<GAlbumCommentFields>?>(null);

  /// Why the last read failed, while nothing has been read.
  final error = signal<String?>(null);
  final sending = signal(false);

  /// Bumped by every read and like, so an answer overtaken by another is
  /// dropped.
  var _ticket = 0;

  GraphqlService get _graphql => getIt<GraphqlService>();

  Future<void> load() async {
    final ticket = ++_ticket;
    try {
      final data = await _graphql.run(
        GPhotoAlbumThreadReq(
          (b) => b
            ..fetchPolicy = FetchPolicy.NetworkOnly
            ..vars.id = albumId
            ..vars.workId = workId,
        ),
      );
      if (ticket != _ticket) return;
      final album = data.photoAlbum;
      batch(() {
        if (album == null) {
          error.value = 'This album isn’t shared with you any more.';
          return;
        }
        likes.value = Likes.of(album.likes);
        comments.value = album.comments.toList();
        error.value = null;
      });
    } on Exception catch (cause) {
      if (ticket == _ticket && comments.peek() == null) {
        error.value = cause.toString();
      }
    }
  }

  /// Like it, or take the like back: shown at once, undone if it fails.
  Future<void> toggleLike() async {
    final before = likes.value;
    if (before == null) return;
    final liked = !before.liked;
    final ticket = ++_ticket;
    likes.value = Likes(
      count: (before.count + (liked ? 1 : -1)).clamp(0, 1 << 30),
      liked: liked,
      people: before.people,
    );
    final result = await getIt<ToastService>().attempt(
      () => _graphql.run(
        GSetPhotoAlbumLikeReq(
          (b) => b.vars
            ..id = albumId
            ..workId = workId
            ..liked = liked,
        ),
      ),
    );
    if (ticket != _ticket) return;
    likes.value = result == null ? before : Likes.of(result.setPhotoAlbumLike);
  }

  /// Post [body]; whether it went, so the box keeps what was typed if not.
  Future<bool> send(String body) async {
    sending.value = true;
    final result = await getIt<ToastService>().attempt(
      () => _graphql.run(
        GCommentOnPhotoAlbumReq(
          (b) => b.vars
            ..id = albumId
            ..workId = workId
            ..body = body,
        ),
      ),
    );
    sending.value = false;
    if (result == null) return false;
    comments.value = [...?comments.value, result.commentOnPhotoAlbum];
    return true;
  }

  Future<void> remove(GAlbumCommentFields comment) async {
    if (!await deleteComment(comment)) return;
    comments.value = [
      for (final each in comments.value ?? const <GAlbumCommentFields>[])
        if (each.id != comment.id) each,
    ];
  }
}

/// Ask, then delete [comment] for everyone; whether it went.
Future<bool> deleteComment(GAlbumCommentFields comment) async {
  final whose = comment.mine
      ? 'Your comment'
      : '${comment.author?.name ?? 'Their'}’s comment';
  final ok = await confirmAction(
    title: 'Delete this comment?',
    message: '$whose goes for everyone in the album.',
    confirmLabel: 'Delete',
    danger: true,
  );
  if (!ok) return false;
  final done = await getIt<ToastService>().attempt(
    () => getIt<GraphqlService>().run(
      GDeletePhotoAlbumCommentReq((b) => b.vars.id = comment.id),
    ),
    success: 'Comment deleted',
  );
  return done != null;
}

/// An album's activity followed live, its own likes and comments, and each
/// photo's as the viewer opens them: all read again whenever the activity
/// changes, since a like or comment anywhere in it shows there.
class AlbumSocial {
  AlbumSocial(this.albumId) {
    final graphql = getIt<GraphqlService>();
    feed = LiveQuery(
      graphql,
      feeds: [
        LiveFeed.of(
          GPhotoAlbumFeedUpdatesReq(
            (b) => b
              ..fetchPolicy = FetchPolicy.NoCache
              ..vars.id = albumId,
          ),
          (_, data) => data.photoAlbumActivity.toList(),
        ),
      ],
      fetch: () async => (await graphql.run(
        GPhotoAlbumFeedReq(
          (b) => b
            ..fetchPolicy = FetchPolicy.NoCache
            ..vars.id = albumId,
        ),
      )).photoAlbumActivity.toList(),
      every: (_) => const Duration(seconds: 20),
    );
    album = AlbumThread(albumId);
    _stop = effect(() {
      feed.data.value;
      untracked(() {
        unawaited(album.load());
        for (final thread in _threads.values) {
          unawaited(thread.load());
        }
      });
    });
  }

  final String albumId;
  late final LiveQuery<List<GAlbumActivityFields>> feed;

  /// The album's own likes, which its comments box also sends through.
  late final AlbumThread album;
  final _threads = <String, AlbumThread>{};
  late final void Function() _stop;

  /// [workId]'s likes and comments, read the first time they're asked for.
  AlbumThread threadFor(String workId) => _threads.putIfAbsent(workId, () {
    final thread = AlbumThread(albumId, workId);
    unawaited(thread.load());
    return thread;
  });

  /// Seeing the album is seeing what's new in it.
  Future<void> markSeen() async {
    try {
      await getIt<GraphqlService>().run(
        GMarkPhotoAlbumSeenReq((b) => b.vars.id = albumId),
      );
    } on Exception {
      // The Albums list shows it as new a while longer.
    }
  }

  void dispose() {
    _stop();
    feed.dispose();
  }
}

/// Entries by others newer than [since], which the panel marks as new.
int newSince(
  Iterable<GAlbumActivityFields> entries,
  DateTime since,
  String? viewerId,
) => entries
    .where((entry) => entry.actor?.id != viewerId && entry.at.isAfter(since))
    .length;
