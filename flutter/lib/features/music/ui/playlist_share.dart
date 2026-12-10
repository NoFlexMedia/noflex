// SPDX-License-Identifier: AGPL-3.0-only
//
// Sharing a playlist (its owner's Share): who has it, each able to listen or
// to edit, and adding someone by their exact username or from the people
// shared with before. The server never lists its accounts, so nobody else is
// offered.

import 'dart:async';

import 'package:material_ui/material_ui.dart';
import 'package:phosphor_icons/phosphor_icons.dart';
import 'package:signals_flutter/signals_flutter.dart';

import '../../../di.dart';
import '../../../graphql/queries/__generated__/playlist_shares.data.gql.dart';
import '../../../graphql/queries/__generated__/playlist_shares.req.gql.dart';
import '../../../graphql/queries/__generated__/playlist_shares.var.gql.dart';
import '../../../graphql/queries/__generated__/share_playlist.req.gql.dart';
import '../../../graphql/queries/__generated__/unshare_playlist.req.gql.dart';
import '../../../graphql/query.dart';
import '../../../layout/window.dart';
import '../../../services/graphql.dart';
import '../../../services/nav_service.dart';
import '../../../services/toast_service.dart';
import '../../../services/tokens.dart';
import '../../../theme.dart';
import '../../../widgets/nf_button.dart';
import '../../../widgets/nf_chip.dart';
import '../../../widgets/nf_field.dart';
import '../../../widgets/nf_overlays.dart';
import '../../../widgets/nf_state.dart';
import '../../../widgets/user_avatar.dart';

/// Opens the owner's sharing of playlist [id], named [title].
Future<void> openPlaylistShare(String id, String title) => getIt<NavService>()
    .openSheet<void>((_) => _ShareSheet(id: id, title: title));

/// What someone a playlist is shared with may do, as its row says.
String shareRole({required bool canEdit}) =>
    canEdit ? 'Can edit' : 'Can listen';

class _ShareSheet extends StatefulWidget {
  const _ShareSheet({required this.id, required this.title});
  final String id;
  final String title;

  @override
  State<_ShareSheet> createState() => _ShareSheetState();
}

class _ShareSheetState extends State<_ShareSheet> {
  late final _query = Query<GPlaylistSharesData, GPlaylistSharesVars>(
    getIt<GraphqlService>().client,
    GPlaylistSharesReq((b) => b..vars.id = widget.id),
  );
  final _username = TextEditingController();
  final _canEdit = signal(false);
  final _busy = signal(false);
  final _refusal = signal<String?>(null);

  @override
  void dispose() {
    _query.dispose();
    _username.dispose();
    super.dispose();
  }

  Future<void> _share({String? username, String? userId}) async {
    _busy.value = true;
    _refusal.value = null;
    try {
      await getIt<GraphqlService>().run(
        GSharePlaylistReq(
          (b) => b.vars
            ..id = widget.id
            ..username = username
            ..userId = userId
            ..canEdit = _canEdit.peek(),
        ),
      );
      _username.clear();
      _query.refetch();
    } on ApiError catch (error) {
      // "Nobody on this server goes by that username", or the throttle.
      _refusal.value = error.message;
    } on SessionExpired {
      // Signing in again takes over.
    } on Exception catch (error) {
      getIt<ToastService>().show(error.toString(), kind: ToastKind.error);
    } finally {
      if (mounted) _busy.value = false;
    }
  }

  Future<void> _changeRole(String userId, String name, bool canEdit) async {
    final choice = await pickOption<bool>(
      title: name,
      selected: canEdit,
      options: [
        const NfOption(
          false,
          'Can listen',
          detail: 'Plays it, and sees it change',
        ),
        const NfOption(
          true,
          'Can edit',
          detail: 'Adds, removes and reorders its tracks',
        ),
      ],
    );
    if (choice == null || choice == canEdit) return;
    final done = await getIt<ToastService>().attempt(
      () => getIt<GraphqlService>().run(
        GSharePlaylistReq(
          (b) => b.vars
            ..id = widget.id
            ..userId = userId
            ..canEdit = choice,
        ),
      ),
    );
    if (done != null) _query.refetch();
  }

  Future<void> _remove(String userId, String name) async {
    final done = await getIt<ToastService>().attempt(
      () => getIt<GraphqlService>().run(
        GUnsharePlaylistReq(
          (b) => b.vars
            ..id = widget.id
            ..userId = userId,
        ),
      ),
      success: 'No longer shared with $name',
    );
    if (done != null) _query.refetch();
  }

  @override
  Widget build(BuildContext context) => Padding(
    padding: EdgeInsets.only(
      bottom: context.windowClass.isCompact
          ? MediaQuery.viewInsetsOf(context).bottom
          : 0,
    ),
    child: SafeArea(
      top: false,
      child: SingleChildScrollView(
        padding: const EdgeInsets.all(22),
        child: SignalBuilder(
          builder: (context) {
            final data = _query.data.value;
            final shares = [...?data?.playlist?.shares];
            final have = {for (final share in shares) share.person.id};
            final contacts = [
              for (final person in [...?data?.playlistShareContacts])
                if (!have.contains(person.id)) person,
            ];
            final busy = _busy.value;
            return Column(
              mainAxisSize: MainAxisSize.min,
              crossAxisAlignment: CrossAxisAlignment.stretch,
              children: [
                Text('Share “${widget.title}”', style: NfType.sectionTitle),
                const SizedBox(height: 4),
                Text(
                  'People on this server you share it with find it in their '
                  'playlists and hear it change. Those who can edit add, '
                  'remove and reorder its tracks.',
                  style: NfType.small,
                ),
                const SizedBox(height: 18),
                Text('Add someone', style: nfText(14, weight: 650)),
                const SizedBox(height: 8),
                Wrap(
                  spacing: 8,
                  children: [
                    for (final edit in const [false, true])
                      NfChip(
                        shareRole(canEdit: edit),
                        size: NfChipSize.regular,
                        selected: _canEdit.value == edit,
                        onTap: () => _canEdit.value = edit,
                      ),
                  ],
                ),
                const SizedBox(height: 10),
                if (contacts.isNotEmpty) ...[
                  Wrap(
                    spacing: 8,
                    runSpacing: 8,
                    children: [
                      for (final person in contacts)
                        NfChip(
                          person.name,
                          size: NfChipSize.regular,
                          icon: PhosphorIconsRegular.plus,
                          onTap: busy
                              ? null
                              : () => unawaited(_share(userId: person.id)),
                        ),
                    ],
                  ),
                  const SizedBox(height: 10),
                ],
                Row(
                  crossAxisAlignment: CrossAxisAlignment.start,
                  children: [
                    Expanded(
                      child: NfField(
                        controller: _username,
                        voice: true,
                        hint: 'Their exact username',
                        textInputAction: TextInputAction.done,
                        onChanged: (_) => _refusal.value = null,
                        onSubmitted: (value) {
                          final name = value.trim();
                          if (name.isNotEmpty && !busy) {
                            unawaited(_share(username: name));
                          }
                        },
                      ),
                    ),
                    const SizedBox(width: 10),
                    NfButton(
                      label: 'Share',
                      style: NfButtonStyle.primary,
                      busy: busy,
                      onPressed: () {
                        final name = _username.text.trim();
                        if (name.isNotEmpty) unawaited(_share(username: name));
                      },
                    ),
                  ],
                ),
                if (_refusal.value case final refusal?) ...[
                  const SizedBox(height: 6),
                  Semantics(
                    liveRegion: true,
                    child: Text(
                      refusal,
                      style: nfText(13, color: NfColors.danger),
                    ),
                  ),
                ],
                const SizedBox(height: 22),
                Text('Shared with', style: nfText(14, weight: 650)),
                const SizedBox(height: 6),
                if (data == null && _query.waiting.value)
                  const Padding(
                    padding: EdgeInsets.symmetric(vertical: 12),
                    child: LinearProgressIndicator(minHeight: 2),
                  )
                else if (data == null)
                  NfState.error(
                    title: 'Couldn’t load who has it',
                    message: _query.error.value?.toString(),
                    retry: _query.refetch,
                  )
                else if (shares.isEmpty)
                  Text('Nobody yet.', style: NfType.small)
                else
                  for (final share in shares)
                    Padding(
                      padding: const EdgeInsets.symmetric(vertical: 4),
                      child: Row(
                        children: [
                          UserAvatar(
                            name: share.person.name,
                            avatarUrl: null,
                            size: 34,
                          ),
                          const SizedBox(width: 12),
                          Expanded(
                            child: Text(
                              share.person.name,
                              maxLines: 1,
                              overflow: TextOverflow.ellipsis,
                              style: nfText(14.5, weight: 550),
                            ),
                          ),
                          NfButton(
                            label: shareRole(canEdit: share.canEdit),
                            size: NfButtonSize.small,
                            style: NfButtonStyle.ghost,
                            trailing: const Icon(
                              PhosphorIconsRegular.caretDown,
                              size: 13,
                            ),
                            onPressed: () => unawaited(
                              _changeRole(
                                share.person.id,
                                share.person.name,
                                share.canEdit,
                              ),
                            ),
                          ),
                          NfIconButton(
                            icon: PhosphorIconsRegular.x,
                            label: 'Stop sharing with ${share.person.name}',
                            size: 36,
                            iconSize: 16,
                            color: NfColors.text2,
                            onPressed: () => unawaited(
                              _remove(share.person.id, share.person.name),
                            ),
                          ),
                        ],
                      ),
                    ),
              ],
            );
          },
        ),
      ),
    ),
  );
}
