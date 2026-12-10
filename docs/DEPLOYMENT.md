# Deployment

Every release has the server for Linux on x86_64 and arm64, and for Windows on x86_64, each with its own ffmpeg, plugins and search model. Settings are in [`CONFIGURATION.md`](CONFIGURATION.md); what each hardware accelerator needs from the host is in [`PACKAGING.md`](PACKAGING.md#what-the-host-provides).

| Install                               | For                                                | Config                             | Data                                   |
| ------------------------------------- | -------------------------------------------------- | ---------------------------------- | -------------------------------------- |
| [Container](#container)               | Docker, Podman, a NAS's app store, Unraid, TrueNAS | `/config/noflex/config.toml`       | `/data`, `/cache`                      |
| [.deb or .rpm](#debian-ubuntu-fedora) | Debian, Ubuntu, Fedora, RHEL and their relatives   | `/etc/noflex/config.toml`          | `/var/lib/noflex`, `/var/cache/noflex` |
| [Bundle](#any-linux-from-the-bundle)  | any Linux with glibc 2.28 or newer                 | `/etc/noflex/config.toml`          | as you set it                          |
| [Installer](#windows)                 | Windows 10 and 11                                  | `%ProgramData%\NoFlex\config.toml` | `%ProgramData%\NoFlex`                 |
| [NixOS module](#nixos)                | NixOS                                              | the module's options               | `/var/lib/noflex`, `/var/cache/noflex` |

Each listens on port 28793. Open `http://<server>:28793`: the first visit creates the administrator's account, then a library.

## Container

`ghcr.io/noflexmedia/noflex` is built for amd64 and arm64 and tagged with each release's version, its `major.minor`, and `latest` for the newest release that isn't a pre-release. Copy [`packaging/container/compose.yaml`](../packaging/container/compose.yaml), point the media volume at your library, and run:

```sh
docker compose up -d
```

| Volume    | Holds                                                      |
| --------- | ---------------------------------------------------------- |
| `/config` | `noflex/config.toml`, `noflex/plugins/`, `noflex/secrets/` |
| `/data`   | the database, optimized versions, added models |
| `/cache`  | transcodes, images and embeddings, all rebuilt as needed   |
| `/media`  | your library, mounted read-only                            |

- The image runs as root unless given `user:`, which must own the volumes.
- For hardware transcoding, uncomment your card's GPU section in `compose.yaml`. Intel and AMD pass `/dev/dri` and the group that owns it; Nvidia needs the [NVIDIA Container Toolkit](https://docs.nvidia.com/datacenter/cloud-native/container-toolkit/) on the host.

## Debian, Ubuntu, Fedora

Download the package for your architecture from the [latest release](https://github.com/NoFlexMedia/noflex/releases), then:

```sh
sudo apt install ./noflex-server_<version>_amd64.deb     # or arm64
sudo dnf install ./noflex-server-<version>-1.x86_64.rpm  # or aarch64
sudo systemctl enable --now noflex
```

- The server installs to `/opt/noflex` and runs as the `noflex` account, which the package creates.
- The unit is hardened: the server reads media anywhere, home directories included, and writes only to `/var/lib/noflex` and `/var/cache/noflex`. Give it another writable folder, such as a backup folder, in an override:

  ```sh
  sudo systemctl edit noflex
  # [Service]
  # ReadWritePaths=/srv/backups
  ```

- Upgrades leave `/etc/noflex/config.toml` alone. Installing the next package upgrades, and restarts the server if it was running. Removing the package stops the server and keeps its data.

## Any Linux, from the bundle

`noflex-<version>-server-<target>.tar.zst` unpacks into a folder that runs as it is: `./noflex-server`. To run it as a service the way the packages do, unpack it into `/opt/noflex` and install the files in its `linux/`:

```sh
sudo mkdir -p /opt/noflex
sudo tar --zstd -xf noflex-<version>-server-x86_64-unknown-linux-gnu.tar.zst -C /opt/noflex --strip-components=1
cd /opt/noflex/linux
sudo install -Dm644 noflex.service /etc/systemd/system/noflex.service
sudo install -Dm644 noflex.sysusers /etc/sysusers.d/noflex.conf
sudo install -Dm644 config.toml /etc/noflex/config.toml
sudo systemd-sysusers && sudo systemctl daemon-reload && sudo systemctl enable --now noflex
```

## Windows

`noflex-<version>-server-windows-x64-setup.exe` installs the server under Program Files as the `NoFlex` service, which starts with Windows and restarts after a failure. It opens port 28793 in the firewall and adds NoFlex to the Start menu. The installer isn't signed, so SmartScreen asks before running it.

- The config is `%ProgramData%\NoFlex\config.toml`, which upgrades leave alone, and the log is `%ProgramData%\NoFlex\logs\noflex.log`. After editing the config, run `sc stop NoFlex`, then `sc start NoFlex`.
- `%ProgramData%\NoFlex` is open only to SYSTEM and Administrators, as the database holds keys to the servers people link.
- The service runs as LocalSystem, which reads local drives but not network shares or mapped drive letters. For a library on a share, use its `\\server\share` path and, in Services, set the service to log on as an account that can reach it.
- Uninstalling removes the service and the program and keeps `%ProgramData%\NoFlex`.
- Administration → Resources lacks what Linux's `/proc` provides: the disk activity graph, the split of CPU time into user, system and I/O wait, and the CPU of the server's ffmpeg, so NoFlex's CPU share counts the server alone. Free space for a library on a `\\server\share` path is missing too. Host pressure judges memory by what's available alone and never raises network pressure. A macOS server has the same gaps.

The `.zip` is the same bundle without an installer: `noflex-server.exe` runs in the foreground, and `noflex-server.exe service install`, run as an administrator, registers it as the service from wherever it is.

## NixOS

The flake's module, [`nix/module.nix`](../nix/module.nix), lists every option.

```nix
{
  services.noflex = {
    enable = true;
    dataDir = "/var/lib/noflex";
    cacheDir = "/var/cache/noflex";
    bind = "0.0.0.0:28793";
    openFirewall = true;
    mediaPaths = [ "/media/movies" "/media/shows" ];
    configFile = "/etc/noflex/config.toml";
  };

  # Let the host's media group read the media.
  users.users.noflex.extraGroups = [ "media" ];
}
```

- The unit is hardened: `ProtectSystem=strict`, `PrivateTmp`, `NoNewPrivileges`, `ReadWritePaths` limited to `dataDir`, `cacheDir` and `backupDir`, and `ReadOnlyPaths` covering `mediaPaths`.
- The module loads the first-party plugins from the flake, with the embedding model. All but `oidc`, `trakt`, `webhook`, `maptiles`, `radarr`, `sonarr`, `seerr`, `googlebooks`, `music-planner` and `opensubsonic` are on by default, since those need setting up first:

  ```nix
  {
    services.noflex.plugins = {
      oidc.enable = true;
      local-embeddings.enable = false; # also drops the model, about 300 MB
    };
  }
  ```

- `accelerators` picks the [accelerator packs](CONFIGURATION.md#accelerators) the module builds for the server, `[ "webgpu" ]` by default; packs downloaded from the web client can't run on NixOS. Each needs its driver set up:

  ```nix
  {
    services.noflex.accelerators = [ "webgpu" "openvino" ];   # Intel Arc: add intel-compute-runtime to hardware.graphics.extraPackages
    # services.noflex.accelerators = [ "webgpu" "nv-tensorrt-rtx" ];  # NVIDIA RTX: hardware.nvidia, and allowUnfree
  }
  ```

- A plugin in `pluginPath` (`/etc/noflex/plugins` and `/var/lib/noflex/plugins` by default) shadows a first-party one with the same id.
- Outside NixOS, the flake's `plugins` package is every first-party plugin in one folder, and `embeddings-model` is an assets folder holding the model.
- Photos' models download into `dataDir` when first needed, as elsewhere. For a host that can't reach their hosts, `services.noflex.offlineModels = true` puts them in the assets folder from the Nix store instead (the flake's `assets-offline` package, about 900 MB more).

## Adding a plugin

A plugin is a `.wasm` file in one of the server's plugin folders; the server loads it as soon as it appears. Later tiers shadow earlier ones:

| Tier    | Linux                             | Windows                        | Container                |
| ------- | --------------------------------- | ------------------------------ | ------------------------ |
| Bundled | `plugins/` beside the server      | the same                       | the same                 |
| System  | `/etc/noflex/plugins`             | `%ProgramData%\NoFlex\plugins` |                          |
| State   | `/var/lib/noflex/plugins`         |                                |                          |
| User    | `$XDG_CONFIG_HOME/noflex/plugins` |                                | `/config/noflex/plugins` |

`NOFLEX_PLUGIN_SEARCH_PATH` replaces the list; the NixOS module sets it to its first-party plugins followed by `pluginPath`. API keys go in a `secrets/` folder beside a tier's `plugins/` ([Plugin secrets](CONFIGURATION.md#plugin-secrets)). To build a first-party plugin from source:

```sh
nix develop --command sh -c 'cd backend && cargo xtask plugin-build tmdb'
install -Dm644 backend/plugins/noflex-metadata-tmdb/target/wasm32-wasip3/release/noflex_metadata_tmdb.wasm \
  /var/lib/noflex/plugins/tmdb.wasm
```

Writing one is covered in [`PLUGINS.md`](PLUGINS.md).

## Backups

Set `backup.dir` to a folder on another volume ([keys](CONFIGURATION.md#backups); `backupDir`, `backupIntervalHours` and `backupKeep` on NixOS). A backup runs at startup and every `backup.interval_hours`.

- Each `backup-<RFC3339>.sql` is a complete copy of the database, despite the extension, encrypted as the database is.
- To restore, stop the server, move `noflex.db` and any `noflex.db-*` files out of `data_dir`, copy the backup in as `noflex.db`, and start the server.
- **`database.key` in `data_dir` encrypts the database and its backups.** Back it up apart from them: without it neither opens, and the server refuses to start rather than make a new one. An unencrypted database has no key, and neither do its backups, which hold each user's keys to the servers they've linked: store those as you would passwords.
- `jwt.key` in `data_dir` signs sessions; without it, everyone signs in again. `optimized/` can be left out, as the server prepares versions again as needed.
- **`photos.key` in `data_dir` is the only way into every encrypted Photos library.** Back it up with the photos folder (`photos.dir`), but keep the copies apart: either alone is useless, together they're everyone's pictures. Lose the key and the encrypted photos are gone for good; the server refuses to start rather than make a new one. See [Photos](#photos) for saving a copy from the web client.
- **A scheduled backup is the database alone.** Once anyone keeps photos, back it up with the photos folder as one, as [Backing up Photos](#backing-up-photos) says.

### Encryption at rest

A new database is encrypted (AEGIS-256) under a fresh `database.key`, unless `database_encryption` is `false` ([keys](CONFIGURATION.md#server)). An administrator can encrypt an existing database, or stop, from the admin UI (`setDatabaseEncryption`):

- **The change happens at the next start**, which the server begins a moment after it's asked. Before the database opens, it's copied whole into `noflex-converting.db` beside it, sealed the new way, checked table by table and synced, and only then renamed over `noflex.db`. The server is unreachable while the copy is made, and needs free space for a second copy of the database.
- **The key follows the database.** Encrypting makes a fresh key as `database.key.new`, which becomes `database.key` once the encrypted database is in place; back it up then. Decrypting renames `database.key` to `database.key.retired-<unix seconds>` once the plain database is in place: backups made while it was encrypted open only with that key, so keep it (and its backed-up copy) for as long as you keep those backups.
- **A change that fails leaves the database and its key as they were.** The server starts as before, logs why, and `databaseEncryption.lastError` says it failed; it isn't tried again until asked.

## Photos

Each user's Photos library is encrypted on disk under keys the server holds, so the server can make thumbnails, search and share, unless its owner chose to keep it unencrypted (see [Encrypted or not](#encrypted-or-not)). A user's Locked Folder is always encrypted, and is the part the server can't open on its own.

### Encrypted or not

Each library's owner chooses, when they make it and later in its settings, whether its files are encrypted on disk. An administrator can require it per user (Users → Restrictions → Must encrypt photos on disk), which encrypts a library that isn't.

- **Encrypted** keeps the photos from anyone who takes the disks, reads a copy of the photos folder or browses the server's folders. The price is `photos.key`: lose it and the photos are gone, backups included.
- **Unencrypted** files are the photos as sent, named with their own extension (`<library>/<year>/<id>.jpg`), and the pictures and copies made from them likewise: any backup tool copies them and any viewer opens them, and nothing is lost with a key. Full-disk encryption (LUKS, FileVault, BitLocker, an encrypted ZFS dataset) still keeps them from a stolen disk, though not from someone on the running server.
- **Changing it converts the library in the background**, a photo at a time, as the background task *Photos encryption* (Administration → Indexing). Each file is written again in its new form beside the old one, read back and checked, and only then takes its place; the old one goes after. Every photo stays viewable throughout, a restart carries on where it stopped, and photos uploaded meanwhile arrive in the new form. Its owner sees how far it's got in the library's settings, and Administration → Photos shows each library's mode.
- A library turned unencrypted keeps its key until its last sealed file is converted; then the key goes, and `photos.key` is needed only by encrypted libraries and Locked Folders.
- A file's name says how it's kept: `.sealed` at the end is encrypted under its library's key, `.locked` under its Locked Folder's, and anything else is plain.

### Backing up Photos

A Photos library is three things that only work together: the database, which says which file is which photo and holds each user's key; the photos folder (`photos.dir`), which holds those files; and `photos.key` and `database.key` in `data_dir`, which open them. Back them up as one, at one moment:

- **A database and a photos folder from different moments don't match.** Photos uploaded in between are files nothing lists. Photos deleted, emptied from the trash, edited again, moved into or out of a Locked Folder, or whose original the storage saver let go in between point to files that are gone, and show as broken.
- **The keys don't change**, so copy them once, and keep them apart from the rest (see [Backing up the keys](#backing-up-the-keys)).
- **An unencrypted library's files are readable on their own**, so a copy of the photos folder alone still holds its photos (each file is the photo as sent, or a JPEG, AVIF or MP4 made from it), whatever happens to the keys or the database. A copy of it needs the care you'd give the photos themselves.

To back up:

1. Stop the server: `systemctl stop noflex`, `docker stop` on the container, or stop the NoFlex service on Windows.
2. Copy the database: `noflex.db` and any `noflex.db-*` files beside it in `data_dir`.
3. Copy the photos folder whole, keeping its owner and modes (`rsync -a`, or `cp -a`).
4. Start the server.

A filesystem snapshot (ZFS, btrfs, LVM) taken while the server runs is a backup too, as long as one snapshot covers `data_dir` and `photos.dir` at the same instant: take your copies from it. Two snapshots taken one after the other aren't a pair, and neither is a scheduled database backup with a copy of the photos folder made later.

To restore, in this order:

1. Stop the server.
2. Put the keys back: `database.key` and `photos.key` into `data_dir`, owned by the server's user with mode `0600`.
3. Move the photos folder aside and copy the backup in its place, with its owner and modes.
4. Move `noflex.db` and any `noflex.db-*` files out of `data_dir`, and copy the backup's in.
5. Start the server. It refuses to start if a key the database needs is missing, rather than make a new one. Open a few photos, and a Locked Folder, to check, then delete what you moved aside.

### What's encrypted

- **Every file in an encrypted Photos library is encrypted on disk**: originals, optimized copies, thumbnails and previews, edits, motion clips, uploads part-way sent, and Takeout archives while they import. Each has its own key, under its owner's key, under `photos.key`, and is sealed with XChaCha20-Poly1305 in 64 KiB pieces, so altering, reordering or cutting a file short makes it refuse to open rather than read wrong.
- **An unencrypted library's files are plain**, the same files at the same places, but every Locked Folder's are encrypted whatever its library says.
- **Everything else Photos knows is in the database**: dates and file names, cameras, where each photo was taken and the places named from it, ThumbHashes (a tiny blurred picture of each photo), the text read from photos, labels, the faces and pets found and people's names, how each photo looks for search, albums, comments and links. It's encrypted at rest only as the database is, under `database.key`.
- **A database made before NoFlex encrypted its database stays unencrypted**, and so do its backups. On such a server the pictures are still encrypted, but where they were taken, the text in them and everything else above is in the clear on disk.
- The map tiles Places has shown (`cache_dir/maptiles`, with the `maptiles` plugin on) aren't encrypted: they say which parts of the world people looked at, not which photos are where.
- The server decrypts photos in memory to make pictures, run its models and serve them. Whoever runs the server can see them; only a Locked Folder keeps them from the server itself, as below.

### Backing up the keys

- **Administration → Photos → Encryption keys** lists the key files the server can't run without and downloads each after you give your password again. Keep the copies offline or in a password manager, never beside the server's own backups, as a key plus a copy of the disks is everyone's photos.
- To restore one, stop the server, copy it into `data_dir` under the same name, owned by the server's user with mode `0600`, and start the server. It tightens a key readable by others to `0600` itself, and refuses one that isn't its own to fix.
- The server refuses to start when photos were encrypted under a key that's gone, rather than make a new one and strand them.

### What the Locked Folder protects

- A Locked Folder's photos are sealed under a second key, wrapped by its owner's passphrase with Argon2id and peppered with `photos.key`. The server holds the unwrapped key in memory only, for the session that unlocked it, for ten minutes at most; a restart locks every folder. Neither the unwrapped key nor the passphrase reaches the database, the disk or the client.
- That protects them from someone holding the server's disks or its backups, and from an administrator browsing the server or its database: locked photos are left out of the timeline, search, every listing and every administrator's view, and their files won't open without the owner's passphrase.
- It doesn't protect them from whoever runs the server. Someone who can change the server's code or read its memory can record the key while its owner has the folder open. A user who needs that has to keep those photos off a server they don't run.
- Nobody can recover a forgotten passphrase. Its owner can only delete the folder, and everything in it, and start again.

### Photos' models

Photos finds faces, pets, text and what's in a picture with models of about 900 MB, which releases don't carry.

- **They download the first time Photos needs them**: once anyone has a Photos library, each lands in `models/` under `data_dir`, from the host [`packaging/photo-models.toml`](../packaging/photo-models.toml) pins it on (Hugging Face), checked against its SHA-256. Nothing else is sent: no account, photo or server detail, and a generic `User-Agent`. An interrupted download resumes where it stopped, and a failed one is tried again later.
- **Administration → Photos → Models** shows each one: not downloaded, downloading and how far, ready, failed and why, or off. Until a feature's model is ready its pages say so, and photos are read once it is.
- **The face model's weights are for research only**, so it downloads only after an administrator reads its terms there and accepts them. Until then People finds no faces.
- `models.download = false` stops downloads the server starts by itself; an administrator can still start one from the Models list. `models.mirror` fetches from your own server instead ([`CONFIGURATION.md`](CONFIGURATION.md#models)).
- The works' search model, already in the bundle, downloads the same way when it's missing.
- **Music's sound model downloads once a music library exists**: LAION's CLAP, about 780 MB from [`packaging/music-models.toml`](../packaging/music-models.toml), the same way. It finds tracks, albums and artists that sound alike, searches music by a description of its sound, and tags moods and styles. It isn't in the Models list, so with `models.download = false` place it by hand.

#### Without internet access

Place the files yourself, and the server uses them once their hashes match:

1. On a machine with access, run `cargo xtask model-fetch <dir>` from a checkout of the release's source (`just server model-fetch <dir>`). It downloads every pinned model into `<dir>/<model>/`, checking each hash, and derives the gazetteer.
2. Copy `<dir>` to the server and set `plugin.assets_dir` to it, or copy its model folders into the existing assets folder. Each model is a folder named as its pin's `dir`, holding each file under its name, such as `yunet/face_detection_yunet_2023mar.onnx`.
3. Restart the server, or wait: it looks again when Photos next asks. A file whose hash doesn't match is logged and left alone.

The face model is in `<dir>` too; placing it is accepting its terms. Copying `<dir>` into `models/` under `data_dir` doesn't work: files there count only once the server has checked their download itself.

### Imports

- A Google Takeout's archives are kept in `photos.dir/.imports`, sealed for an encrypted library, until the import finishes, so the photos folder needs room for the archives and the photos at once.
- A server folder attached to someone's library is only read: the server's user needs read access to it, and nothing in it is changed or moved. The library keeps copies, encrypted if it is, which count towards what it takes up but aren't held to the user's storage limit, since an administrator chose them. Importing again takes only what's new.

## Deleted accounts

Anyone can delete their own account, from Account in the web client or You in the apps, and an administrator can delete anyone's.

- The account goes at once with everything that's theirs: sessions and API keys, watch history, devices, playlists, invites, linked services and servers, picture, and their Photos library. Their activity log entries, offline copies and photo files are cleared in the background, or at the next start if the server stops first.
- Backups and log files made earlier keep what they hold until they're pruned or rotated.
- **The last administrator deleting their account erases the server.** The apps and the web client warn twice first. Everyone is signed out, and the server restarts to empty its database, the transcode, image and embedding caches, `downloads/` in `data_dir`, and the optimized versions it made, then waits at first-run setup. Media files, the config file and backups stay. An erasure interrupted by a stop finishes at the next start, before anything else runs.
- Point each cache setting only at a folder that holds nothing else: erasure empties it whole.

## Account recovery

An administrator can reset any user's password from **Administration → Users** (`resetUserPassword`), which replaces the password and signs every device on that account out.

If no administrator can sign in, stop the server so the database is closed, then run the offline recovery command with the same config / `NOFLEX_DATA_DIR` and `database.key`:

```text
noflex-server reset-password <username> [--password-stdin]
```

Existing sessions on that account are revoked at once.

## Hardware transcoding

`transcoder.hwaccel` takes `none`, `auto` (the default), `vaapi`, `qsv`, `nvenc`, `amf`, `videotoolbox` or `mf` ([keys](CONFIGURATION.md#transcoding); `hwaccel` on NixOS).

- AMD cards use `amf` on Windows and `vaapi` on Linux.
- Intel GPUs use `qsv` on Windows and `vaapi` on Linux, which `auto` picks over `qsv` there: VAAPI keeps the picture on the GPU from decode to encode and tone-maps HDR there, where Quick Sync tone-maps on the CPU. On an Arc A380, VAAPI transcoded 1080p SDR 3× and 4K HDR10 6× faster. `qsv` still works when set.
- The startup probe is logged. The same GPU also decodes, for transcodes, trickplay, thumbnails and credits detection: each codec and bit depth it proves at startup is logged with `hardware decoding verified`, and anything else decodes on the CPU.
- A release bundle, the container image and the Nix package carry the same ffmpeg build. Otherwise ffmpeg must be on the `PATH`, or named by `FFMPEG_BIN` and `FFPROBE_BIN` (`services.noflex.ffmpeg` on NixOS). [`PACKAGING.md`](PACKAGING.md) says what each accelerator needs on the host.

## Remote access

NoFlex has no relay: media never passes through a third-party service. Use one of these.

### Mesh VPN

Tailscale or WireGuard puts clients on the server's private network, so nothing is public and the VPN handles encryption. Set `bind` to the tailnet interface's address, or firewall the port to it. TV clients with a Tailscale app work unchanged.

### Reverse proxy with TLS

NoFlex doesn't terminate TLS. Put nginx, Caddy or HAProxy in front:

```nginx
server {
  listen 443 ssl;
  server_name media.example.com;
  ssl_certificate /var/lib/acme/cert.pem;
  ssl_certificate_key /var/lib/acme/key.pem;

  # Streams are large, long-lived responses: don't buffer or cap them.
  client_max_body_size 0;
  proxy_buffering off;
  proxy_read_timeout 1h;

  location / {
    proxy_pass http://127.0.0.1:28793;
  }

  # GraphQL subscriptions (watch rooms, live admin gauges) need the WebSocket upgrade.
  location /graphql/ws {
    proxy_pass http://127.0.0.1:28793;
    proxy_http_version 1.1;
    proxy_set_header Upgrade $http_upgrade;
    proxy_set_header Connection "upgrade";
  }
}
```

Caddy's `reverse_proxy` forwards WebSocket upgrades by itself.

Set `public_url` to the proxy's address, and register `https://media.example.com/auth/<plugin-id>/callback` with each identity provider. External login is unavailable while `public_url` is missing or invalid, as forwarded host headers are never trusted for redirects:

```toml
public_url = "https://media.example.com"
```

- Everything uses one port: `/graphql` for the API, `/graphql/ws` for subscriptions (`graphql-transport-ws`), and `/stream/*`, `/images/*` and `/trickplay/*` for media.
- Players that can't set headers authenticate media requests with a `?token=` or `?api_key=` query parameter. The proxy must forward query strings (the default), and logs credentials unless you filter them.
- Rate-limit `/graphql` at the proxy: the `login` mutation is where passwords get guessed.
- Set [`local_urls`](CONFIGURATION.md#local_urls) so clients at home skip the router.

### Port forward

Only forward a port that serves TLS you terminate elsewhere. Never expose the plain-HTTP port to the internet.

## Updating

- **Container:** `docker compose pull && docker compose up -d`.
- **.deb or .rpm:** install the new release's package.
- **Windows:** run the new release's installer over the old one.
- **Bundle:** stop the server, unpack the new bundle over the old one, start it.
- **NixOS:** `nix flake update noflex`, then `nixos-rebuild switch`.

## Monitoring

- `/health`: a cheap storage check.
- `/healthz/deep`: storage, plugin host and ffmpeg; `503` if any fails.
- `/metrics`: Prometheus metrics, `noflex_host_pressure_level` among them.
- `/graphql`: the API, with GraphiQL on `GET`.
- Administration → Resources: CPU, memory, network and disks, live. Folder sizes are walked in the background, every minute and every 15 minutes for library folders, and a folder past two million files shows a lower bound. NoFlex's traffic counts its own connections and plugins' requests, so network-mounted libraries aren't in it. When the host is under [pressure](CONFIGURATION.md#host-pressure), a banner shows each resource's level and why, and background work waits.
- Logs: `journalctl -u noflex` under systemd, `docker compose logs` in a container, `%ProgramData%\NoFlex\logs\noflex.log` on Windows, and Administration → Logs everywhere.
