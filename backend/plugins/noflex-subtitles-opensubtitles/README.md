# noflex-subtitles-opensubtitles

A first-party plugin for the `subtitle` hook that searches [OpenSubtitles.com](https://www.opensubtitles.com). A viewer searches from the player and picks a result, and NoFlex keeps it in its own subtitle cache as one of the file's tracks; nothing is written into the media folder.

## Setup

NoFlex has no shared OpenSubtitles key, so the plugin does nothing until an administrator gives it one. Until then every search reports the plugin as unavailable.

1. Create an account on opensubtitles.com, then an API consumer on your profile's API consumers page. Its API key is what the plugin needs.
2. Set it from the admin UI (the Settings button beside the plugin on the Plugins tab), or in `opensubtitles.toml` in a secret tier (`/etc/noflex/secrets/`, `/var/lib/noflex/secrets/`, `$XDG_CONFIG_HOME/noflex/secrets/`):

   ```toml
   api_key = "..."
   # Optional: signing in raises the daily download quota to the account's.
   username = "..."
   password = "..."
   ```

| Setting    | Kind   | What it's for                                                 |
| ---------- | ------ | ------------------------------------------------------------- |
| `api_key`  | secret | Every request. Required.                                      |
| `username` | secret | Signing in, with `password`, for the account's download quota |
| `password` | secret | Signing in                                                    |

## What it sends

A search sends the file's OpenSubtitles moviehash and size, its IMDb or TMDb ids (for an episode, its series' ids with its season and episode numbers), the wanted languages and, when nothing matches those, its title and year. Requests carry the API key, a `User-Agent` naming NoFlex and its version, and, once signed in, the session token. The plugin reaches `api.opensubtitles.com`, `vip-api.opensubtitles.com` (a VIP account's API host) and `www.opensubtitles.com` (where download links point), and nothing else.

## Limits

- Requests are paced at 5 a second, OpenSubtitles' limit; a `429` backs the plugin off for its `Retry-After`.
- Downloads count against a daily quota: the API key's own without an account, the account's when signed in. A used-up quota answers `rate-limited` with the seconds until it resets, which the player shows.
- Every download is requested as SubRip, which the API converts to from whatever was uploaded.
- Results leave out AI-translated subtitles and uploads split over several files (one per disc), which can't be laid over a single file.

## Tests

`cargo test` checks request building and parsing against the hand-written responses in `fixtures/`; see [`fixtures/README.md`](fixtures/README.md).
