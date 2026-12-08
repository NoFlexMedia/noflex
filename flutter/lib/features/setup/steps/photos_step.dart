// SPDX-License-Identifier: AGPL-3.0-only

import 'package:material_ui/material_ui.dart';
import 'package:phosphor_icons/phosphor_icons.dart';
import 'package:signals_flutter/signals_flutter.dart';

import '../../../di.dart';
import '../../../services/session.dart';
import '../../../services/toast_service.dart';
import '../../../theme.dart';
import '../../../widgets/nf_choices.dart';
import '../../../widgets/nf_field.dart';
import '../../admin/admin_photos.dart';
import '../../admin/photo_models.dart';
import '../../photos/encryption_choice.dart';
import '../../photos/photos_service.dart';
import '../setup_guide.dart';
import '../setup_widgets.dart';
import '../step_context.dart';

/// Photos is a library each person keeps for themselves, not one the
/// administrator fills. Here they decide whether to keep one, how it's stored,
/// and what the server may do with everyone's.
class PhotosStep extends StatefulWidget {
  const PhotosStep(this.guide, {super.key});
  final StepContext guide;

  @override
  State<PhotosStep> createState() => _PhotosStepState();
}

class _PhotosStepState extends State<PhotosStep> {
  final _session = getIt<SessionService>();
  final _want = signal(true);
  final _name = TextEditingController(text: 'Photos');
  final _named = signal(true);
  final _encrypted = signal(true);
  late final void Function() _stopNav;

  @override
  void initState() {
    super.initState();
    final setNav = widget.guide.setNav;
    _stopNav = effect(() {
      final has = _session.photoLibraryId.value != null;
      setNav(
        !has && _want.value
            ? NavSpec(
                label: 'Create my library',
                action: _make,
                disabled: !_named.value,
              )
            : const NavSpec(),
      );
    });
  }

  @override
  void dispose() {
    _stopNav();
    _name.dispose();
    super.dispose();
  }

  Future<bool> _make() async {
    final name = _name.text.trim();
    final encrypted = _encrypted.value;
    final made = await getIt<ToastService>().attempt(
      () => getIt<PhotosService>().create(
        name.isEmpty ? 'Photos' : name,
        encrypted: encrypted,
      ),
      success: encrypted
          ? 'Your Photos library is ready, encrypted'
          : 'Your Photos library is ready',
    );
    return made == null;
  }

  @override
  Widget build(BuildContext context) => SignalBuilder(
    builder: (context) {
      final has = _session.photoLibraryId.value != null;
      return StepPage(
        eyebrow: 'Your own pictures',
        title: 'Photos',
        lead:
            'Photos is a private library for each person: their phone’s '
            'camera roll, backed up here and searchable by who, where and '
            'what’s in them. Nobody else sees into it, administrators '
            'included, unless its owner shares.',
        wide: true,
        children: [
          if (has)
            const SNote(
              'You already keep a Photos library here. Its settings are in '
              'Photos → Settings.',
              icon: PhosphorIconsFill.checkCircle,
            )
          else
            Column(
              crossAxisAlignment: CrossAxisAlignment.stretch,
              spacing: 14,
              children: [
                NfChoices<bool>(
                  label: 'Keep your own photos here',
                  columns: 2,
                  value: _want.value,
                  onChanged: (value) => _want.value = value,
                  items: const [
                    NfChoice(
                      value: true,
                      title: 'Keep my photos here',
                      body:
                          'Back up a phone’s camera roll with the app, or '
                          'upload from a computer. You can bring in a Google '
                          'Takeout too.',
                      icon: PhosphorIconsRegular.cloudArrowUp,
                      note: 'Recommended',
                    ),
                    NfChoice(
                      value: false,
                      title: 'Not now',
                      body:
                          'Photos stays out of your navigation until you '
                          'start a library from Photos.',
                      icon: PhosphorIconsRegular.minusCircle,
                    ),
                  ],
                ),
                AnimatedSize(
                  duration: NfMotion.base,
                  curve: NfMotion.easeOut,
                  alignment: Alignment.topCenter,
                  child: !_want.value
                      ? const SizedBox(width: double.infinity)
                      : FadeUp(
                          child: Measure(
                            width: 620,
                            child: SCard(
                              child: Column(
                                crossAxisAlignment: CrossAxisAlignment.stretch,
                                spacing: 14,
                                children: [
                                  NfField(
                                    controller: _name,
                                    label: 'Library name',
                                    textCapitalization:
                                        TextCapitalization.words,
                                    onChanged: (value) =>
                                        _named.value = value.trim().isNotEmpty,
                                  ),
                                  EncryptionChoice(
                                    value: _encrypted.value,
                                    onChanged: (value) =>
                                        _encrypted.value = value,
                                  ),
                                ],
                              ),
                            ),
                          ),
                        ),
                ),
              ],
            ),
          const SSection(
            title: 'Recognising what’s in them',
            body:
                'Models find people, pets, places, text and duplicates, on '
                'this server. Most download the first time Photos needs them. '
                'One whose license allows only some uses waits for you to '
                'read its terms.',
            child: PhotoModels(header: false),
          ),
          const SCard(
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.stretch,
              spacing: 10,
              children: [
                SCardHead(
                  icon: PhosphorIconsRegular.users,
                  title: 'Everyone else',
                  subtitle:
                      'Photos is off for other accounts until you allow it',
                ),
                SText(
                  'When you add people, decide per person in Administration → '
                  'Users → Restrictions whether they may keep a library, how '
                  'much space it may take, and whether it must be encrypted.',
                ),
              ],
            ),
          ),
          const Learn(
            title: 'How videos are kept',
            icon: PhosphorIconsRegular.filmStrip,
            openIcon: PhosphorIconsFill.filmStrip,
            controls: true,
            children: [PhotoVideoPolicy(framed: false)],
          ),
          const Learn(
            title: 'Originals, the storage saver, and encryption',
            children: [
              LearnText(
                '**Originals** are kept exactly as they came off the camera. '
                'The **storage saver** keeps a smaller AVIF or AV1 copy '
                'instead, after a grace period, and usually looks the same at '
                'a fraction of the size.',
              ),
              LearnText(
                '**Encrypted** libraries are scrambled on disk and open only '
                'with the server’s key file. You’ll be shown how to back that '
                'file up a couple of steps from now. Unencrypted libraries are '
                'ordinary files any backup tool can read.',
              ),
              LearnText(
                'A **Locked Folder**, inside any library, holds photos behind '
                'a passphrase of its own, and is always encrypted.',
              ),
            ],
          ),
        ],
      );
    },
  );
}
