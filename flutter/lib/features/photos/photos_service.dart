// SPDX-License-Identifier: AGPL-3.0-only
//
// The viewer's own Photos library: its settings, and its timeline with every
// month's count up front and each month's photos read as it nears the screen.

import 'dart:async';

import 'package:ferry/ferry.dart';
import 'package:photo_manager/photo_manager.dart';
import 'package:signals_flutter/signals_flutter.dart';

import '../../di.dart';
import '../../graphql/__generated__/schema.schema.gql.dart';
import '../../graphql/queries/__generated__/create_photo_library.req.gql.dart';
import '../../graphql/queries/__generated__/photo_conversion.data.gql.dart';
import '../../graphql/queries/__generated__/photo_conversion.req.gql.dart';
import '../../graphql/queries/__generated__/photo_home.data.gql.dart';
import '../../graphql/queries/__generated__/photo_home.req.gql.dart';
import '../../graphql/queries/__generated__/photo_partner_names.req.gql.dart';
import '../../graphql/queries/__generated__/save_photo_library.req.gql.dart';
import '../../graphql/queries/fragments/__generated__/photo_library_fields.data.gql.dart';
import '../../services/graphql.dart';
import '../../services/session.dart';
import '../../services/tokens.dart';
import 'backup/backup_service.dart';
import 'backup/device_library.dart';
import 'backup/hashing.dart';
import 'backup/photo_api.dart';
import 'backup/transports.dart';
import 'backup/upload_queue.dart';
import 'photo_models.dart';
import 'photos_places.dart';
import 'scoped_timeline.dart';
import 'takeout.dart';

typedef PhotoPolicy = GPhotoHomeData_photoPolicy;

class PhotosService {
  PhotosService({GraphqlService? graphql})
    : _graphql = graphql ?? getIt<GraphqlService>();

  final GraphqlService _graphql;

  final library = signal<GPhotoLibraryFields?>(null);
  final policy = signal<PhotoPolicy?>(null);

  /// Whether the first answer is in; [error] says why not, when it isn't.
  final loaded = signal(false);
  final error = signal<String?>(null);

  /// What's only on this device, merged into the timeline on a phone.
  late final local = computed(
    () => getIt.isRegistered<PhotoBackupService>()
        ? getIt<PhotoBackupService>().local.value
        : const <LocalPhoto>[],
  );

  /// The viewer's own timeline, which `PhotoHome` lays out.
  late final main = ScopedTimeline(PhotoScope.timeline, local: local);

  ReadonlySignal<List<TimelineMonth>> get timeline => main.timeline;
  ReadonlySignal<List<PhotoItem>> get items => main.items;
  ReadonlySignal<int> get total => main.total;
  Future<void> loadMonth(String key, {bool again = false}) =>
      main.loadMonth(key, again: again);

  /// A Google Takeout being sent, which outlives its sheet.
  late final takeout = TakeoutSender();

  /// Which of Photos' places is open.
  final place = signal(PhotosPlace.timeline);

  /// Partners who share with the viewer, by id, to mark their photos by.
  final partnerNames = signal<Map<String, String>>(const {});

  /// Whose a photo is, when it isn't the viewer's own.
  String? ownerName(String ownerId) {
    final me = getIt<SessionService>().viewer.value?.id;
    if (ownerId.isEmpty || ownerId == me) return null;
    return partnerNames.value[ownerId] ?? 'Partner';
  }

  UploadQueue? _uploads;

  /// Files picked on this device or shared to the app from another, sent
  /// from the app itself. They're sent on purpose, so one the library keeps
  /// only as its storage-saver copy goes again, bringing its original back.
  UploadQueue get uploads => _uploads ??= UploadQueue(
    api: GraphqlPhotoUploadApi(_graphql, getIt<TokenStore>(), restore: true),
    transport: HttpTransport(),
    hasher: sha256OfFile,
    onFinished: (_, status) {
      if (status == UploadStatus.done) landed();
    },
    onAlbumAdded: (albumId) =>
        albumGained.value = (albumId: albumId, at: DateTime.now()),
  );

  /// The last album the uploads added to, for its page to read again.
  final albumGained = signal<({String albumId, DateTime at})?>(null);

  /// Queue files at [paths], into [albumId] once they land when given,
  /// returning how many aren't photos or videos and were left out.
  int uploadFiles(List<String> paths, {String? albumId}) {
    final readable = [
      for (final path in paths)
        if (readablePhotoName(path)) path,
    ];
    uploads.add([
      for (final path in readable)
        UploadSource(
          key: path,
          fileName: '',
          size: 0,
          resolve: () async => path,
        ),
    ], albumId: albumId);
    return paths.length - readable.length;
  }

  /// Queue photos and videos chosen in this device's gallery, read as
  /// backup reads them, into [albumId] once they land when given.
  Future<void> uploadDevicePhotos(
    List<AssetEntity> assets, {
    String? albumId,
  }) async {
    final (:stills, :clips) = await deviceUploadSources(assets);
    uploads
      ..add(stills, albumId: albumId)
      ..add(clips);
  }

  Timer? _landed;
  Future<void>? _loading;

  Future<void> load() =>
      _loading ??= _load().whenComplete(() => _loading = null);

  Future<void> _load() async {
    try {
      final data = await _graphql.run(
        GPhotoHomeReq((b) => b..fetchPolicy = FetchPolicy.NetworkOnly),
      );
      batch(() {
        library.value = data.photoLibrary;
        policy.value = data.photoPolicy;
        main.setMonths([
          for (final row in data.photoTimeline) (row.month, row.count),
        ]);
        error.value = null;
        loaded.value = true;
      });
      getIt<SessionService>().photoLibraryId.value =
          data.photoLibrary?.libraryId;
      unawaited(_loadPartners());
    } on Exception catch (cause) {
      error.value = cause.toString();
    }
  }

  Future<void> _loadPartners() async {
    try {
      final data = await _graphql.run(
        GPhotoPartnerNamesReq((b) => b..fetchPolicy = FetchPolicy.NetworkOnly),
      );
      partnerNames.value = {
        for (final share in data.photoPartners.incoming)
          share.ownerId: share.owner?.name ?? 'Partner',
      };
    } on Exception {
      // Their photos show as a partner's, unnamed.
    }
  }

  /// Uploads that land redraw the timeline and the usage, a moment after the
  /// last of a burst.
  void landed() {
    _landed?.cancel();
    _landed = Timer(const Duration(milliseconds: 700), () => unawaited(load()));
  }

  Future<bool> create(String name, {required bool encrypted}) async {
    final data = await _graphql.run(
      GCreatePhotoLibraryReq(
        (b) => b.vars
          ..name = name
          ..encrypted = encrypted,
      ),
    );
    getIt<SessionService>().photoLibraryId.value =
        data.createPhotoLibrary.libraryId;
    await load();
    return true;
  }

  Future<bool> save({
    required String name,
    required GPhotoFidelity fidelity,
    required int? graceDays,
    required bool pregenerate,
    required bool encrypted,
    required GPhotoImageFormat saverFormat,
    required GPhotoCopySize saverMaxSize,
    GPhotoVideoEncoding? videoEncoding,
    GPhotoVideoEffort? videoEffort,
  }) async {
    final data = await _graphql.run(
      GSavePhotoLibraryReq(
        (b) => b.vars
          ..name = name
          ..input.defaultFidelity = fidelity
          ..input.originalGraceDays = graceDays
          ..input.pregeneratePreviews = pregenerate
          ..input.encrypted = encrypted
          ..input.saverFormat = saverFormat
          ..input.saverMaxSize = saverMaxSize
          ..input.videoEncoding = videoEncoding
          ..input.videoEffort = videoEffort,
      ),
    );
    library.value = data.updatePhotoLibrary;
    return true;
  }

  /// Whether the library is encrypted now, and how far converting its files
  /// has got, while it is.
  Future<GPhotoConversionData_photoLibrary?> conversion() async {
    final data = await _graphql.run(
      GPhotoConversionReq((b) => b..fetchPolicy = FetchPolicy.NetworkOnly),
    );
    return data.photoLibrary;
  }

  void dispose() {
    takeout.stop();
    _uploads?.cancel();
    _uploads?.dispose();
    _landed?.cancel();
    main.dispose();
  }
}
