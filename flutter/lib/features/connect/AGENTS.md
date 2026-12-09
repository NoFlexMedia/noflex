# Connect

`features/connect/` is NoFlex Connect: this app steers the viewer's other devices (`ConnectService`, `RemoteBar`, the picker) and, for music, is a device they can play on (`ConnectReceiver`). The web's `$lib/connect.svelte.ts` and `$lib/receiver.svelte.ts` are the reference.

## Steering

- A device's state is its own word, reported every few seconds; `ConnectService.position` advances it between reports, and a control shows what it asked for until the device's next word (`expecting`).
- **Music hands over its queue, not a track**: `MusicService.castHandler` (set in `di.dart`) calls `castQueue`, which sends `castQueueToDevice` to a Connect device, or loads the queue on a Cast device through `RemoteRoute.playQueue`. `moveMusicTo` sends what plays here from where it is, then stops it here.
- A device playing a queue (`RemotePlayback.queueId`) steps by track in `RemoteBar`; one that says its volume gets a volume control.

## Receiving

- **The app receives music only, opt-in per device** (`MusicPrefs.receive`), and only while it's open, signed in, and registered as this device (`SessionService.device` is `DeviceIdentity.id`), so the server knows the device commands are sent to.
- `handleCommand` maps each `deviceCommands` kind onto a `ReceiverPlayer`; the app's is music, with `LOAD` going through `PlaybackService.playWork`. A queue sent here plays here even with another device chosen (`resumeQueue(here: true)`).
- `reportDeviceState` goes every `reportEvery` (5 s, inside the server's 40 s before a device counts as gone) and again as music starts, pauses, seeks or moves on. A queue being loaded is said as `BUFFERING` until it plays, or the idle reports in between would take back what the controllers were shown.
- Commands aren't kept: one sent while the socket is down is lost, so nothing polls for them.
