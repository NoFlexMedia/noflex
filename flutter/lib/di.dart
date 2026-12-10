// SPDX-License-Identifier: AGPL-3.0-only

import 'package:get_it/get_it.dart';

import 'features/books/audiobook_expansion.dart';
import 'features/books/audiobook_service.dart';
import 'features/cast/cast_service.dart';
import 'features/connect/connect_service.dart';
import 'features/connect/receiver_service.dart';
import 'features/discover/discover_filter.dart';
import 'features/discover/requests.dart';
import 'features/downloads/downloads_service.dart';
import 'features/home/home_service.dart';
import 'features/music/album_covers.dart';
import 'features/music/music_service.dart';
import 'features/music/music_settings.dart';
import 'features/music/offline/music_offline.dart';
import 'features/photos/backup/backup_service.dart';
import 'features/photos/locked/locked_folder.dart';
import 'features/photos/photos_service.dart';
import 'features/photos/scoped_timeline.dart';
import 'features/setup/library_setup.dart';
import 'services/indexing_service.dart';
import 'features/player/decoder_probe.dart';
import 'features/player/playback_service.dart';
import 'features/reports/reports.dart';
import 'services/device_identity.dart';
import 'services/graphql.dart';
import 'services/nav_service.dart';
import 'services/network_service.dart';
import 'services/pip_service.dart';
import 'services/playback_focus.dart';
import 'services/provider_credits.dart';
import 'services/session.dart';
import 'services/toast_service.dart';
import 'services/local_route.dart';
import 'services/tokens.dart';
import 'services/watch_state.dart';
import 'services/watch_sync.dart';

final getIt = GetIt.instance;

void configureDependencies() {
  getIt
    ..registerSingleton(TokenStore())
    ..registerSingleton(DeviceIdentity(getIt<TokenStore>()))
    ..registerSingleton(NavService())
    ..registerSingleton(ToastService())
    ..registerSingleton(NetworkService())
    ..registerSingleton(WatchStateService())
    ..registerSingleton(PipService())
    ..registerSingleton(PlaybackFocus())
    ..registerSingleton(DecoderProbeService())
    ..registerSingleton(GraphqlService(getIt<TokenStore>()))
    ..registerSingleton(
      LocalRoute(
        getIt<TokenStore>(),
        networkChanges: getIt<NetworkService>().changes,
      ),
      dispose: (route) => route.dispose(),
    )
    ..registerSingleton(
      SessionService(
        tokens: getIt<TokenStore>(),
        graphql: getIt<GraphqlService>(),
        identity: getIt<DeviceIdentity>(),
        decoders: getIt<DecoderProbeService>(),
        watchState: getIt<WatchStateService>(),
      ),
    )
    ..registerSingleton(
      WatchSyncService(
        graphql: getIt<GraphqlService>(),
        linkedServers: getIt<SessionService>().linkedServers,
      ),
      dispose: (service) => service.dispose(),
    )
    ..registerSingleton(DownloadsService())
    ..registerLazySingleton(
      AudiobookService.new,
      dispose: (service) => service.dispose(),
    )
    ..registerLazySingleton(AudiobookExpansion.new)
    // A queue started while a device is chosen in Connect plays there.
    ..registerLazySingleton(() => MusicOffline(settings: MusicSettings()))
    ..registerLazySingleton(
      () => musicWithOffline(getIt<MusicOffline>())
        ..castHandler = (queue, positionMs) =>
            getIt<ConnectService>().castQueue(queue, positionMs: positionMs),
    )
    ..registerLazySingleton(
      () =>
          waveformsWithOffline(getIt<MusicOffline>())
            ..follow(getIt<MusicService>().prepared),
      dispose: (waveforms) => waveforms.dispose(),
    )
    ..registerLazySingleton(AlbumCovers.new)
    ..registerLazySingleton(DiscoverChoices.new)
    ..registerLazySingleton(HomeService.new)
    ..registerLazySingleton(ProviderCredits.new)
    ..registerLazySingleton(
      RequestsService.new,
      dispose: (service) => service.dispose(),
    )
    ..registerLazySingleton(
      ReportsService.new,
      dispose: (service) => service.dispose(),
    )
    ..registerLazySingleton(
      PhotosService.new,
      dispose: (service) => service.dispose(),
    )
    ..registerLazySingleton<TimelineApi>(GraphqlTimelineApi.new)
    ..registerLazySingleton(
      () => LockedFolderService()..start(),
      dispose: (service) => service.dispose(),
    )
    ..registerSingleton(PhotoBackupService())
    ..registerLazySingleton(
      LibrarySetup.new,
      dispose: (service) => service.dispose(),
    )
    ..registerLazySingleton(
      IndexingService.new,
      dispose: (service) => service.dispose(),
    )
    ..registerSingleton(
      ConnectService(
        session: getIt<SessionService>(),
        graphql: getIt<GraphqlService>(),
        identity: getIt<DeviceIdentity>(),
        toasts: getIt<ToastService>(),
      ),
    )
    ..registerSingleton(PlaybackService())
    ..registerSingleton(
      CastService(
        session: getIt<SessionService>(),
        connect: getIt<ConnectService>(),
        playback: getIt<PlaybackService>(),
        graphql: getIt<GraphqlService>(),
        tokens: getIt<TokenStore>(),
        toasts: getIt<ToastService>(),
      ),
    )
    ..registerSingleton(
      ConnectReceiver(
        session: getIt<SessionService>(),
        graphql: getIt<GraphqlService>(),
        identity: getIt<DeviceIdentity>(),
      ),
      dispose: (receiver) => receiver.dispose(),
    );
}
