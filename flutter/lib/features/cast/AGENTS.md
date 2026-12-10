# Cast

`features/cast/` sends to Google Cast devices: a port of the web's sender (see [`cast/AGENTS.md`](../../../../cast/AGENTS.md)) that speaks CASTV2 itself, as Google's sender SDK is closed source and covers only Android and iOS.

- **A Cast device is one more `RemoteDevice`** (`via: RemoteVia.cast`), listed through `ConnectService.external` and steered through `castRoute`. The picker, `ConnectButton` and `RemoteBar` treat it as any device.
- `CastDiscovery` browses `_googlecast._tcp` through each platform's own service browser (bonsoir). Linux needs `avahi-daemon` running, or Cast isn't offered.
- Choosing a Cast device opens the session, so its screen is ready before Play.
- The device isn't authenticated (`CastChannel` accepts its self-signed certificate), so a spoofed one on the LAN would receive the stream's URL and token.
- **Music goes as a CAF queue** (`cast_music.dart`, `CastService.playQueue`): a `castQueueWindow` of the server's queue, each item with its own audio session, grant, leveling gain and peak, the equalizer, and the server's sweet-fade plan into it (`_planFades`), our item id in `customData.itemId`. The equalizer follows the listener's changes as an `equalizer` message while music plays. A beat tells `playQueuePosition` and `QUEUE_INSERT`s what the server added; the receiver reports each track's progress itself.
- **The receiver app id is `--dart-define=NOFLEX_CAST_APP_ID`**, falling back to Google's Default Media Receiver, as on the web.
- Launching NoFlex's receiver and playing on a real Cast device have never been run.
