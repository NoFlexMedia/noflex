# Signing in and profiles

`features/auth/` is connecting to a server, signing in, and "Who's watching?" (`profiles_screen.dart`). The state behind it is `TokenStore` (`services/tokens.dart`) and `SessionService` (`services/session.dart`). A shared device keeps a session for each person signed in on it.

- `TokenStore` holds everyone signed in here (`accounts`) and who's active (`activeId`). "The session" everywhere else means the active account's.
- **Only `SessionService` changes who's active** (`signIn`, `chooseProfile`, `switchProfile`, `logout`), and each loads that account's downloads (`DownloadsService.useAccount`) before the shell appears.
- At launch, one account still active goes straight in; anything else is `AppPhase.profiles`, which deactivates whoever was active and locks their session if they have a PIN.
- **A profile with a PIN opens only through `TokenStore.unlock`**, locked or not, so the gate holds when `lockSession` never got through. No PIN hash is on the device, so it can't open while the server is away.
- **Only signing out or Remove takes someone off the device.** A session the server ended stays as a `needsSignIn` tile (`TokenStore.end`), downloads and all. A `SESSION_LOCKED` refresh isn't an ending: it goes back to "Who's watching?" (`onLocked`).
- **Each account has its own device id** (`DeviceIdentity.idFor`), as the server refuses an id another user registered. It's kept in preferences, so it outlives signing out.

## In the You screen

These live in `features/account/`.

- **TVs nearby sets up a TV with nothing typed on it** (`account/tv_setup.dart`): the TV side of the protocol is in [the TV sign-in guide](../../../../sveltetv/AGENTS.md#signing-in). iOS and macOS list `_noflex-tv._tcp` under `NSBonjourServices`.
- **Delete account is under You → Profile** (`delete_account.dart`), as app stores require. The last administrator's deletion erases the server, so it asks twice.
- A server being reset (`serverErased`, or a `SERVER_RESETTING` refusal at launch) forgets every account here and waits in `AppPhase.resetting` until `serverInfo` stops saying `resetting`.
