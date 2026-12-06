// SPDX-License-Identifier: AGPL-3.0-only
//
// Sharing, as the web's `/photos/sharing`: the viewer's partner and who
// shares with them (with whether their photos join the timeline), albums
// shared either way, and the viewer's public links. A partner's photos open
// on a page of their own.

import 'dart:async';

import 'package:ferry/ferry.dart';
import 'package:flutter/material.dart';
import 'package:intl/intl.dart';
import 'package:phosphor_icons/phosphor_icons.dart';
import 'package:signals_flutter/signals_flutter.dart';

import '../../di.dart';
import '../../graphql/__generated__/schema.schema.gql.dart';
import '../../graphql/queries/__generated__/leave_partner_share.req.gql.dart';
import '../../graphql/queries/__generated__/set_partner_share_location.req.gql.dart';
import '../../graphql/queries/__generated__/photo_sharing.data.gql.dart';
import '../../graphql/queries/__generated__/photo_sharing.req.gql.dart';
import '../../graphql/queries/__generated__/set_partner_share_in_timeline.req.gql.dart';
import '../../graphql/queries/__generated__/set_partner_share_people.req.gql.dart';
import '../../graphql/queries/__generated__/share_photo_library.req.gql.dart';
import '../../graphql/queries/__generated__/stop_sharing_photo_library.req.gql.dart';
import '../../graphql/queries/fragments/__generated__/partner_share_fields.data.gql.dart';
import '../../layout/window.dart';
import '../../services/graphql.dart';
import '../../services/nav_service.dart';
import '../../services/toast_service.dart';
import '../../theme.dart';
import '../../widgets/nf_button.dart';
import '../../widgets/nf_field.dart';
import '../../widgets/nf_overlays.dart';
import '../../widgets/nf_state.dart';
import '../account/account_widgets.dart';
import '../browse/work_browser.dart';
import 'albums_page.dart';
import 'intelligence/people_picker.dart';
import 'link_sheet.dart';
import 'photo_actions.dart' as act;
import 'photos_places.dart';
import 'photos_service.dart';
import 'scope_view.dart';
import 'scoped_timeline.dart';

String _date(DateTime at) => DateFormat.yMMMd().format(at.toLocal());

class SharingPage extends StatefulWidget {
  const SharingPage({super.key, this.pushed = false});
  final bool pushed;

  @override
  State<SharingPage> createState() => _SharingPageState();
}

class _SharingPageState extends State<SharingPage> {
  final _data = signal<GPhotoSharingData?>(null);
  final _error = signal<String?>(null);
  final _username = TextEditingController();
  final _since = signal<DateTime?>(null);
  final _busy = signal(false);

  /// Sharing only photos of these people, when [_onlyPeople].
  final _onlyPeople = signal(false);
  final _people = signal<Set<String>>(const {});

  /// Changing who an existing share is limited to.
  final _editingPeople = signal(false);

  /// Whether a new share shows where photos were taken.
  final _shareLocation = signal(false);

  @override
  void initState() {
    super.initState();
    unawaited(_load());
  }

  @override
  void dispose() {
    _username.dispose();
    super.dispose();
  }

  Future<void> _load() async {
    try {
      _data.value = await getIt<GraphqlService>().run(
        GPhotoSharingReq((b) => b..fetchPolicy = FetchPolicy.NetworkOnly),
      );
      _error.value = null;
    } on Exception catch (cause) {
      _error.value = cause.toString();
    }
  }

  /// The timeline takes partners' photos in or out, and names them.
  void _timelineMoved() {
    getIt<PhotosService>().landed();
  }

  Future<void> _share() async {
    final username = _username.text.trim();
    if (username.isEmpty) return;
    _busy.value = true;
    final since = _since.value;
    final done = await getIt<ToastService>().attempt(
      () => getIt<GraphqlService>().run(
        GSharePhotoLibraryReq(
          (b) => b.vars
            ..username = username
            ..since = since?.toUtc()
            ..people.replace(_onlyPeople.value ? _people.value : const [])
            ..shareLocation = _shareLocation.value,
        ),
      ),
      success: 'Your library is shared',
    );
    if (!mounted) return;
    _busy.value = false;
    if (done == null) return;
    _username.clear();
    batch(() {
      _since.value = null;
      _onlyPeople.value = false;
      _people.value = const {};
      _shareLocation.value = false;
    });
    unawaited(_load());
  }

  void _startEditingPeople(GPartnerShareFields share) => batch(() {
    _people.value = {for (final person in share.people) person.id};
    _editingPeople.value = true;
  });

  Future<void> _savePeople() async {
    _busy.value = true;
    final people = _people.value;
    final done = await getIt<ToastService>().attempt(
      () => getIt<GraphqlService>().run(
        GSetPartnerSharePeopleReq((b) => b.vars.people.replace(people)),
      ),
      success: people.isEmpty
          ? 'They’ll see your whole library'
          : 'They’ll see photos of those people',
    );
    if (!mounted) return;
    _busy.value = false;
    if (done == null) return;
    _editingPeople.value = false;
    unawaited(_load());
  }

  static String _locationDetail(bool shown) => shown
      ? 'They see where your photos were taken, and their downloads keep it.'
      : 'They get your photos, and their downloads, without where they were '
            'taken.';

  static String _namesOf(GPartnerShareFields share) => share.people
      .map(
        (person) =>
            person.name ??
            (person.kind == GDetectionKind.PET ? 'a pet' : 'someone unnamed'),
      )
      .join(', ');

  Future<void> _pickSince() async {
    final picked = await showDatePicker(
      context: context,
      initialDate: _since.value ?? DateTime.now(),
      firstDate: DateTime(1826),
      lastDate: DateTime.now(),
    );
    if (picked != null) _since.value = picked;
  }

  Future<void> _stop(GPartnerShareFields share) async {
    final ok = await confirmAction(
      title: 'Stop sharing with ${share.partner?.name ?? 'your partner'}?',
      message: 'They stop seeing your photos at once, in their timeline too.',
      confirmLabel: 'Stop sharing',
      danger: true,
    );
    if (!ok) return;
    final done = await getIt<ToastService>().attempt(
      () => getIt<GraphqlService>().run(GStopSharingPhotoLibraryReq()),
      success: 'Sharing stopped',
    );
    if (done != null) unawaited(_load());
  }

  Future<void> _setShareLocation(bool share) async {
    final done = await getIt<ToastService>().attempt(
      () => getIt<GraphqlService>().run(
        GSetPartnerShareLocationReq((b) => b.vars.shareLocation = share),
      ),
      success: share
          ? 'They’ll see where your photos were taken'
          : 'They’ll get your photos without where they were taken',
    );
    if (done != null) unawaited(_load());
  }

  Future<void> _merge(GPartnerShareFields share, bool inTimeline) async {
    final name = share.owner?.name;
    final done = await getIt<ToastService>().attempt(
      () => getIt<GraphqlService>().run(
        GSetPartnerShareInTimelineReq(
          (b) => b.vars
            ..ownerId = share.ownerId
            ..inTimeline = inTimeline,
        ),
      ),
      success: inTimeline
          ? '${name == null ? 'Their' : '$name’s'} photos are in your timeline'
          : 'Out of your timeline',
    );
    if (done == null) return;
    unawaited(_load());
    _timelineMoved();
  }

  Future<void> _leave(GPartnerShareFields share) async {
    final name = share.owner?.name;
    final ok = await confirmAction(
      title: 'Stop seeing ${name == null ? 'their' : '$name’s'} photos?',
      message: 'They’d have to share with you again for you to see them.',
      confirmLabel: 'Stop seeing them',
      danger: true,
    );
    if (!ok) return;
    final done = await getIt<ToastService>().attempt(
      () => getIt<GraphqlService>().run(
        GLeavePartnerShareReq((b) => b.vars.ownerId = share.ownerId),
      ),
    );
    if (done == null) return;
    unawaited(_load());
    _timelineMoved();
  }

  void _openPartner(GPartnerShareFields share) => unawaited(
    getIt<NavService>().push<void>(
      PartnerPage(
        ownerId: share.ownerId,
        name: share.owner?.name ?? 'Your partner',
        since: share.since,
      ),
    ),
  );

  @override
  Widget build(BuildContext context) {
    final body = SignalBuilder(
      builder: (context) {
        final gutter = context.gutter;
        final data = _data.value;
        if (data == null) {
          if (_error.value case final error?) {
            return NfState.error(
              title: 'Sharing couldn’t load',
              message: error,
              retry: () => unawaited(_load()),
            );
          }
          return Padding(
            padding: EdgeInsets.all(gutter),
            child: const NfSkeletonRows(count: 3, height: 120),
          );
        }
        final outgoing = data.photoPartners.outgoing;
        final incoming = data.photoPartners.incoming;
        final albums = [
          for (final card in data.photoAlbums) act.AlbumSummary.fromCard(card),
        ];
        final withMe = [
          for (final album in albums)
            if (!album.owned) album,
        ];
        final byMe = [
          for (final album in albums)
            if (album.owned && album.memberCount > 0) album,
        ];
        final links = [
          for (final link in data.photoShareLinks)
            ShareLinkInfo.fromFields(link, albumTitle: link.album?.title),
        ];
        final hasLibrary = getIt<PhotosService>().library.value != null;
        return RefreshIndicator(
          onRefresh: _load,
          child: ListView(
            padding: EdgeInsets.fromLTRB(gutter, 16, gutter, 48),
            children: [
              NfPanel(
                child: Column(
                  crossAxisAlignment: CrossAxisAlignment.stretch,
                  children: [
                    Row(
                      crossAxisAlignment: CrossAxisAlignment.start,
                      children: [
                        const Icon(
                          PhosphorIconsRegular.heartStraight,
                          color: NfColors.text2,
                        ),
                        const SizedBox(width: 12),
                        Expanded(
                          child: Column(
                            crossAxisAlignment: CrossAxisAlignment.start,
                            children: [
                              Text('Partner sharing', style: NfType.label),
                              const SizedBox(height: 4),
                              Text(
                                'Share your library, or only photos of people '
                                'you choose, with one person on this server. It stays yours, on your '
                                'storage; they choose whether it joins their '
                                'timeline.',
                                style: NfType.small,
                              ),
                            ],
                          ),
                        ),
                      ],
                    ),
                    const SizedBox(height: 14),
                    if (outgoing != null) ...[
                      _PersonRow(
                        name: outgoing.partner?.name ?? 'Someone',
                        detail: [
                          '${outgoing.peopleOnly ? 'Sees photos of ${_namesOf(outgoing)}' : 'Sees your photos'}'
                              '${outgoing.since != null ? ' you took from ${_date(outgoing.since!)}' : ''}',
                          if (outgoing.inTimeline) 'in their timeline',
                          if (outgoing.shareLocation)
                            'with where they were taken',
                        ].join(' · '),
                        trailing: [
                          NfButton(
                            label: 'Choose people',
                            size: NfButtonSize.small,
                            onPressed: () => _startEditingPeople(outgoing),
                          ),
                          const SizedBox(width: 6),
                          NfButton(
                            label: 'Stop sharing',
                            size: NfButtonSize.small,
                            style: NfButtonStyle.danger,
                            onPressed: () => unawaited(_stop(outgoing)),
                          ),
                        ],
                      ),
                      AccountToggle(
                        title: 'Include location',
                        detail: _locationDetail(outgoing.shareLocation),
                        value: outgoing.shareLocation,
                        onChanged: (value) =>
                            unawaited(_setShareLocation(value)),
                      ),
                      if (_editingPeople.value) ...[
                        const SizedBox(height: 10),
                        Text(
                          'Only photos with someone you pick in are shared. '
                          'Pick nobody to share all of it.',
                          style: NfType.caption,
                        ),
                        const SizedBox(height: 8),
                        PeoplePicker(selected: _people),
                        const SizedBox(height: 10),
                        Row(
                          mainAxisAlignment: MainAxisAlignment.end,
                          children: [
                            NfButton(
                              label: 'Cancel',
                              size: NfButtonSize.small,
                              style: NfButtonStyle.ghost,
                              onPressed: () => _editingPeople.value = false,
                            ),
                            const SizedBox(width: 8),
                            NfButton(
                              label: 'Save',
                              size: NfButtonSize.small,
                              style: NfButtonStyle.primary,
                              busy: _busy.value,
                              onPressed: () => unawaited(_savePeople()),
                            ),
                          ],
                        ),
                      ],
                    ] else if (hasLibrary) ...[
                      _ShareForm(
                        username: _username,
                        since: _since.value,
                        busy: _busy.value,
                        onPickSince: () => unawaited(_pickSince()),
                        onClearSince: () => _since.value = null,
                        onShare: _onlyPeople.value && _people.value.isEmpty
                            ? null
                            : () => unawaited(_share()),
                      ),
                      AccountToggle(
                        title: 'Only photos of certain people',
                        detail: 'Pick them by face.',
                        value: _onlyPeople.value,
                        onChanged: (value) => _onlyPeople.value = value,
                      ),
                      if (_onlyPeople.value) PeoplePicker(selected: _people),
                      AccountToggle(
                        title: 'Include location',
                        detail: _locationDetail(_shareLocation.value),
                        value: _shareLocation.value,
                        onChanged: (value) => _shareLocation.value = value,
                      ),
                    ] else
                      Text(
                        'You need a Photos library of your own to share it.',
                        style: NfType.caption,
                      ),
                    for (final share in incoming) ...[
                      const Divider(height: 24, color: NfColors.line),
                      _PersonRow(
                        name: share.owner?.name ?? 'Someone',
                        detail: share.since == null
                            ? 'Shares their library with you'
                            : 'Shares what they took from '
                                  '${_date(share.since!)} with you',
                        onTap: () => _openPartner(share),
                        trailing: [
                          NfButton(
                            label: 'View',
                            size: NfButtonSize.small,
                            onPressed: () => _openPartner(share),
                          ),
                          NfIconButton(
                            icon: PhosphorIconsRegular.x,
                            label: 'Stop seeing their photos',
                            size: 38,
                            iconSize: 17,
                            onPressed: () => unawaited(_leave(share)),
                          ),
                        ],
                      ),
                      if (hasLibrary)
                        AccountToggle(
                          title: 'In my timeline',
                          detail:
                              'Their photos show among yours, marked as '
                              'theirs.',
                          value: share.inTimeline,
                          onChanged: (value) => unawaited(_merge(share, value)),
                        ),
                    ],
                  ],
                ),
              ),
              if (withMe.isNotEmpty) ...[
                const SizedBox(height: 30),
                Text('Shared with you', style: NfType.sectionTitle),
                const SizedBox(height: 12),
                AlbumGrid(albums: withMe, onChanged: () => unawaited(_load())),
              ],
              if (byMe.isNotEmpty) ...[
                const SizedBox(height: 30),
                Text('You share', style: NfType.sectionTitle),
                const SizedBox(height: 12),
                AlbumGrid(albums: byMe, onChanged: () => unawaited(_load())),
              ],
              const SizedBox(height: 30),
              Text('Your links', style: NfType.sectionTitle),
              const SizedBox(height: 12),
              if (links.isEmpty)
                Text(
                  'No links. Pick photos on the timeline, or open an album, '
                  'to share by link.',
                  style: NfType.caption,
                )
              else
                for (final link in links)
                  Padding(
                    padding: const EdgeInsets.only(bottom: 8),
                    child: NfPanel(
                      padding: const EdgeInsets.fromLTRB(14, 10, 6, 10),
                      child: Row(
                        children: [
                          const Icon(
                            PhosphorIconsRegular.linkSimple,
                            size: 18,
                            color: NfColors.text2,
                          ),
                          const SizedBox(width: 12),
                          Expanded(
                            child: Column(
                              crossAxisAlignment: CrossAxisAlignment.start,
                              children: [
                                Text(
                                  link.name,
                                  style: NfType.label,
                                  maxLines: 1,
                                  overflow: TextOverflow.ellipsis,
                                ),
                                Text(link.summary, style: NfType.caption),
                              ],
                            ),
                          ),
                          NfIconButton(
                            icon: PhosphorIconsRegular.copy,
                            label: 'Copy the link',
                            size: 38,
                            onPressed: () => unawaited(copyLink(link)),
                          ),
                          NfIconButton(
                            icon: PhosphorIconsRegular.trash,
                            label: 'Delete the link',
                            size: 38,
                            onPressed: () => unawaited(
                              deleteLink(link).then((gone) {
                                if (gone) unawaited(_load());
                              }),
                            ),
                          ),
                        ],
                      ),
                    ),
                  ),
            ],
          ),
        );
      },
    );
    if (!widget.pushed) return body;
    return Scaffold(
      appBar: const NfPageBar(title: 'Sharing'),
      body: body,
    );
  }
}

class _ShareForm extends StatelessWidget {
  const _ShareForm({
    required this.username,
    required this.since,
    required this.busy,
    required this.onPickSince,
    required this.onClearSince,
    required this.onShare,
  });

  final TextEditingController username;
  final DateTime? since;
  final bool busy;
  final VoidCallback onPickSince;
  final VoidCallback onClearSince;
  final VoidCallback? onShare;

  @override
  Widget build(BuildContext context) => Column(
    crossAxisAlignment: CrossAxisAlignment.stretch,
    children: [
      NfField(
        controller: username,
        label: 'Their username',
        hint: 'On this server',
        autocorrect: false,
        onSubmitted: (_) => onShare?.call(),
      ),
      const SizedBox(height: 10),
      Wrap(
        spacing: 8,
        runSpacing: 8,
        crossAxisAlignment: WrapCrossAlignment.center,
        children: [
          NfButton(
            label: since == null ? 'All of it' : 'From ${_date(since!)}',
            size: NfButtonSize.small,
            icon: const Icon(PhosphorIconsRegular.calendarBlank, size: 16),
            onPressed: onPickSince,
          ),
          if (since != null)
            NfButton(
              label: 'Share all of it',
              size: NfButtonSize.small,
              style: NfButtonStyle.ghost,
              onPressed: onClearSince,
            ),
          NfButton(
            label: 'Share',
            style: NfButtonStyle.primary,
            size: NfButtonSize.small,
            busy: busy,
            onPressed: onShare,
          ),
        ],
      ),
    ],
  );
}

class _PersonRow extends StatelessWidget {
  const _PersonRow({
    required this.name,
    required this.detail,
    this.trailing = const [],
    this.onTap,
  });

  final String name;
  final String detail;
  final List<Widget> trailing;
  final VoidCallback? onTap;

  @override
  Widget build(BuildContext context) => InkWell(
    onTap: onTap,
    borderRadius: BorderRadius.circular(NfRadii.s),
    child: Padding(
      padding: const EdgeInsets.symmetric(vertical: 4),
      child: Row(
        children: [
          Container(
            width: 36,
            height: 36,
            alignment: Alignment.center,
            decoration: const BoxDecoration(
              shape: BoxShape.circle,
              color: NfColors.surface3,
            ),
            child: Text(
              name.isEmpty ? '?' : name.characters.first.toUpperCase(),
              style: nfText(14, weight: 650),
            ),
          ),
          const SizedBox(width: 12),
          Expanded(
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [
                Text(name, style: NfType.label),
                Text(detail, style: NfType.caption),
              ],
            ),
          ),
          ...trailing,
        ],
      ),
    ),
  );
}

/// What a partner shares with the viewer. Their photos are theirs: the
/// viewer can only save them.
class PartnerPage extends StatelessWidget {
  const PartnerPage({
    super.key,
    required this.ownerId,
    required this.name,
    this.since,
  });

  final String ownerId;
  final String name;
  final DateTime? since;

  @override
  Widget build(BuildContext context) => ScopePage(
    key: ValueKey('partner:$ownerId'),
    kind: ScopeKind.partner,
    scope: PhotoScope.partner(ownerId),
    title: '$name’s photos',
    subtitle: since == null
        ? 'Shared with you'
        : 'Shared from ${_date(since!)}',
    ownerName: (_) => name,
    pushed: true,
    empty: const (
      icon: PhosphorIconsRegular.usersThree,
      title: 'Nothing shared here',
      message: 'They haven’t shared anything with you, or they’ve stopped.',
    ),
  );
}
