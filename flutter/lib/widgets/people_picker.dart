// SPDX-License-Identifier: AGPL-3.0-only
//
// Whom to share something with (DESIGN.md Sharing with people): one widget
// for playlists and albums alike, the web's `PeoplePicker`.

import 'dart:async';

import 'package:material_ui/material_ui.dart';
import 'package:phosphor_icons/phosphor_icons.dart';
import 'package:signals_flutter/signals_flutter.dart';

import '../di.dart';
import '../graphql/queries/__generated__/share_directory.data.gql.dart';
import '../graphql/queries/__generated__/share_directory.req.gql.dart';
import '../services/graphql.dart';
import '../services/session.dart';
import '../services/tokens.dart';
import '../theme.dart';
import 'nf_button.dart';
import 'nf_field.dart';
import 'user_avatar.dart';

/// Someone [PeoplePicker] can name: by their id, picked from the directory,
/// or by the exact username typed.
typedef PickedPerson = ({String? userId, String? username});

/// For a viewer an administrator lets see who's on the server
/// (`canBrowsePeople`), a search over everyone's names that lists matches
/// as they type; for anyone else, their exact username and an [action]
/// button. [onPick] resolves true once they're added, which clears the
/// field. [exclude] holds ids not to offer (who has it already); [onTyped]
/// hears each edit, to clear a refusal shown beside it.
class PeoplePicker extends StatefulWidget {
  const PeoplePicker({
    super.key,
    required this.onPick,
    this.exclude = const {},
    this.busy = false,
    this.action = 'Share',
    this.onTyped,
  });

  final Future<bool> Function(PickedPerson who) onPick;
  final Set<String> exclude;
  final bool busy;
  final String action;
  final VoidCallback? onTyped;

  @override
  State<PeoplePicker> createState() => _PeoplePickerState();
}

class _PeoplePickerState extends State<PeoplePicker> {
  final bool _browses =
      getIt<SessionService>().viewer.peek()?.canBrowsePeople ?? false;
  final _text = TextEditingController();
  final _found = signal<List<GShareDirectoryData_shareDirectory>>(const []);
  final _searching = signal(false);
  Timer? _debounce;

  @override
  void initState() {
    super.initState();
    if (_browses) unawaited(_search(''));
  }

  @override
  void dispose() {
    _debounce?.cancel();
    _text.dispose();
    super.dispose();
  }

  void _typed(String value) {
    widget.onTyped?.call();
    if (!_browses) return;
    _debounce?.cancel();
    _debounce = Timer(
      const Duration(milliseconds: 180),
      () => unawaited(_search(value.trim())),
    );
  }

  Future<void> _search(String text) async {
    _searching.value = true;
    try {
      final data = await getIt<GraphqlService>().run(
        GShareDirectoryReq((b) => b..vars.text = text),
      );
      // A slower answer to an earlier search never replaces a later one.
      if (mounted && _text.text.trim() == text) {
        _found.value = data.shareDirectory.toList();
      }
    } on SessionExpired {
      // Signing in again takes over.
    } on Exception {
      if (mounted) _found.value = const [];
    } finally {
      if (mounted) _searching.value = false;
    }
  }

  Future<void> _pick(PickedPerson who) async {
    if (!await widget.onPick(who) || !mounted) return;
    _text.clear();
    if (_browses) unawaited(_search(''));
  }

  /// Enter, or the button: the one person a search found, else the exact
  /// username typed.
  void _submit(List<GShareDirectoryData_shareDirectory> people) {
    final name = _text.text.trim();
    if (name.isEmpty || widget.busy) return;
    unawaited(
      _pick(
        _browses && people.length == 1
            ? (userId: people.single.id, username: null)
            : (userId: null, username: name),
      ),
    );
  }

  @override
  Widget build(BuildContext context) => SignalBuilder(
    builder: (context) {
      final people = [
        for (final person in _found.value)
          if (!widget.exclude.contains(person.id)) person,
      ];
      if (!_browses) {
        return Row(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            Expanded(
              child: NfField(
                controller: _text,
                voice: true,
                hint: 'Their exact username',
                autocorrect: false,
                textInputAction: TextInputAction.done,
                onChanged: _typed,
                onSubmitted: (_) => _submit(people),
              ),
            ),
            const SizedBox(width: 10),
            NfButton(
              label: widget.action,
              style: NfButtonStyle.primary,
              busy: widget.busy,
              onPressed: () => _submit(people),
            ),
          ],
        );
      }
      return Column(
        mainAxisSize: MainAxisSize.min,
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          NfField(
            controller: _text,
            voice: true,
            hint: 'Name or username',
            prefixIcon: const Icon(
              PhosphorIconsRegular.magnifyingGlass,
              size: 18,
            ),
            autocorrect: false,
            textInputAction: TextInputAction.search,
            onChanged: _typed,
            onSubmitted: (_) => _submit(people),
          ),
          const SizedBox(height: 6),
          if (people.isEmpty && !_searching.value)
            Padding(
              padding: const EdgeInsets.symmetric(vertical: 8),
              child: Text(
                _text.text.trim().isEmpty
                    ? 'Nobody else to share with.'
                    : 'Nobody here goes by that name.',
                style: NfType.small,
              ),
            )
          else
            for (final person in people)
              _PersonRow(
                person: person,
                action: widget.action,
                onTap: widget.busy
                    ? null
                    : () =>
                          unawaited(_pick((userId: person.id, username: null))),
              ),
        ],
      );
    },
  );
}

/// Someone [PeoplePicker]'s search found: their picture, name and username,
/// picked on a tap.
class _PersonRow extends StatelessWidget {
  const _PersonRow({
    required this.person,
    required this.action,
    required this.onTap,
  });
  final GShareDirectoryData_shareDirectory person;
  final String action;
  final VoidCallback? onTap;

  @override
  Widget build(BuildContext context) => Semantics(
    button: true,
    label:
        '${action == 'Share' ? 'Share with' : action} ${person.name} '
        '(${person.username})',
    excludeSemantics: true,
    child: InkWell(
      borderRadius: BorderRadius.circular(NfRadii.s),
      onTap: onTap,
      child: Padding(
        padding: const EdgeInsets.symmetric(vertical: 6, horizontal: 4),
        child: Row(
          children: [
            UserAvatar(
              name: person.name,
              avatarUrl: person.avatarUrl,
              size: 36,
            ),
            const SizedBox(width: 12),
            Expanded(
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.start,
                children: [
                  Text(
                    person.name,
                    maxLines: 1,
                    overflow: TextOverflow.ellipsis,
                    style: nfText(14.5, weight: 550),
                  ),
                  if (person.username != person.name)
                    Text(
                      person.username,
                      maxLines: 1,
                      overflow: TextOverflow.ellipsis,
                      style: NfType.caption,
                    ),
                ],
              ),
            ),
            const Icon(PhosphorIconsRegular.plus, size: 18),
          ],
        ),
      ),
    ),
  );
}
