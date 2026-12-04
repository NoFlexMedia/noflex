# Configuration

NoFlex loads its configuration via [figment](https://docs.rs/figment) from
three layers, in order of decreasing precedence:

1. **`NOFLEX_*` environment variables** — highest precedence. Useful for
   container deployments and `systemd` units.
2. **User-tier TOML** — `$XDG_CONFIG_HOME/noflex/config.toml`, falling
   back to `~/.config/noflex/config.toml`, or the file `NOFLEX_CONFIG_FILE`
   names. This is where a typical installation puts its config.
3. **System-tier TOML** — `/etc/noflex/config.toml`. Read-only; the NixOS
   module writes it.

Env vars override the TOML files. Each scalar key has exactly one
variable, listed under **Env** in the reference below: `NOFLEX_` followed by
the key path upper-cased, with `.` replaced by `_`. The mapping is an explicit
table (because key names themselves contain `_`), so unlisted `NOFLEX_*`
variables are ignored. Arrays and maps (`transcoder.ladder`,
`plugin.overrides`, `plugin.per_plugin_config`, `metadata.rating_sources`) can
only be set in TOML, except `plugin.search_path`, which takes the platform's
path list, and `local_urls`, which takes URLs separated by commas or spaces.

```sh
NOFLEX_BIND=0.0.0.0:9999                    # -> bind
NOFLEX_LOG_LEVEL=info,noflex=debug         # -> log.level
NOFLEX_TRANSCODER_HWACCEL=vaapi            # -> transcoder.hwaccel
NOFLEX_LIVE_TV_RECORDING_CONCURRENCY=4     # -> live_tv.recording_concurrency
NOFLEX_EXTERNAL_AUTH_AUTO_PROVISION=true   # -> external_auth.auto_provision
```

## Full key reference

### `bind`
- **Type:** `string` (host:port)
- **Default:** `127.0.0.1:28793`
- **Env:** `NOFLEX_BIND`

The address the HTTP server binds to. Use `0.0.0.0` to listen on all
interfaces (do this in containers / behind a reverse proxy).

### `public_url`
- **Type:** absolute HTTP(S) URL (optional)
- **Default:** unset
- **Env:** `NOFLEX_PUBLIC_URL`

The externally reachable base URL used to construct external-auth callback
URIs, for example `https://media.example.com`. External login and identity
linking are unavailable until this is set to a valid URL: sign-in screens offer
no provider, and an invalid value is logged at startup. NoFlex does not infer
it from `Host` or forwarded headers.

The URL must not contain userinfo, a path, a query, or a fragment: NoFlex
(including its web app) must be served at the root of its origin, so
`https://media.example.com/noflex` is rejected. HTTPS is required except for
`localhost`, `127.0.0.1`, and `[::1]`, where HTTP is allowed for local
development. A trailing slash is ignored. Provider callback URIs have the form
`${public_url}/auth/<plugin-id>/callback`.

### `local_urls`
- **Type:** array of absolute HTTP(S) URLs
- **Default:** derived from `bind`
- **Env:** `NOFLEX_LOCAL_URLS` (separated by commas or spaces)

Where clients on the server's own network can reach it, for example
`["http://192.168.1.10:28793"]`. The apps play from the first one that answers
as this server, rather than going out through the router to `public_url` and
back in, which consumer routers do far slower than they switch traffic. Only
media bytes go there, each request carrying a token for that stream alone:
signing in and everything else stays on the address the app was given. The
web app can't use them from an HTTPS page; a browser at home can open a local
URL itself.

Left empty, they're derived from `bind`: a private address it's bound to, or,
bound to all interfaces (`0.0.0.0`, `::`), every private address of the host
but those of container bridges, at `bind`'s port over HTTP. A server bound to
loopback behind a reverse proxy has none until they're set: point them at the
proxy, or at a port the server listens on and the router doesn't forward. In a
container, set them to the host's address. Only signed-in clients are told.

```toml
local_urls = ["http://192.168.1.10:28793", "https://nas.lan"]
```

```sh
NOFLEX_LOCAL_URLS="http://192.168.1.10:28793,https://nas.lan"
```

On NixOS, set `services.noflex.localUrls`. An administrator can also list them
under Administration → Server → Local network, which takes effect at once and
overrides this key until the list is cleared.

### `external_auth.auto_provision`
- **Type:** boolean
- **Default:** `false`
- **Env:** `NOFLEX_EXTERNAL_AUTH_AUTO_PROVISION`

Whether an external login whose verified identity is not yet linked to any
NoFlex account creates a new (non-admin) account. When `false`, only
identities that an existing user has linked from their account settings can
log in; anyone else gets "no NoFlex account is linked to this identity; ask an
admin". Enable this only when every identity your provider will verify should
get access, since any of them can then create an account.

### `cross_origin`
- **Type:** boolean
- **Default:** `true`
- **Env:** `NOFLEX_CROSS_ORIGIN`

Whether to answer cross-origin requests, which lets web clients signed in to another NoFlex server connect here as a linked server. Requests still need this server's own credentials. Stays off until the first account exists, whatever this says, so a website can't reach the setup wizard through a visitor's browser. Native clients don't need it.

### `cast_sdk`
- **Type:** boolean
- **Default:** `false`
- **Env:** `NOFLEX_CAST_SDK`

Whether the web client may load Google's Cast sender script, which it needs to start a session on a Chromecast or a TV with Cast built in. Turning it on adds `https://www.gstatic.com/cast/sdk/libs/sender/` and Chrome's own copy of the script to the page's `script-src`, so the policy admits code from Google. Leave it off if nothing at home casts. The phone app and the TV apps don't use it.

### `data_dir`
- **Type:** path
- **Default:** XDG data dir (`~/.local/share/noflex` on Linux)
- **Env:** `NOFLEX_DATA_DIR`

The directory the SQLite database (`noflex.db`) lives in. The plugin
secrets store and the scan event log also live here.

An administrator can move this, `cache_dir` and `cache.transcode_dir` from
Administration → Server → Storage, or from the first-run flow's advanced step.
See [Moving folders from the admin UI](#moving-folders-from-the-admin-ui).

### `cache_dir`
- **Type:** path
- **Default:** XDG cache dir (`~/.cache/noflex` on Linux)
- **Env:** `NOFLEX_CACHE_DIR`

Transcode cache, image cache, and the embed model cache. Sized for
heavy IO; not backed up.

### `cache.transcode_dir`, `cache.image_dir`, `cache.embed_dir`, `cache.subtitle_dir`
- **Type:** path
- **Default:** `transcode/`, `image/`, `embed/`, `subtitles/` under `cache_dir`
- **Env:** `NOFLEX_CACHE_TRANSCODE_DIR`, `NOFLEX_CACHE_IMAGE_DIR`, `NOFLEX_CACHE_EMBED_DIR`, `NOFLEX_CACHE_SUBTITLE_DIR`

Move one cache onto a different volume, e.g. transcodes onto fast scratch
storage. The image cache holds downloaded artwork and generated thumbnails.
The subtitle cache holds subtitles viewers downloaded from a subtitle
plugin (such as OpenSubtitles); NoFlex never writes them into the media
folder. Give each a folder of its own: erasing the server, when its last
administrator deletes their account, empties them whole. A configured
transcode cache also holds offline copies.

### `cache.subtitle_keep_days`
- **Type:** integer
- **Default:** `30`
- **Env:** `NOFLEX_CACHE_SUBTITLE_KEEP_DAYS`

How long a downloaded subtitle is kept once nobody plays it. Serving it or
burning it in counts as playing it. A sweep at start and every six hours
removes those unused for longer, and any left behind when their media file
went; searching again downloads it afresh.

### `backup.dir`
- **Type:** path
- **Default:** empty (backups disabled)
- **Env:** `NOFLEX_BACKUP_DIR`

Directory for timestamped database backups (`backup-<RFC3339>.sql`, a
complete SQLite dump). Put it on a separate volume.

### `backup.interval_hours`
- **Type:** integer
- **Default:** `0`
- **Env:** `NOFLEX_BACKUP_INTERVAL_HOURS`

Hours between scheduled backups. A backup also runs at startup; `0` runs only
that one.

### `backup.keep`
- **Type:** integer
- **Default:** `7`
- **Env:** `NOFLEX_BACKUP_KEEP`

How many backups to keep. Older ones are pruned at the start of each run.

### `log.level`
- **Type:** `string` (RUST_LOG filter syntax)
- **Default:** `info`
- **Env:** `NOFLEX_LOG_LEVEL`

Standard `tracing` filter. `info,noflex=debug` keeps the third-party
crate noise down while debugging NoFlex itself. `NOFLEX_LOG`, when set, takes
its place, and an invalid filter logs at `info`. On NixOS, set
`services.noflex.logLevel`.

### `log.file`
- **Type:** path (optional)
- **Default:** stdout
- **Env:** `NOFLEX_LOG_FILE`

When set, log lines go to this file instead of stdout, appended to what's
there, and its directory is made if it's missing. The file is not rotated; use
logrotate, or leave it unset under systemd for the journal.

### `transcoder.hwaccel`
- **Type:** enum: `none | auto | vaapi | videotoolbox | mf | nvenc | qsv | amf`
- **Default:** `auto`
- **Env:** `NOFLEX_TRANSCODER_HWACCEL`

Hardware acceleration preference. `auto` probes the host at startup and
picks the best available. A backend counts as available once it has encoded a
frame, not merely because ffmpeg was built with it; an explicit choice that
fails that probe falls back as `transcoder.fallback` says.

### `transcoder.fallback`
- **Type:** enum: `auto | software`
- **Default:** `auto`
- **Env:** `NOFLEX_TRANSCODER_FALLBACK`

What to do when the chosen `hwaccel` is unavailable. `auto` falls back
to software encoding; `software` is a hard error.

### `transcoder.ladder`
- **Type:** array of `{max_pixels, video_codec, video_profile, audio_codec, container, bitrate_kbps}`
- **Default:** AV1 Main and HEVC Main at ~4K, ~1440p and ~1080p; H.264 High at those plus ~720p and ~480p
- **Env:** not supported (use TOML)

What a re-encode can produce. A rung is a video profile and the largest picture it carries, in luma samples (`8294400` is 3840×2160, and also holds a wider 4K picture that's less tall), at a bitrate. The smallest rung of the encode's codec that holds the picture is used, and its bitrate scales down with the picture's area. `video_profile` is a ceiling (`h264_high`, `h264_main`, `h264_baseline`, `hevc_main`, `av1_main`), since encodes are 8-bit: clients that decode less get their own best.

Live transcodes prefer codecs your hardware encoder has proven it can do at startup, in the order the ladder lists them, then H.264. Software HEVC and AV1 can't reliably keep up with playback, so they're only used for clients that can't decode H.264.

### `transcoder.tonemap_curve`
- **Type:** `hable` | `mobius` | `reinhard` | `spline` | `bt2390`
- **Default:** `hable`
- **Env:** `NOFLEX_TRANSCODER_TONEMAP_CURVE`

The curve HDR is mapped to SDR with when a client can't present the HDR itself. Administrators can override it under Administration → Transcoding. Tone-mapping runs on the GPU when ffmpeg has libplacebo and a working Vulkan driver, and on the CPU otherwise. `spline` and `bt2390` only exist on the GPU, so the CPU uses `hable` for them.

VAAPI tone-maps HDR10 and Dolby Vision with an HDR10 base layer with its driver's own tone-mapper where it has one (Intel's does; Mesa's doesn't), which takes no curve. HLG, Dolby Vision profile 5, a source without HDR10 mastering metadata, and Quick Sync tone-map on the CPU.

### `transcoder.optimize`
- **Type:** table
- **Env:** `NOFLEX_TRANSCODER_OPTIMIZE_<KEY>`, except `encode_video` (use TOML)

Smart transcoding: preparing versions in the background for titles users are likely to watch next, for devices that opt in from their account settings. Viewers can also mark a title, for those devices or just the one they're on; marks go ahead of every guess, first come first served, and are never evicted while they stand. `dir`, `max_storage_gb` and `max_version_gb` are defaults: administrators can override them under Administration → Transcoding.

| Key | Default | |
|---|---|---|
| `enabled` | `true` | Nothing is prepared until a device opts in. |
| `dir` | `optimized/` under `data_dir` | Where finished versions live. They take real disk, so don't point this at a cache volume. Changing it leaves existing versions where they are. |
| `max_storage_gb` | `200` | Versions nobody is likely to watch are evicted past this, least recently used first, and no new job starts while over it. A marked title waiting for space evicts guesses too. |
| `max_version_gb` | unset | Titles whose version is estimated larger than this aren't prepared. |
| `max_cpu_percent` | `40` | Jobs start only below this CPU use by other work, marked titles included, and while the host isn't under [pressure](#host-pressure). Jobs also wait for playback to end, and running jobs pause while anyone is watching. |
| `plan_interval_secs` | `900` | How often to work out what's likely to be watched next. |
| `lookahead_episodes` | `3` | Episodes to prepare beyond each next episode. |
| `recommendations` | `5` | Top recommendations to prepare. |
| `encode_video` | `["av1", "h265", "h264"]` | Codecs to encode to, preferred first. Each device gets the first it decodes. Ones ffmpeg or the GPU can't encode are skipped. |

### `plugin.search_path`
- **Type:** array of paths
- **Default:** `["/etc/noflex/plugins", "/var/lib/noflex/plugins", "<XDG_CONFIG_HOME>/noflex/plugins"]`
- **Env:** `NOFLEX_PLUGIN_SEARCH_PATH`, `:`-separated (`;` on Windows)

Directories searched in order for `.wasm` plugin components. Later
tiers shadow earlier ones.

### `plugin.assets_dir`
- **Type:** path (optional)
- **Default:** unset
- **Env:** `NOFLEX_PLUGIN_ASSETS_DIR`

Root directory served to plugins through the `host-assets.read-file` import
(embedding model weights, tokenizers, ...). When unset, the import reports
`unavailable`.

### `plugin.overrides.<id>`
- **Type:** table `{ disabled: bool, priorities: map of hook_name -> work_kind_name -> priority }`
- **Default:** empty
- **Env:** not supported (use TOML)

Per-plugin overrides. `disabled = true` keeps the plugin from loading at all,
from whichever plugin directory it's in, so no hook, task, event or account
link reaches it.
`priorities` overrides the priorities declared in the plugin's manifest; this
layer wins. A priority of `0` excludes the plugin for that work kind. Both
fields are optional.

```toml
[plugin.overrides.tmdb]
disabled = false
priorities.metadata.movie = 200
```

### `plugin.per_plugin_config.<id>`
- **Type:** table (free-form)
- **Default:** empty
- **Env:** not supported (use TOML)

Per-plugin settings, handed to the plugin as a TOML document through
`host_config::read()`.

Most first-party plugins can also be set up from the admin UI: Plugins,
then Settings on the plugin. A value set there wins over this table and
over the secret files below, and the plugin reloads with it; reset it
there to use the files' value again. The form says which values come
from `config.toml` or a secret file, and never shows a secret, only
whether one is set.

For the first-party OIDC plugin, register
`${public_url}/auth/oidc/callback` with the identity provider and configure:

```toml
[plugin.per_plugin_config.oidc]
issuer = "https://identity.example.com"
client_id = "noflex"
scopes = "openid profile email" # optional; this is the default; must include `openid`
# optional: "client_secret_basic" or "client_secret_post". Unset picks from the
# provider's advertised methods, preferring basic (the OIDC default).
token_endpoint_auth_method = "client_secret_basic"
```

Identity providers on a LAN or loopback address (Authentik, Keycloak,
Authelia) work out of the box: the plugin declares `http.private-network`.
Logins only reach existing accounts unless `external_auth.auto_provision` is
enabled.

Store the client secret in a flat `oidc.toml` file at one of the plugin
secret tiers (later tiers override earlier ones): `/etc/noflex/secrets/`,
`/var/lib/noflex/secrets/`, or `$XDG_CONFIG_HOME/noflex/secrets/`.

```toml
client_secret = "replace-me"
```

The issuer and discovered endpoints must use HTTPS, except for loopback HTTP
in development. NoFlex matches accounts only by the verified issuer and
subject; it never links an external identity by email address or username.

The first-party TMDb plugin works out of the box with NoFlex's shared API key,
which TMDb's terms allow for non-commercial use only. Commercial use needs your
own key and a license from TMDb. To use your own, take the v4 read access token
or the v3 key from <https://www.themoviedb.org/settings/api> and store it the
same way, as `tmdb.toml` in a secret tier:

```toml
api_key = "replace-me"
```

The first-party TheTVDB plugin also works out of the box with a shared key. To
use your own from <https://thetvdb.com/api-information>, store it as
`tvdb.toml`. `pin` is your subscriber PIN, only for a user-supported key:

```toml
api_key = "replace-me"
# pin = "replace-me"
```

The first-party OMDb plugin adds IMDb, Rotten Tomatoes and Metacritic ratings to
films and series that have an IMDb id. It needs your own key from
<https://www.omdbapi.com/apikey.aspx> (a free one allows 1,000 lookups a day),
set from its settings in the admin UI or stored as `omdb.toml` in a secret
tier. OMDb's data is licensed CC BY-NC 4.0, for non-commercial use, and the
plugin credits it on every title it rates. Rate episodes, in its settings or
as `episodes = true`, looks episodes up too, one lookup each, as each is next
identified or refreshed:

```toml
api_key = "replace-me"
```

```toml
[plugin.per_plugin_config.omdb]
episodes = true
```

The first-party Trakt plugin needs the credentials of an API app you create at
<https://trakt.tv/oauth/applications>, stored as `trakt.toml`:

```toml
client_id = "replace-me"
client_secret = "replace-me"
```

The webhook plugin's URL and token are in its
[README](../backend/plugins/noflex-webhook/README.md).

### `metadata.rating_sources`
- **Type:** array of strings
- **Default:** `["imdb", "tmdb", "tvdb", "musicbrainz"]`
- **Env:** not supported (use TOML)

The rating sources a title's one rating is taken from, first preferred. That
rating, out of 10, is what the rating filter, smart lists and recommendations
compare, and what a card shows. Each source a plugin reports
(`imdb`, `tmdb`, `rotten-tomatoes`, `metacritic`, ...) is kept apart and shown
on the title's page, on its own scale. A source left out of this list is still
shown there, but never supplies the one rating, and a title with none of the
listed sources has none. Community scores are the default: a critics'
aggregate or a share of positive reviews measures something else. Changes
apply at the next start, to every title. A rating set by hand from a title's
admin sheet is locked and stays.

```toml
[metadata]
rating_sources = ["imdb", "metacritic", "tmdb"]
```

### Live TV source URLs

Live TV M3U and XMLTV URLs are administrator-managed trusted destinations. They
must use HTTP or HTTPS, but may resolve to LAN tuners, private addresses, or
other internal hosts. NoFlex uses normal reqwest DNS resolution and does not
block private address ranges. Redirects are disabled, response bodies are
capped, and requests have finite connect and overall timeouts. Only configure
sources you trust the server to contact.

### `search.device`
- **Type:** enum: `cpu | gpu | npu | auto`
- **Default:** `cpu`
- **Env:** `NOFLEX_SEARCH_DEVICE`

Where the local embedding model runs. `gpu` tries CUDA, DirectML and CoreML; `npu`
tries OpenVINO's NPU and Qualcomm's QNN; `auto` tries NPU, then GPU, then CPU. Each
needs an ONNX Runtime built for it (see `search.onnxruntime_library`). Without one,
or without the hardware, the model runs on the CPU, logs a warning, and the
Indexing tab shows where it really is.

### `search.onnxruntime_library`
- **Type:** path (optional)
- **Default:** unset
- **Env:** `NOFLEX_SEARCH_ONNXRUNTIME_LIBRARY`

The ONNX Runtime shared library to load, such as a CUDA or OpenVINO build. Unset
uses `ORT_DYLIB_PATH`, then a release bundle's, then the system's.

### `search.threads`
- **Type:** integer
- **Default:** `0`
- **Env:** `NOFLEX_SEARCH_THREADS`

CPU threads per inference run. `0` uses half the physical cores.

### `search.batch_size`
- **Type:** integer
- **Default:** `8`
- **Env:** `NOFLEX_SEARCH_BATCH_SIZE`

Works embedded at a time, up to 64. A batch can't be interrupted, so this also
bounds how long a search or transcode waits for the CPU back.

### `search.busy_percent`
- **Type:** number
- **Default:** `30`
- **Env:** `NOFLEX_SEARCH_BUSY_PERCENT`

Indexing starts a batch only while everything else, ffmpeg included, uses less than
this share of the host's CPU, and the host's [pressure](#host-pressure) is normal. A
host that stays busy still gets one batch every ten minutes (an hour while pressure
is critical). An embeddings API (set from the Indexing tab) doesn't wait, since it
isn't using this host's CPU.

### Host pressure

Every two seconds the server judges how hard the host is working, as **normal**,
**elevated** or **critical**, for each of CPU, memory, disk and network. The
highest is the overall level, shown with its reasons in the Resources tab and
exported as `noflex_host_pressure_level`. Background work waits while it is above
normal: plugins' scheduled tasks, their `more` continuations and queued payloads;
the metadata, artwork, ratings and embedding sweeps; trickplay, episode
thumbnails, film art and intro and credits detection; and starting an optimized
version. A running optimized version isn't stopped. What someone is waiting
on (searches, identifying a title by hand, playback, sign-ins) never waits.

| Resource | Elevated                                                    | Critical                                          |
| -------- | ----------------------------------------------------------- | ------------------------------------------------- |
| CPU      | other work ≥ 50% (30% during playback)                      | ≥ 85%                                             |
| Memory   | < 15% available, or tasks stalled on memory > 10% (PSI)     | < 7% available, or all tasks stalled > 5%         |
| Disk     | a NoFlex disk ≥ 70% busy (50% during playback), or IO stalls | ≥ 95% busy, or all tasks stalled on IO > 25%     |
| Network  | ≥ 3% of TCP segments resent (2% during playback)            | never                                             |

- "Other work" is CPU used by everything but NoFlex's own process; ffmpeg counts.
- Memory is judged against the cgroup's limit when NoFlex runs under one lower
  than the host's memory (a container, a systemd `MemoryMax=`), counting its
  reclaimable page cache as available.
- There's no way to know a link's capacity without testing it, so network
  pressure is congestion: retransmissions while sending at least 1 Mbit/s.
- CPU, disk and network climb after two samples in a row, memory at once. A level
  is left after 30 seconds below it.
- PSI and TCP counters are Linux-only. Elsewhere memory is judged by what's
  available alone, and network never raises pressure.

While memory is critical, the server also runs at most 8 calls at once per plugin,
recycles idle plugins that have grown (see `pressure.reclaim`), and unloads search
models unused for a minute.

### `pressure.max_defer_secs`
- **Type:** integer
- **Default:** `600`
- **Env:** `NOFLEX_PRESSURE_MAX_DEFER_SECS`

Longest background work waits for an elevated host to quiet before running anyway,
one turn at a time; six times this while critical. A host that never quiets still
gets its tasks run, slowly.

### `pressure.reclaim`
- **Type:** boolean
- **Default:** `true`
- **Env:** `NOFLEX_PRESSURE_RECLAIM`

While memory is critical, recycle plugins idle for 30 seconds whose memory grew
past what they started with by 0.5% of the host's memory (at least 8 MiB, and
always at 128 MiB), and unload idle search models. A plugin's memory never
shrinks while it runs, so this is the only way to get it back. A recycled plugin
is left alone for ten minutes.

### `live_tv.recording_concurrency`
- **Type:** integer
- **Default:** `2`
- **Env:** `NOFLEX_LIVE_TV_RECORDING_CONCURRENCY`

Maximum number of recording ffmpeg child processes that may run at once.
Additional due recordings wait for a slot and use the remaining effective
recording window when they start.

### `scanner.debounce_ms`
- **Type:** integer
- **Default:** `500`
- **Env:** `NOFLEX_SCANNER_DEBOUNCE_MS`

How long the filesystem watcher waits after the last notify event
before triggering a rescan. Lower = snappier, higher = fewer rescans.

### `scanner.concurrency`
- **Type:** integer
- **Default:** `4`
- **Env:** `NOFLEX_SCANNER_CONCURRENCY`

How many `walk_videos` passes run in parallel during a full library
scan. Set to `1` on slow disks.

## Moving folders from the admin UI

Administration → Server → Storage shows where the data, cache and transcode
folders are, and where each value comes from: the environment, the config
file, the system config file, or the default.

- **What it can change.** A change is written to the user-tier config file
  (the one `NOFLEX_CONFIG_FILE` names, if set), keeping its comments. A
  folder set by a `NOFLEX_*` variable is locked, since the environment would
  override the file; so is every folder when the server can't write that file.
  The NixOS module sets `NOFLEX_DATA_DIR` and `NOFLEX_CACHE_DIR` and keeps the
  file read-only, so on NixOS these are changed in `services.noflex` instead.
  The page says which case applies.
- **When it applies.** At the next start. The page offers **Restart now**,
  which restarts the server in its own process and reads the config files
  again.
- **The data folder moves whole.** The new folder must be empty or not yet
  exist. Saving leaves a `.noflex-move-from` marker in it, and every start
  checks for one before opening the database, so the move happens however
  the server is restarted. Everything is renamed when both folders are on one
  filesystem. Otherwise it's copied first and the originals removed only after
  the whole copy succeeds, and the server can't be reached until then. If the
  move fails, the server keeps using the old folder, reports why on the page,
  and tries again at the next start.
- **Caches don't move.** A new cache or transcode folder starts empty and
  fills again as needed.

