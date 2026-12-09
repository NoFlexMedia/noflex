# The flake passes itself, for the packages it builds.
self:
{ config, lib, pkgs, ... }:

let
  cfg = config.services.noflex;
  packages = self.packages.${pkgs.stdenv.hostPlatform.system};
  firstPartyPlugins = import ./plugins.nix;
  # Once loaded, each offers viewers something or acts on every event, which
  # only works after the operator has set it up.
  offByDefault = [ "oidc" "trakt" "webhook" "maptiles" "audio-levels" "radarr" "sonarr" "seerr" "googlebooks" "music-planner" "opensubsonic" ];
  enabledPlugins = lib.filterAttrs (_: plugin: plugin.enable) cfg.plugins;
  pluginDir = pkgs.linkFarm "noflex-plugins" (lib.mapAttrsToList
    (id: plugin: {
      name = "${id}.wasm";
      path = "${plugin.package}/${id}.wasm";
    })
    enabledPlugins);
  # First, so a plugin in pluginPath shadows the first-party copy.
  searchPath = lib.optional (enabledPlugins != { }) pluginDir ++ cfg.pluginPath;
  acceleratorPacks = import ./accelerators.nix { inherit pkgs; };
  packsDir = pkgs.symlinkJoin {
    name = "noflex-accelerators";
    paths = map (id: acceleratorPacks.${id}) cfg.accelerators;
  };
in
{
  options.services.noflex = {
    enable = lib.mkEnableOption "the NoFlex media server";

    package = lib.mkOption {
      type = lib.types.package;
      default = packages.noflex;
      defaultText = lib.literalExpression "noflex.packages.\${system}.noflex";
      description = "The noflex package to use.";
    };

    user = lib.mkOption {
      type = lib.types.str;
      default = "noflex";
      description = "User account under which NoFlex runs.";
    };

    group = lib.mkOption {
      type = lib.types.str;
      default = "noflex";
      description = "Group under which NoFlex runs.";
    };

    bind = lib.mkOption {
      type = lib.types.str;
      default = "0.0.0.0:28793";
      description = "Address and port the server binds to.";
    };

    localUrls = lib.mkOption {
      type = lib.types.listOf lib.types.str;
      default = [ ];
      example = [ "http://192.168.1.10:28793" ];
      description = ''
        Base URLs clients on the server's own network reach it at, best first,
        for media to skip the round trip through the router. Empty derives them
        from `bind`; an administrator's list in the web UI overrides either.
      '';
    };

    dataDir = lib.mkOption {
      type = lib.types.path;
      default = "/var/lib/noflex";
      description = "Directory for persistent data (database, embeddings).";
    };

    cacheDir = lib.mkOption {
      type = lib.types.path;
      default = "/var/cache/noflex";
      description = "Directory for transient caches (transcodes, images).";
    };

    mediaPaths = lib.mkOption {
      type = lib.types.listOf lib.types.path;
      default = [ ];
      example = [ "/media/movies" "/media/shows" "/media/music" ];
      description = "Media directories the user has granted read access to.";
    };

    configFile = lib.mkOption {
      type = lib.types.path;
      default = "/etc/noflex/config.toml";
      description = "Path to the noflex configuration file.";
    };

    openFirewall = lib.mkOption {
      type = lib.types.bool;
      default = false;
      description = "Open the configured port in the firewall.";
    };

    logLevel = lib.mkOption {
      type = lib.types.str;
      default = "info";
      example = "info,noflex=debug";
      description = "Log filter, in `RUST_LOG` syntax.";
    };

    logFile = lib.mkOption {
      type = lib.types.nullOr lib.types.path;
      default = null;
      example = "/var/log/noflex/noflex.log";
      description = "File to append log lines to instead of the journal. NoFlex never rotates it.";
    };

    hwaccel = lib.mkOption {
      type = lib.types.enum [ "none" "auto" "vaapi" "videotoolbox" "nvenc" "qsv" "amf" "mf" ];
      default = "auto";
      description = "Hardware-accelerated transcode backend.";
    };

    ffmpeg = lib.mkOption {
      type = lib.types.nullOr lib.types.package;
      default = null;
      example = lib.literalExpression "pkgs.ffmpeg-full";
      description = ''
        An ffmpeg to run instead of the package's, which is the build every
        NoFlex release bundles. It needs every encoder and filter
        `cargo xtask ffmpeg-verify` checks for.
      '';
    };

    plugins = lib.mapAttrs
      (id: plugin: {
        enable = lib.mkOption {
          type = lib.types.bool;
          default = !(lib.elem id offByDefault);
          description = "Whether to load the first-party ${plugin.display_name} plugin.";
        };
        package = lib.mkOption {
          type = lib.types.package;
          default = packages."plugin-${id}";
          defaultText = lib.literalExpression "noflex.packages.\${system}.plugin-${id}";
          description = "The package holding `${id}.wasm`.";
        };
      })
      firstPartyPlugins;

    pluginPath = lib.mkOption {
      type = lib.types.listOf lib.types.path;
      default = [ "/etc/noflex/plugins" "/var/lib/noflex/plugins" ];
      description = ''
        Directories the plugin host scans for plugins beyond the enabled
        first-party ones. A plugin here shadows a first-party one of the same id.
      '';
    };

    offlineModels = lib.mkOption {
      type = lib.types.bool;
      default = false;
      description = ''
        Put Photos' and music's models in the default `pluginAssetsDir` from
        the Nix store, for a server that can't reach their hosts. Otherwise
        the server downloads them into its data directory the first time
        Photos or music needs them. Either way the face model, whose weights' terms are
        non-commercial, waits for an administrator (or
        `packages.photos-face-model`).
      '';
    };

    pluginAssetsDir = lib.mkOption {
      type = lib.types.nullOr lib.types.path;
      default =
        if cfg.offlineModels
        then packages.assets-offline
        else packages.assets;
      defaultText = lib.literalExpression "noflex.packages.\${system}.assets, or assets-offline with offlineModels";
      description = ''
        Directory of the models plugins and Photos read: the built-in embedding
        model and Photos' gazetteer, and with `offlineModels` Photos' and
        music's models. A pinned model placed here is used when its hashes
        match; one missing is downloaded into the data directory when first
        needed. Models an administrator adds live under `models/` in dataDir.
      '';
    };

    accelerators = lib.mkOption {
      type = lib.types.listOf (lib.types.enum [ "webgpu" "openvino" "nv-tensorrt-rtx" ]);
      default = lib.optional (acceleratorPacks ? webgpu) "webgpu";
      defaultText = lib.literalExpression ''[ "webgpu" ]'';
      example = [ "webgpu" "openvino" ];
      description = ''
        Accelerator packs that let models run on GPUs and NPUs; each kind of
        model still runs on the CPU until an administrator picks a device.
        `webgpu` drives any GPU with a Vulkan driver (`hardware.graphics`);
        `openvino` Intel Arc and integrated GPUs (with `intel-compute-runtime`
        in `hardware.graphics.extraPackages`) and Intel NPUs; `nv-tensorrt-rtx`
        NVIDIA RTX GPUs (`hardware.nvidia`), and is unfree. Packs an
        administrator downloads in the web client can't run on NixOS.
      '';
    };

    backupDir = lib.mkOption {
      type = lib.types.nullOr lib.types.path;
      default = null;
      example = "/var/backups/noflex";
      description = "If set, run scheduled backups into this directory.";
    };

    backupIntervalHours = lib.mkOption {
      type = lib.types.int;
      default = 0;
      description = "Hours between scheduled backups. 0 = run once at startup.";
    };

    backupKeep = lib.mkOption {
      type = lib.types.int;
      default = 7;
      description = "How many old backups to keep on disk.";
    };
  };

  config = lib.mkIf cfg.enable {
    users.users.${cfg.user} = {
      isSystemUser = true;
      group = cfg.group;
      home = cfg.dataDir;
    };
    users.groups.${cfg.group} = { };

    systemd.tmpfiles.rules = [
      "d ${cfg.dataDir}  0750 ${cfg.user} ${cfg.group} -"
      "d ${cfg.cacheDir} 0750 ${cfg.user} ${cfg.group} -"
    ] ++ lib.optional (cfg.backupDir != null)
      "d ${toString cfg.backupDir} 0750 ${cfg.user} ${cfg.group} -"
    ++ lib.optional (cfg.logFile != null)
      "d ${dirOf (toString cfg.logFile)} 0750 ${cfg.user} ${cfg.group} -";

    systemd.services.noflex = {
      description = "NoFlex media server";
      wantedBy = [ "multi-user.target" ];
      after = [ "network-online.target" ];
      wants = [ "network-online.target" ];

      # Names from ENV_KEYS in noflex-server's config.rs; a test there fails
      # on any it doesn't read.
      environment = {
        NOFLEX_BIND = cfg.bind;
        NOFLEX_DATA_DIR = toString cfg.dataDir;
        NOFLEX_CACHE_DIR = toString cfg.cacheDir;
        NOFLEX_TRANSCODER_HWACCEL = cfg.hwaccel;
        NOFLEX_CONFIG_FILE = toString cfg.configFile;
        NOFLEX_LOG_LEVEL = cfg.logLevel;
      } // lib.optionalAttrs (cfg.localUrls != [ ]) {
        NOFLEX_LOCAL_URLS = lib.concatStringsSep "," cfg.localUrls;
      } // lib.optionalAttrs (searchPath != [ ]) {
        NOFLEX_PLUGIN_SEARCH_PATH = lib.concatStringsSep ":" (map toString searchPath);
      } // lib.optionalAttrs (cfg.accelerators != [ ]) {
        NOFLEX_INFERENCE_PACKS_DIR = toString packsDir;
      } // lib.optionalAttrs (cfg.pluginAssetsDir != null) {
        NOFLEX_PLUGIN_ASSETS_DIR = toString cfg.pluginAssetsDir;
      } // lib.optionalAttrs (cfg.logFile != null) {
        NOFLEX_LOG_FILE = toString cfg.logFile;
      } // lib.optionalAttrs (cfg.backupDir != null) {
        NOFLEX_BACKUP_DIR = toString cfg.backupDir;
        NOFLEX_BACKUP_INTERVAL_HOURS = toString cfg.backupIntervalHours;
        NOFLEX_BACKUP_KEEP = toString cfg.backupKeep;
      } // lib.optionalAttrs (cfg.ffmpeg != null) {
        # noflex_core::bundle::ffmpeg_tool reads these ahead of anything bundled.
        FFMPEG_BIN = "${cfg.ffmpeg}/bin/ffmpeg";
        FFPROBE_BIN = "${cfg.ffmpeg}/bin/ffprobe";
      };
      serviceConfig = {
        ExecStart = "${lib.getExe cfg.package}";
        User = cfg.user;
        Group = cfg.group;
        Restart = "on-failure";
        RestartSec = "5s";
        # VAAPI and QSV open the GPU's render node.
        SupplementaryGroups = [ "render" "video" ];

        # Hardening.
        ProtectSystem = "strict";
        ProtectHome = true;
        PrivateTmp = true;
        NoNewPrivileges = true;
        ReadWritePaths = [ cfg.dataDir cfg.cacheDir ]
          ++ lib.optional (cfg.backupDir != null) (toString cfg.backupDir)
          ++ lib.optional (cfg.logFile != null) (dirOf (toString cfg.logFile));
        ReadOnlyPaths = cfg.mediaPaths;
        StateDirectory = baseNameOf cfg.dataDir;
        CacheDirectory = baseNameOf cfg.cacheDir;
      };
    };

    networking.firewall = lib.mkIf cfg.openFirewall {
      allowedTCPPorts = [
        (lib.toInt (lib.last (lib.splitString ":" cfg.bind)))
      ];
    };
  };
}
