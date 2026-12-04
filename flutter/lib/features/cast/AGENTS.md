# Cast

`features/cast/` sends to Google Cast devices: a port of the web's sender (see [`cast/AGENTS.md`](../../../../cast/AGENTS.md)) that speaks CASTV2 itself. Google's sender SDK is closed source, so it can't ship in this app, and it covers only Android and iOS.

- **A Cast device is one more `RemoteDevice`** (`via: RemoteVia.cast`), listed through `ConnectService.external` and steered through `castRoute`. The picker, `ConnectButton` and `RemoteBar` treat it as any device; the bar adds the quality and stream-info sheet (`cast_settings.dart`).
- `CastDiscovery` browses `_googlecast._tcp` through bonsoir, which uses each platform's own service browser: NsdManager, Bonjour, Avahi, DNS-SD. iOS and macOS list the type under `NSBonjourServices`; a raw mDNS socket would need Apple's multicast entitlement instead. Linux needs `avahi-daemon` running, or Cast isn't offered.
- Only devices that show video are listed: `ca` bit 1, which speakers and speaker groups lack.
- **Choosing a Cast device opens the session**, launching or joining the receiver, so its screen is ready before Play. Choosing elsewhere closes a session that isn't playing.
- `CastChannel` is the wire: TLS to the port the device advertises (8009), accepting the device's self-signed certificate unchecked, as every non-SDK sender does. The device isn't authenticated, so a spoofed one on the LAN would receive the stream's URL and its token.
- The channel answers the device's PINGs and sends its own every 5 s. Devices report media status only on change, so `CastService` asks for it every 5 s while something plays.
- **A dropped connection keeps the title** (`_lost`): the bar shows it waiting at the last position, reports pause, and `_rejoin` retries for about two minutes without launching anything. Found again, it carries on from the device's position. Out of reach, it reports that last position and lets go, leaving the server session to the device. Reachable with our receiver gone, it ends the title.
- **Opening a session reads what's there first** (`_resync`): the title being followed, or one cast for this viewer before the app closed, adopted from `customData.sender`. The app also looks at each device it finds once per return to the foreground (`_peek`), joining nothing it doesn't take up and starting nothing.
- Ending a session stops the receiver only if this app launched it or played on it (`_Session.owned`).
- **The receiver app id is `--dart-define=NOFLEX_CAST_APP_ID`**, falling back to Google's Default Media Receiver, as on the web. NoFlex's receiver answers `capabilities`; for Google's, `cast_profile.dart` (a port of `web/src/lib/castProfile.ts`) goes by model.
- Quality follows the web's: the Cast device's choice is this device's (`PlaybackService.quality`), and Auto runs `AutoQuality` on the receiver's health reports.
- A server reached at `localhost` or `127.*` is refused, as a Cast device can't reach it.
- Launching NoFlex's receiver and playing on a real Cast device have never been run.
