# Signing in and profiles

`features/auth/` is connecting to a server, signing in, and "Who's watching?" (`profiles_screen.dart`). The state behind it is `TokenStore` (`services/tokens.dart`) and `SessionService` (`services/session.dart`). A device several people use keeps a session for each of them.

- `TokenStore` holds everyone signed in here (`accounts`) and who's active (`activeId`), written as one secure-storage value so the headless sync never reads one without the other. "The session" everywhere else means the active account's.
- Only `SessionService` changes who's active: `signIn`, `chooseProfile`, `switchProfile`, `logout`. Each loads that account's downloads (`DownloadsService.useAccount`) before the shell appears.
- **At launch, one account that's still active goes straight in.** Anything else is `AppPhase.profiles`: several accounts, or one that stepped away. Showing it deactivates whoever was active and, if they have a PIN, locks their session on the server.
- **A profile with a PIN is entered only through `TokenStore.unlock`** (`unlockSession`), locked or not, so the gate holds when `lockSession` never got through. No hash of the PIN is on the device, so such a profile can't be opened while the server is away; one without a PIN can, for its downloads.
- **Only signing out or Remove takes someone off the device.** A session the server ended (expired, reused, out of PIN tries, or unknown to `rememberedProfiles`) keeps its tile as `needsSignIn` (`TokenStore.end`), and its downloads keep their owner. Its message names whose it was.
- A refresh refused with `SESSION_LOCKED` isn't an ending: it's `SessionExpired(locked: true)` and `onLocked`, back to "Who's watching?" with the session as it was.
- Choosing a `needsSignIn` tile opens the sign-in screen for them (`signingInFor`): "Sign in again", with Remove beside it. When only one person has to sign in again, the app skips the tiles and lands there directly (`_soleEnded`), as the TV does.
- Tiles paint from what's stored, then `rememberedProfiles` corrects them and marks a session the server no longer knows (`needsSignIn`). A tile's picture comes from there too: `viewer.avatarUrl` is signed for the session and dies with a lock.
- **Each account has its own device id** (`DeviceIdentity.idFor`), because the server refuses an id another user registered. It's in preferences, not with the session, so it outlives signing out.
- Signing in as someone already here replaces their session in place. Whoever was signed in stays remembered, so the sign-in screen offers Back to profiles in place of Change server, which signs everyone out.

## In the You screen

These live in `features/account/`.

- You → Devices → Link a device approves a code as the viewer. An administrator can choose anyone instead (`approveCode(user:)`), for an account with nothing signed in to approve from; the server records it.
- **You → Devices → TVs nearby sets up a TV with nothing typed on it** (`account/tv_setup.dart`). The TV app announces `_noflex-tv._tcp` (TXT `v=1`, `client`, `device`) only while it waits to be set up; choosing one runs `createDeviceCode` with the TV's `client` and `device`, approves it as the viewer, then `POST http://<tv>/setup` with `{server, code, from}` and waits up to 30 s for `{"ok": true}` or `{"error"}`, shown as the TV words it.
- The `server` handed over is `TokenStore.origin`, the address other devices use; only a loopback origin falls back to `LocalRoute.base`.
- It browses only while the panel is on screen: the Account tab, nothing pushed over it, and the app in front. iOS and macOS list the type under `NSBonjourServices`, as for Cast.
- The PIN is set under You → Profile, with the password (`setPin`, `removePin`). `_pinChanged` updates this device's own tile.
- **Deleting an account is You → Profile → Delete account** (`delete_account.dart`), as app stores require of an app that creates accounts. `accountDeletion` says whether it takes the password or the typed username, and whether it erases the server; a `LAST_ADMINISTRATOR` refusal mid-way turns the sheet into the erasing one.
- **The last administrator is asked twice**: first what's erased and what's kept (media files, the server's configuration), then `delete everything` typed with their password, sent as `eraseServer`.
- A deleted account leaves the device as signing out does, and its device id goes too (`SessionService.accountDeleted`, `DeviceIdentity.forget`), since the server no longer has that device. Everyone else stays.
- **A server being reset has nobody on it**, so `serverErased` forgets every account here with their downloads and ids, keeps the server, and shows `AppPhase.resetting` until `serverInfo` stops saying `resetting`. The server restarts on the way, so an unreachable or refusing server is polled through. `start` and a `SERVER_RESETTING` refusal of the bootstrap land there too, for every other device.
