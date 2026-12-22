# Configuration

The server reads its settings from three layers; a later one overrides an earlier one:

1. `/etc/noflex/config.toml` (`%ProgramData%\NoFlex\config.toml` on Windows), the system tier, where the Linux packages and the Windows installer put theirs.
2. `$XDG_CONFIG_HOME/noflex/config.toml`, falling back to `~/.config/noflex/config.toml`, or the file `NOFLEX_CONFIG_FILE` names. The admin UI writes changes here.
3. `NOFLEX_*` environment variables.

Every scalar key has one variable: `NOFLEX_` and the key path upper-cased, with `.` replaced by `_` (`external_auth.auto_provision` is `NOFLEX_EXTERNAL_AUTH_AUTO_PROVISION`). The server matches variables against an explicit table, since key names contain `_`, and ignores any `NOFLEX_*` variable not in it. Arrays and maps are TOML-only, except:

- `NOFLEX_PLUGIN_SEARCH_PATH` sets `plugin.search_path` as the platform's path list (`:`-separated, `;` on Windows).
- `NOFLEX_LOCAL_URLS` sets `local_urls`, separated by commas or spaces.

Other variables the server reads:

| Variable                    | Effect                                                                  |
| --------------------------- | ----------------------------------------------------------------------- |
| `NOFLEX_CONFIG_FILE`        | The user-tier config file, in place of the one under `XDG_CONFIG_HOME`. |
| `NOFLEX_LOG`                | A log filter that replaces `log.level`.                                 |
| `FFMPEG_BIN`, `FFPROBE_BIN` | The ffmpeg and ffprobe to run, in place of a bundle's or the `PATH`'s.  |
| `ORT_DYLIB_PATH`            | The ONNX Runtime library, when `search.onnxruntime_library` is unset.   |

## Server

| Key                            | Default             | Description                                                                                                                                                                                                                                                  |
| ------------------------------ | ------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------ |
| `bind`                         | `127.0.0.1:28793`   | Address and port to listen on. Use `0.0.0.0:28793` in a container or to be reached from other machines.                                                                                                                                                      |
| `public_url`                   | unset               | The server's external base URL. External login needs it; see [below](#public_url).                                                                                                                                                                           |
| `local_urls`                   | derived from `bind` | Addresses that clients on the server's own network play from; see [below](#local_urls).                                                                                                                                                                      |
| `cross_origin`                 | `true`              | Answer cross-origin requests, so web clients signed in to another NoFlex server can link this one. Requests still need this server's credentials. Off until the first account exists, whatever this says. Native clients don't need it.                      |
| `cast_sdk`                     | `false`             | Let the web client load Google's Cast sender script, which casting from Chrome needs. Adds `https://www.gstatic.com/cast/sdk/libs/sender/` and Chrome's own copy of the script to the page's `script-src`. The apps don't use it.                            |
| `database_encryption`          | `true`              | Make a new database encrypted at rest (AEGIS-256), with a fresh `database.key` in `data_dir`. Only a database not made yet follows it; an administrator encrypts an existing one, or stops, from the admin UI, which rewrites it at the next start ([how](DEPLOYMENT.md#encryption-at-rest)).                 |
| `external_auth.auto_provision` | `false`             | Create a non-admin account on first external login for a verified identity no account has linked. Off, only identities a user has linked from their account settings can sign in. Turn it on only if every identity the provider verifies should get access. |

### `public_url`

- An absolute URL at the root of its origin, such as `https://media.example.com`: no path, query, fragment or userinfo. A trailing slash is ignored.
- HTTPS is required, except for `localhost`, `127.0.0.1` and `[::1]`.
- Until it's valid, sign-in screens offer no external provider and an invalid value is logged at startup. The server never infers it from `Host` or forwarded headers.
- Register `${public_url}/auth/<plugin-id>/callback` with each identity provider.

### `local_urls`

```toml
local_urls = ["http://192.168.1.10:28793", "https://nas.lan"]
```

- The apps play from the first of these that answers as this server, instead of going out through the router to `public_url` and back, which consumer routers do far slower than they switch local traffic.
- Only media bytes go there, each request carrying a token for that stream alone. Sign-in and the API stay on the address the app was given. Only signed-in clients are told the list.
- The web client can't use them from an HTTPS page.
- Left empty, they're derived from `bind`: the private address it's bound to or, bound to `0.0.0.0` or `::`, every private address of the host but container bridges', at `bind`'s port over HTTP.
- Set them by hand when the server is bound to loopback behind a reverse proxy (point them at the proxy, or at a port the router doesn't forward) and in a container (use the host's address).
- Administration → Server → Local network sets them too. That list takes effect at once and overrides this key until it's cleared. On NixOS, set `services.noflex.localUrls`.

## Folders

| Key                        | Default                          | Description                                                                                                                                                                               |
| -------------------------- | -------------------------------- | ----------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `data_dir`                 | `~/.local/share/noflex` on Linux | The database (`noflex.db`) and, when it's encrypted, its key (`database.key`), the session signing key (`jwt.key`), `server.id`, and `optimized/`, `downloads/` and `models/`, administrators' models and the [models](#models) the server downloaded. |
| `cache_dir`                | `~/.cache/noflex` on Linux       | Parent of the caches below, which the server rebuilds as needed. Not worth backing up.                                                                                                    |
| `cache.transcode_dir`      | `transcode/` under `cache_dir`   | Transcode output. When set, it also holds offline copies, which otherwise go in `downloads/` under `data_dir`.                                                                            |
| `cache.image_dir`          | `image/` under `cache_dir`       | Downloaded artwork, thumbnails and trickplay.                                                                                                                              |
| `cache.embed_dir`          | `embed/` under `cache_dir`       | Search embeddings.                                                                                                                                                                        |
| `cache.subtitle_dir`       | `subtitles/` under `cache_dir`   | Subtitles viewers downloaded from a subtitle plugin. The server never writes subtitles into the media folder.                                                                             |
| `cache.subtitle_keep_days` | `30`                             | Days a downloaded subtitle is kept once nobody plays it (serving or burning it in counts). A sweep at startup and every six hours removes older ones, and those whose media file is gone. |
| `cache.audio_dir`          | `audio/` under `cache_dir`       | Music remuxed or encoded for a player, one file a track, kept so ranges, replays and a queue's next tracks need no new encode. |
| `cache.audio_max_gb`       | `10`                             | Gigabytes the audio cache keeps. Past it, the least recently played files go first, after each encode and at startup. |

Give each cache a folder of its own: erasing the server, when its last administrator deletes their account, empties them whole.

### Moving folders from the admin UI

Administration → Server → Storage (or the first-run flow's advanced step) moves `data_dir`, `cache_dir` and `cache.transcode_dir`, and shows where each value comes from.

- A change is written to the user-tier config file, keeping its comments. A folder set by a `NOFLEX_*` variable is locked, and so is every folder when the server can't write that file. The NixOS module sets `NOFLEX_DATA_DIR` and `NOFLEX_CACHE_DIR` and keeps the file read-only, so on NixOS change them in `services.noflex`.
- A change applies at the next start. **Restart now** restarts the server in its own process and rereads the config files.
- **The data folder moves whole.** The new folder must be empty or missing. Saving leaves a `.noflex-move-from` marker in it, which every start checks before opening the database, so the move happens however the server restarts. On one filesystem everything is renamed; across filesystems it's copied, and the originals are removed only after the whole copy succeeds, during which the server is unreachable. A failed move leaves the server on the old folder, reports why on the page, and retries at the next start.
- **Caches don't move.** A new cache or transcode folder starts empty.

## Backups

| Key                     | Default | Description                                                                                         |
| ----------------------- | ------- | --------------------------------------------------------------------------------------------------- |
| `backup.dir`            | empty   | Folder for database backups; empty turns backups off. Put it on another volume.                     |
| `backup.interval_hours` | `0`     | Hours between backups. One always runs at startup; `0` runs only that one.                          |
| `backup.keep`           | `7`     | Backups to keep, the newest included. Older ones are deleted after each backup; `0` keeps them all. |

[`DEPLOYMENT.md`](DEPLOYMENT.md#backups) covers what a backup holds and how to restore one.

## Logging

| Key         | Default | Description                                                                                                                                                                        |
| ----------- | ------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `log.level` | `info`  | A `tracing` filter, in `RUST_LOG` syntax: `info,noflex=debug` debugs NoFlex without third-party noise. An invalid filter logs at `info`. On NixOS, set `services.noflex.logLevel`. |
| `log.file`  | stdout  | Append log lines to this file instead, creating its folder. It isn't rotated: use logrotate, or leave it unset under systemd for the journal.                                      |

## Transcoding

| Key                        | Default | Description                                                                                                                                                                                               |
| -------------------------- | ------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `transcoder.hwaccel`       | `auto`  | `none`, `auto`, `vaapi`, `qsv`, `nvenc`, `amf`, `videotoolbox` or `mf`. A backend counts as available once it has encoded a frame at startup; `auto` picks the best of those.                             |
| `transcoder.fallback`      | `auto`  | When the chosen `hwaccel` fails its startup probe: `auto` encodes in software, `software` refuses to start.                                                                                               |
| `transcoder.tonemap_curve` | `hable` | The curve HDR is mapped to SDR with, for a client that can't show HDR: `hable`, `mobius`, `reinhard`, `spline` or `bt2390`. Administration → Transcoding overrides it. See [Tone-mapping](#tone-mapping). |

### Tone-mapping

- libplacebo tone-maps on the GPU when ffmpeg has it and a Vulkan driver works, for every encoder but VAAPI and Quick Sync.
- VAAPI encodes tone-map HDR10, HDR10+ and Dolby Vision with an HDR10 base layer through OpenCL on the same GPU surfaces, given an OpenCL runtime that shares VAAPI surfaces (Intel's compute runtime). Without one they use the driver's tone-mapper (Intel's; Mesa has none), which ignores this curve and crushes shadows.
- The CPU tone-maps the rest: HLG, Dolby Vision profile 5, Quick Sync encodes, and a run the driver's tone-mapper refused for lacking mastering metadata.
- `spline` and `bt2390` exist only in libplacebo; the CPU and OpenCL use `hable` for them.

### `transcoder.ladder`

What a re-encode can produce: an array of rungs, each a video profile, the largest picture it carries, and a bitrate. TOML only.

```toml
[[transcoder.ladder]]
max_pixels = 8294400        # luma samples: 3840×2160, or a wider 4K picture that's less tall
video_codec = "av1"
video_profile = "av1_main"
audio_codec = "opus"
container = "mp4"
bitrate_kbps = 12000
```

- The default has AV1 Main and HEVC Main at 4K, 1440p and 1080p, and H.264 High at those and 720p and 480p, all with Opus in MP4. Setting the key replaces the whole ladder.
- Audio is copied where possible. Encodes prefer audio codecs in ladder order, by default Opus then AAC, at 64 kb/s per output channel (128 kb/s for stereo, 384 kb/s for 5.1). A shared optimized version uses Opus only if every device it serves accepts it.
- An encode uses the smallest rung of its codec that holds the picture, with the bitrate scaled down by the picture's area.
- `video_profile` is a ceiling (`h264_high`, `h264_main`, `h264_baseline`, `hevc_main`, `av1_main`), since encodes are 8-bit; a client that decodes less gets its own best. A profile that doesn't match its codec fails startup.
- Live transcodes prefer the codecs the hardware encoder proved at startup, in ladder order, then H.264. Software HEVC and AV1 can't reliably keep up with playback, so they're used only for clients that can't decode H.264.

### Music quality

Music has its own settings on each device. **Original** asks for the file as stored. The other settings target these rates **per output channel** when the server needs to encode. It prefers Opus, then AAC, then MP3, depending on what the player supports. Each preset gives AAC and MP3 more bits to aim for similar sound quality across codecs.

| Preset | Opus | AAC | MP3 |
| --- | ---: | ---: | ---: |
| Data saver | 32 kb/s | 48 kb/s | 64 kb/s |
| Low | 48 kb/s | 64 kb/s | 80 kb/s |
| Normal | 64 kb/s | 80 kb/s | 96 kb/s |
| Transparent | 80 kb/s | 96 kb/s | 128 kb/s |
| Overkill | 96 kb/s | 128 kb/s | 160 kb/s |

For example, Transparent targets 160 kb/s for stereo Opus and 80 kb/s for mono. It's intended to sound like the source, not to preserve every sample. A track that already plays within the chosen quality can stay as it is. The listener's streaming limit still applies to the whole stream.

### `transcoder.optimize`

Smart transcoding prepares versions in the background, for devices that opt in from their account settings, of what each viewer is likely to watch next. Titles a viewer marks go ahead of every guess, first come first served, and are never evicted while marked. Administration → Transcoding overrides `dir`, `max_storage_gb` and `max_version_gb`. Every key but `encode_video` has a variable.

| Key                  | Default                       | Description                                                                                                                                                                                    |
| -------------------- | ----------------------------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `enabled`            | `true`                        | Nothing is prepared until a device opts in.                                                                                                                                                    |
| `dir`                | `optimized/` under `data_dir` | Finished versions. They take real disk, so don't put this on a cache volume. Changing it leaves existing versions where they are.                                                              |
| `max_storage_gb`     | `200`                         | Past this, versions nobody is likely to watch are evicted, least recently used first, and no job starts. A marked title waiting for space evicts guesses too.                                  |
| `max_version_gb`     | unset                         | Skip titles whose version is estimated larger than this.                                                                                                                                       |
| `max_cpu_percent`    | `40`                          | Jobs start only while other work uses less CPU than this and the host isn't under [pressure](#host-pressure). Jobs also wait for playback to end, and running jobs pause while anyone watches. |
| `plan_interval_secs` | `900`                         | How often to work out what's likely to be watched next; at least 60.                                                                                                                           |
| `lookahead_episodes` | `3`                           | Episodes to prepare beyond each next episode.                                                                                                                                                  |
| `recommendations`    | `5`                           | Top recommendations to prepare.                                                                                                                                                                |
| `encode_video`       | `["av1", "h265", "h264"]`     | Codecs to encode to, preferred first. Each device gets the first it decodes; codecs ffmpeg or the GPU can't encode are skipped.                                                                |

## Photos

Each user an administrator allows can keep their own Photos library, private to them, administrators included. Everything in it is encrypted with `photos.key` in `data_dir`, made the first time a photo is stored. The server won't start if Photos libraries exist and that key is gone: back it up beside the photos ([`DEPLOYMENT.md`](DEPLOYMENT.md#backups)).

| Key                           | Default                    | Variable                             | Description                                                                                                                  |
| ----------------------------- | -------------------------- | ------------------------------------ | ---------------------------------------------------------------------------------------------------------------------------- |
| `photos.dir`                  | `photos/` under `data_dir` | `NOFLEX_PHOTOS_DIR`                  | Every Photos library, encrypted unless its owner chose otherwise. It holds originals, so put it on durable storage that's backed up, never on a cache volume. |
| `photos.original_grace_days`  | `30`                       | `NOFLEX_PHOTOS_ORIGINAL_GRACE_DAYS`  | Days an optimized photo's original is kept after it lands; a library may ask for fewer, never more.                       |
| `photos.abandon_upload_hours` | `168`                      | `NOFLEX_PHOTOS_ABANDON_UPLOAD_HOURS` | Hours an unfinished upload waits for the rest of its bytes. Until it's abandoned it counts against its owner's quota.        |

## Plugins

| Key                  | Default                      | Description                                                                                                                                                                                                                                                                                    |
| -------------------- | ---------------------------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `plugin.search_path` | the tiers below              | Folders searched in order for `.wasm` plugins; later ones shadow earlier ones. The default is a release bundle's `plugins/`, `/etc/noflex/plugins`, `/var/lib/noflex/plugins` and `$XDG_CONFIG_HOME/noflex/plugins` (on Windows, the bundle's, `%ProgramData%\NoFlex\plugins` and the user's). |
| `plugin.assets_dir`  | a release bundle's `assets/` | Folder of files plugins read through `host-assets`, and of [models](#models) placed by hand, each in a folder named for its pin. A pinned model is used from here when its hashes match, and otherwise downloaded. `just server model-fetch <dir>` fills one with every pinned model.                |
| `plugin.models_dir`  | `models/` under `data_dir`   | Embedding models an administrator adds from Administration → Indexing, downloaded from Hugging Face or copied in by hand: one folder per model, holding an ONNX graph and its `tokenizer.json`. Plugins read it as assets under `models/`. The server's own [models](#models) download into `pinned/` in it.      |

What each plugin may do beyond its sandbox (user events, libraries it reads or analyses, Photos previews, provider routes, public routes, durable events) isn't configuration: administrators [grant](PLUGINS.md#grants) it from Administration → Plugins → Access, and it applies at once.

### Durable plugin events

```toml
[plugin.durable_event_retry]
max_attempts = 5
initial_backoff_secs = 2
max_backoff_secs = 60
on_failure = "skip"
```

An administrator [grants](PLUGINS.md#grants) durable delivery by plugin and
topic (up to 32 across all plugins); the plugin must subscribe in its
manifest. `plugin.durable_event_retry` is the retry policy for every one.
The replayable topics are `scan-completed` and `media-file-changed` (files
added, updated or removed by the library scanner). Managed Photos and
playback events are excluded. A grant replaces live delivery for that pair
and includes retained occurrences, even ones the plugin may have seen through
the live path. Manifest scope filters still apply. Scan completions have a library scope, but no user or media kind. Other
subscriptions stay best-effort.

Delivery is ordered per plugin and topic and at least once within retention.
Deduplicate side effects by the envelope's event ID: an interruption between
performing an effect and acknowledging it can lead to another attempt. Restarts
resume from the saved position. A failing guest is retried with exponential
backoff and then skipped; `hold_until_expiry` instead blocks later events for
that pair until the failed one expires. Configure 1–10 total attempts and 1–3600
seconds of backoff.

Replay keeps each event for seven days, or until every plugin subscribed to its
topic has acknowledged it, whichever comes first. A topic nobody subscribes to
keeps the full seven days, so a new opt-in still replays the last week. Scan file counts are
exact, but each list of changed work IDs contains at most 128 entries. A plugin
unavailable for longer than seven days misses what expired meanwhile. Old
cursors are removed after 30 days of inactivity.

### `plugin.overrides.<id>`

```toml
[plugin.overrides.tmdb]
disabled = false
priorities.metadata.movie = 200
```

- `disabled = true` keeps the plugin from loading from any folder, so no hook, task, event or account link reaches it.
- `priorities.<hook>.<work kind>` overrides the priority the plugin's manifest declares. `0` excludes the plugin from that work kind.

### `plugin.per_plugin_config.<id>`

A free-form table handed to the plugin as a TOML document through `host_config::read()`.

Most first-party plugins are also set up from Administration → Plugins → Settings. A value set there wins over this table and the secret files, and the plugin reloads with it; resetting it there returns to the files' value. The form says where each value comes from and never shows a secret, only whether one is set.

### Plugin secrets

A plugin reads secrets from `<plugin-id>.toml` in a `secrets/` folder: `/etc/noflex/secrets/`, `/var/lib/noflex/secrets/`, then `$XDG_CONFIG_HOME/noflex/secrets/`, a later tier overriding an earlier one. On Windows it's `%ProgramData%\NoFlex\secrets\`, and in the container `/config/noflex/secrets/`.

| Plugin (file)                        | Keys                              | Notes                                                                                                                                                                                                                                      |
| ------------------------------------ | --------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------ |
| TMDb (`tmdb.toml`)                   | `api_key`                         | Optional: a shared key works out of the box, for non-commercial use only under TMDb's terms. Commercial use needs your own key and a TMDb license. Take the v4 read access token or v3 key from <https://www.themoviedb.org/settings/api>. |
| TheTVDB (`tvdb.toml`)                | `api_key`, `pin`                  | Optional: a shared key works out of the box. Your own is at <https://thetvdb.com/api-information>; `pin` is your subscriber PIN, for a user-supported key only.                                                                            |
| OMDb (`omdb.toml`)                   | `api_key`                         | Required, from <https://www.omdbapi.com/apikey.aspx> (a free key allows 1,000 lookups a day). Adds IMDb, Rotten Tomatoes and Metacritic ratings to titles with an IMDb id. OMDb's data is CC BY-NC 4.0, credited on every title it rates.  |
| OpenSubtitles (`opensubtitles.toml`) | `api_key`, `username`, `password` | `api_key` is required, from your OpenSubtitles.com account's API consumers page. Signing in raises the daily download quota to the account's. See its [README](../backend/plugins/noflex-subtitles-opensubtitles/README.md).               |
| Trakt (`trakt.toml`)                 | `client_id`, `client_secret`      | Required, from an API app you create at <https://trakt.tv/oauth/applications>.                                                                                                                                                             |
| OpenID Connect (`oidc.toml`)         | `client_secret`                   | See [OpenID Connect](#openid-connect).                                                                                                                                                                                                     |
| Webhook                              |                                   | See its [README](../backend/plugins/noflex-webhook/README.md).                                                                                                                                                                             |

```toml
# /var/lib/noflex/secrets/tvdb.toml
api_key = "replace-me"
pin = "replace-me"
```

OMDb looks up episodes too, one lookup each as each is identified or refreshed, with Rate episodes in its settings or:

```toml
[plugin.per_plugin_config.omdb]
episodes = true
```

### OpenID Connect

Register `${public_url}/auth/oidc/callback` with the identity provider, put `client_secret` in `oidc.toml` in a secrets tier, and configure:

```toml
[plugin.per_plugin_config.oidc]
issuer = "https://identity.example.com"
client_id = "noflex"
scopes = "openid profile email"                   # the default; must include `openid`
token_endpoint_auth_method = "client_secret_basic" # or "client_secret_post"; unset prefers basic among the provider's methods
```

- The issuer and its discovered endpoints must use HTTPS, except loopback HTTP.
- Providers on a LAN or loopback address (Authentik, Keycloak, Authelia) work: the plugin declares `http.private-network`.
- Accounts match only by the verified issuer and subject, never by email address or username.
- Logins reach only accounts that linked the identity, unless `external_auth.auto_provision` is on.

## Metadata

### `metadata.rating_sources`

```toml
[metadata]
rating_sources = ["imdb", "metacritic", "tmdb"] # default: unset, from the plugins
```

- A title's one rating, out of 10, comes from the first source in this list that it has. That rating is what the rating filter, smart lists and recommendations compare, and what a card shows.
- Every source a plugin reports (`imdb`, `tmdb`, `rotten-tomatoes`, `metacritic`, ...) is still shown on the title's page on its own scale. An unlisted source never supplies the one rating, and a title with no listed source has none.
- Unset, the list is the community scores the loaded plugins rank in their manifests, which for the shipped plugins is `["imdb", "tmdb", "tvdb", "musicbrainz"]`. A critics' aggregate or a share of positive reviews measures something else, so none is ranked. It follows plugins as they're installed and removed.
- Changes to the list apply to every title at the next start. A rating set by hand from a title's admin sheet is locked and stays.
- Each entry must be a slug: lowercase letters, digits and hyphens.

## Models

Photos' models, music's and the works' search model are pinned by hash in [`packaging/photo-models.toml`](../packaging/photo-models.toml), [`packaging/music-models.toml`](../packaging/music-models.toml) and [`packaging/model.toml`](../packaging/model.toml), and the server downloads each into `pinned/` in `plugin.models_dir` (`models/` under `data_dir`) the first time it's needed: Photos' once anyone has a Photos library, music's once a music library exists, the search model when the `local-embeddings` plugin first asks for it. A model already in `plugin.assets_dir` with matching hashes is used instead. [`DEPLOYMENT.md`](DEPLOYMENT.md#photos-models) says what's sent and how to place them by hand.

| Key               | Default | Variable                 | Description                                                                                                                                                                                                  |
| ----------------- | ------- | ------------------------ | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------ |
| `models.download` | `true`  | `NOFLEX_MODELS_DOWNLOAD` | Download a model the first time it's needed. Off, a model downloads only when an administrator asks under Administration → Photos → Models, and placed models are used either way.                          |
| `models.mirror`   | unset   | `NOFLEX_MODELS_MIRROR`   | An `http` or `https` base URL to download from in place of each pin's host, serving `<mirror>/<dir>/<file>` as an assets folder lays them out. Hashes are checked all the same, so it needn't be trusted. |

A model whose license doesn't allow redistributing it (Photos' face model) downloads only once an administrator accepts its terms in that list, whatever `models.download` says.

## Search

| Key                          | Default | Description                                                                                                                                                                                                                                                                                                             |
| ---------------------------- | ------- | ----------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `search.device`              | `cpu`   | Where local search embeddings run unless an administrator chose otherwise in Administration → Acceleration: `cpu`, `gpu`, `npu` or `auto`. Auto tries the NPU, then the GPU, then the CPU. A device needs a provider built into ONNX Runtime or an [accelerator pack](#accelerators) that drives it. |
| `search.onnxruntime_library` | unset   | The ONNX Runtime library to load in place of the bundle's, such as Microsoft's CUDA build for a data-centre GPU. Unset uses `ORT_DYLIB_PATH`, then a release bundle's, then the system's. Packs load into whichever it is.                                                                                                |
| `search.threads`             | `0`     | CPU threads per inference run; `0` is half the physical cores.                                                                                                                                                                                                                                                          |
| `search.batch_size`          | `8`     | Works embedded per batch, at most 64. A batch can't be interrupted, so this bounds how long a search or transcode waits for the CPU.                                                                                                                                                                                    |
| `search.busy_percent`        | `30`    | A batch starts only while everything else, ffmpeg included, uses less of the host's CPU than this and [pressure](#host-pressure) is normal. A host that stays busy still gets a batch every ten minutes, or every hour while pressure is critical. An embeddings API set from the Indexing tab doesn't wait.            |

Auto picks the first device that can load the model. It doesn't benchmark them. If no requested accelerator can load it, search falls back to the CPU and logs a warning.

A GPU can index batches much faster but take longer to load the model: around ten seconds on an Arc A380, against a second or two on a CPU. So the server loads search's model soon after it starts, and again when its device changes, and keeps it loaded. The model holds about 1.2 GB of RAM, on a GPU as well as its VRAM, so it's loaded ahead of a search only on a host that can spare 2 GiB, and unloaded like any other when [memory runs short](#host-pressure). Every other model loads when first needed and unloads after about 15 minutes without use. Check Administration → Acceleration for the provider in use and the server log's `inference: model loaded` entry for the load time (`elapsed_ms`).

## Accelerators

Most models default to the CPU. Administration → Acceleration lists the host's GPUs and NPUs, what can drive each and which device each model uses. ONNX Runtime in a release bundle is the CPU build; accelerator packs, vendors' providers built as plugins, load into it:

| Pack              | Drives                                                         | Comes                                          | Needs on the host                                                           |
| ----------------- | -------------------------------------------------------------- | ---------------------------------------------- | --------------------------------------------------------------------------- |
| WebGPU            | Any GPU with a Vulkan or Metal driver: NVIDIA, AMD, Intel, Apple | In Linux and macOS bundles                    | A Vulkan driver (Mesa, or NVIDIA's), and the Vulkan loader (`libvulkan.so.1`) |
| NVIDIA TensorRT for RTX | GeForce RTX and RTX PRO GPUs, RTX 20 series and newer    | Downloaded on request, 145 MB                  | The NVIDIA driver                                                           |
| Intel OpenVINO    | Arc and integrated GPUs, Core Ultra NPUs                       | Downloaded on request, 50 MB (Linux x64, Windows) | Intel's compute runtime for the GPU; the NPU driver for the NPU          |

- **Windows:** bundles ship the DirectML build of ONNX Runtime instead, which drives NVIDIA, AMD and Intel GPUs through Direct3D 12 with nothing more installed. The packs above download there too.
- **macOS:** the bundle's ONNX Runtime reaches the GPU and Neural Engine through Core ML.
- **AMD on Linux:** WebGPU. For AMD's own MIGraphX, point `search.onnxruntime_library` at an ONNX Runtime built with it, on a host with ROCm.

Each pack is its vendor's wheel on PyPI, pinned by checksum in `packaging/accelerators.toml`, and downloads only when an administrator asks, into `accelerators/` under `data_dir`. The server's own copies of compiled models go under `cache_dir`. On NixOS a downloaded pack can't find the system's libraries; the module's `services.noflex.accelerators` builds them instead.

| Key                    | Default | Description                                                                                                                                                       |
| ---------------------- | ------- | ----------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `inference.packs_dir`  | unset   | Packs the host provides, one folder each named by its id (`webgpu/`, `openvino/`), as the NixOS module lays them out. Found before the bundle's and downloaded ones. |

## Host pressure

Every two seconds the server rates each of CPU, memory, disk and network as **normal**, **elevated** or **critical**. The highest is the host's level, shown with its reasons in Administration → Resources and exported as `noflex_host_pressure_level`.

Pressure is how background work makes way for everything else: other programs, playback and scans. Above normal, background work waits on the resources it uses, and memory holds back all of it:

- Network: the metadata, artwork and ratings sweeps.
- CPU and disk: trickplay, episode thumbnails, film art, intro and credits detection, plugins' media analysis, Photos' pictures, edits, copies, imports and encryption, and starting an optimized version.
- CPU: Photos' analysis and grouping, and the search embedding sweep.
- Everything: plugins' scheduled tasks, `more` continuations, queued payloads and event deliveries.

A running optimized version continues. Work someone is waiting on (searches, identifying a title by hand, playback, sign-in) never waits.

| Resource | Elevated                                                                     | Critical                                     |
| -------- | ---------------------------------------------------------------------------- | -------------------------------------------- |
| CPU      | other work ≥ 50% (30% during playback)                                       | ≥ 85%                                        |
| Memory   | < 15% available, or tasks stalled on memory > 10% (PSI)                      | < 7% available, or all tasks stalled > 5%    |
| Disk     | a NoFlex disk ≥ 70% busy (50% during playback), or tasks stalled on IO > 25% | ≥ 95% busy, or all tasks stalled on IO > 25% |
| Network  | ≥ 3% of TCP segments resent (2% during playback)                             | never                                        |

- Other work is CPU used by everything but the server's own process and the ffmpeg its background work starts; playback's ffmpeg counts as other work. Disk readings leave out the background work's share of the disks' traffic, so a sweep's own reads never hold back the next.
- Under a cgroup limit lower than the host's memory (a container, a systemd `MemoryMax=`), memory is judged against that limit, counting reclaimable page cache as available.
- Network pressure is congestion, since a link's capacity can't be known without testing it: retransmissions, once at least 500 TCP segments went out in the sample.
- CPU, disk and network rise after two samples in a row, memory at once. A level drops after 30 seconds below it.
- PSI and TCP counters are Linux-only. Elsewhere memory is judged by what's available, and network never raises pressure.
- While memory is critical, each plugin runs at most 8 calls at once, idle plugins that have grown are recycled (`pressure.reclaim`), and models unused for a minute are unloaded, search's included. While it's elevated, search's model unloads after 15 minutes without use, as the others always do.

| Key                       | Default | Description                                                                                                                                                                                                                                                                                                            |
| ------------------------- | ------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `pressure.max_defer_secs` | `600`   | Longest background work waits for an elevated host before running anyway, one task at a time; six times this while critical. An administrator's choice of what the server prioritizes, in Administration, overrides it.                                                                                                |
| `pressure.reclaim`        | `true`  | While memory is critical, recycle plugins idle for 30 seconds whose memory grew by 0.5% of the host's (at least 8 MiB, always at 128 MiB), and unload idle models. Without it, search's model stays loaded however short memory runs. A plugin's memory never shrinks while it runs, so recycling is the only way to get it back. A recycled plugin is left alone for ten minutes. |

### Taking turns

Trickplay, episode thumbnails, film art, intro and credits detection, and plugins' media analysis each read media files whole. On a spinning disk two at once only slow each other, so they take turns, one item at a time across all of them, and none starts while a library scans: a new library's titles appear first. Episode thumbnails and film art go first, as they're quick and the first thing anyone sees; the rest alternate item by item. An optimized version starts only when none of them is waiting. Administration → Indexing shows a task waiting its turn or for a scan as *Queued*.
