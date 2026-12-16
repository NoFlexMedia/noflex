{
  description = "NoFlex - a self-hosted media server in Rust";

  inputs = {
    nixpkgs.url = "github:NixOS/nixpkgs/nixos-unstable";
    # Flutter and the Android SDK follow their own pin so bumping them never
    # rebuilds the server, and so the unfree Android license stays out of the
    # package set the server is built from.
    nixpkgs-flutter.url = "github:NixOS/nixpkgs/nixpkgs-unstable";
    flake-utils.url = "github:numtide/flake-utils";
    rust-overlay = {
      url = "github:oxalica/rust-overlay";
      inputs.nixpkgs.follows = "nixpkgs";
    };
    crane = {
      url = "github:ipetkov/crane";
    };
    # nixpkgs' sccache can't take a checkout's path out of rustc's cache keys.
    sccache = {
      url = "github:mozilla/sccache/v0.21.0";
      inputs.nixpkgs.follows = "nixpkgs";
      inputs.flake-utils.follows = "flake-utils";
    };
  };

  outputs = {
    self,
    nixpkgs,
    nixpkgs-flutter,
    flake-utils,
    rust-overlay,
    crane,
    sccache,
  }:
    flake-utils.lib.eachSystem ["x86_64-linux" "aarch64-linux" "x86_64-darwin" "aarch64-darwin"] (
      system: let
        pkgs = import nixpkgs {
          inherit system;
          overlays = [(import rust-overlay)];
        };

        # Use the toolchain pinned in backend/rust-toolchain.toml so the Nix build
        # matches the cargo build exactly.
        rustToolchain = pkgs.rust-bin.fromRustupToolchainFile ./backend/rust-toolchain.toml;
        craneLib = (crane.mkLib pkgs).overrideToolchain rustToolchain;

        # The cache is local only; leave out the cloud backends.
        sccacheLocal = sccache.packages.${system}.sccache.overrideAttrs (old: {
          cargoBuildFlags = (old.cargoBuildFlags or []) ++ ["--no-default-features"];
          buildInputs = [pkgs.zstd];
        });

        # Separate nightly rustfmt for the unstable `imports_granularity` and
        # `group_imports` options that enforce the project's nested-grouping
        # import style. Invoked via `cargo +nightly fmt`.
        rustfmtNightly = pkgs.rust-bin.nightly.latest.rustfmt;

        # The ffmpeg every release bundles: the GodTamIt/ffmpeg-builds release
        # packaging/ffmpeg/prebuilt.lock pins, fetched rather than built, since
        # it's built in containers Nix's sandbox can't run (packaging/AGENTS.md).
        # The package, the NixOS module and the dev shells all use it, so tests
        # run against what ships. A system it has no build for gets nixpkgs'.
        ffmpegLock = let
          path = ./packaging/ffmpeg/prebuilt.lock;
        in
          if builtins.pathExists path
          then builtins.fromTOML (builtins.readFile path)
          else null;
        ffmpegTarget =
          {
            x86_64-linux = "linux-x86_64";
            aarch64-linux = "linux-arm64";
            aarch64-darwin = "macos-arm64";
          }
          .${system}
          or null;
        ffmpegArchive =
          if ffmpegLock == null || ffmpegTarget == null
          then null
          else ffmpegLock.targets.${ffmpegTarget} or null;
        ffmpeg =
          if ffmpegArchive == null
          then pkgs.ffmpeg-full
          else
            pkgs.stdenv.mkDerivation {
              pname = "noflex-ffmpeg";
              version = "${ffmpegLock.version}-r${toString ffmpegLock.revision}";
              src = pkgs.fetchurl {inherit (ffmpegArchive) url sha256;};
              sourceRoot = "ffmpeg";
              nativeBuildInputs =
                [pkgs.zstd]
                ++ pkgs.lib.optionals pkgs.stdenv.hostPlatform.isLinux [pkgs.autoPatchelfHook pkgs.addDriverRunpath pkgs.makeBinaryWrapper];
              # Built against glibc 2.28 with its own libraries beside it; this
              # gives it Nix's loader, libc and libstdc++.
              buildInputs = pkgs.lib.optionals pkgs.stdenv.hostPlatform.isLinux [pkgs.stdenv.cc.cc.lib];
              dontConfigure = true;
              dontBuild = true;
              dontAutoPatchelf = true;
              installPhase = ''
                runHook preInstall
                mkdir -p $out
                cp -RP . $out/
                runHook postInstall
              '';
              # ffmpeg dlopens what drives the GPU, from libavutil and the rest,
              # so every library gets these: libva, libdrm, Vulkan and oneVPL
              # from nixpkgs, and the driver's own (libcuda, Mesa's, the oneVPL
              # runtime) from /run/opengl-driver. libdrm is loaded by name
              # whenever FFmpeg opens a DRM or QSV device before libva has
              # pulled it in, and its stub aborts the process if it isn't found.
              postFixup = pkgs.lib.optionalString pkgs.stdenv.hostPlatform.isLinux ''
                autoPatchelf -- $out
                for elf in $out/bin/* $out/lib/*.so*; do
                  [ -L "$elf" ] && continue
                  patchelf --add-rpath ${pkgs.lib.makeLibraryPath ([pkgs.libva pkgs.libdrm pkgs.vulkan-loader]
                    ++ pkgs.lib.optional pkgs.stdenv.hostPlatform.isx86_64 pkgs.libvpl)} "$elf"
                  addDriverRunpath "$elf"
                done
                # Its OpenCL loader is built in and reads /etc/OpenCL/vendors,
                # where NixOS has none: the drivers (Intel's compute runtime) are
                # beside the rest of the GPU's, in /run/opengl-driver. So is
                # Intel's oneVPL runtime (libmfx-gen), which oneVPL's dispatcher
                # doesn't look for there: without its search path Quick Sync
                # can't open a session.
                for program in ffmpeg ffprobe; do
                  wrapProgram $out/bin/$program \
                    --set-default OCL_ICD_VENDORS ${pkgs.addDriverRunpath.driverLink}/etc/OpenCL/vendors \
                    ${pkgs.lib.optionalString pkgs.stdenv.hostPlatform.isx86_64
                    "--set-default ONEVPL_SEARCH_PATH ${pkgs.addDriverRunpath.driverLink}/lib"}
                done
              '';
              meta = {
                description = "FFmpeg as NoFlex bundles it";
                license = pkgs.lib.licenses.gpl3Plus;
                sourceProvenance = [pkgs.lib.sourceTypes.binaryNativeCode];
                mainProgram = "ffmpeg";
              };
            };

        # Runtime dependencies we need at both build and run time.
        runtimeDeps = with pkgs; [
          ffmpeg
          onnxruntime
          sqlite
        ];

        web = pkgs.buildNpmPackage {
          pname = "noflex-web";
          version = "0.0.1";
          # Houdini validates every document against the server's committed
          # SDL snapshot, so it travels with the web sources at the same
          # relative path, as does the source shared with other clients. Local
          # installs and build output stay out.
          src = pkgs.lib.fileset.toSource {
            root = ./.;
            fileset = pkgs.lib.fileset.unions [
              (pkgs.lib.fileset.difference ./web (pkgs.lib.fileset.unions (map pkgs.lib.fileset.maybeMissing [
                ./web/node_modules
                ./web/build
                ./web/.svelte-kit
                ./web/.houdini
              ])))
              ./backend/crates/noflex-graphql/tests/snapshots/schema.graphql
              ./lib/ts
            ];
          };
          sourceRoot = "source/web";
          # Houdini's compiler ships as prebuilt Go binaries in npm packages.
          nativeBuildInputs = pkgs.lib.optionals pkgs.stdenv.isLinux [pkgs.autoPatchelfHook];
          preBuild = pkgs.lib.optionalString pkgs.stdenv.isLinux ''
            autoPatchelf node_modules/houdini-core-linux-* node_modules/houdini-svelte-linux-*
          '';
          # Fetched per package from the lockfile's integrity hashes, so a
          # lockfile change needs no hash bump here.
          npmDeps = pkgs.importNpmLock {npmRoot = ./web;};
          npmConfigHook = pkgs.importNpmLock.npmConfigHook;
          npmBuildScript = "build";
          installPhase = ''
            runHook preInstall
            mkdir -p $out
            cp -r build/. $out/
            runHook postInstall
          '';
        };

        # The marketing site at noflex.dev, with the Cast receiver it hosts.
        site = pkgs.buildNpmPackage {
          pname = "noflex-site";
          version = "0.0.1";
          src = pkgs.lib.fileset.toSource {
            root = ./.;
            fileset = pkgs.lib.fileset.unions [
              (pkgs.lib.fileset.difference ./site (pkgs.lib.fileset.unions (map pkgs.lib.fileset.maybeMissing [
                ./site/node_modules
                ./site/build
                ./site/.svelte-kit
                ./site/.wrangler
              ])))
              ./cast/receiver
              # Bundled into the receiver, which probes its own device.
              ./lib/ts/codecSupport.ts
            ];
          };
          sourceRoot = "source/site";
          # Unpacking leaves only the source root writable, and the build copies
          # the receiver into build/ with its modes before writing beside it.
          postUnpack = ''
            chmod -R u+w source/cast
          '';
          npmDeps = pkgs.importNpmLock {npmRoot = ./site;};
          npmConfigHook = pkgs.importNpmLock.npmConfigHook;
          npmBuildScript = "build";
          installPhase = ''
            runHook preInstall
            mkdir -p $out
            cp -r build/. $out/
            runHook postInstall
          '';
        };

        # The Cargo workspace lives in backend/; the flake root is the
        # monorepo-wide dev shell, not a crate source.
        # cleanCargoSource drops non-Cargo files, but the build needs
        # .sql migrations (include_str! in the storage backends),
        # .wit worlds (wasmtime bindgen! in noflex-plugin-host), and
        # the .graphql SDL snapshot the schema-drift test diffs against.
        src = pkgs.lib.cleanSourceWith {
          src = pkgs.lib.cleanSource ./backend;
          filter =
            path: type:
            (craneLib.filterCargoSources path type)
            || (builtins.match ".*\\.(sql|wit|graphql)$" (toString path) != null);
        };

        commonArgs = {
          inherit src;
          strictDeps = true;
          # Clippy and the test suite run through cargo (dev profile) in
          # CI; the Nix build only produces the release package, so no
          # ThinLTO compile is spent on test targets.
          doCheck = false;
          buildInputs = runtimeDeps;
          nativeBuildInputs = with pkgs; [pkg-config];
        };

        cargoArtifacts = craneLib.buildDepsOnly commonArgs;
        webArgs =
          commonArgs
          // {
            NOFLEX_WEB_DIR = web;
            # The pins the server compiles in, from outside `backend/`.
            NOFLEX_MODEL_PINS = pkgs.lib.fileset.toSource {
              root = ./packaging;
              fileset = pkgs.lib.fileset.unions [
                ./packaging/accelerators.toml
                ./packaging/model.toml
                ./packaging/music-models.toml
                ./packaging/photo-models.toml
              ];
            };
          };

        noflex = craneLib.buildPackage (webArgs
          // {
            inherit cargoArtifacts;
            # Wrap the binary so ffmpeg is on PATH at runtime.
            nativeBuildInputs = commonArgs.nativeBuildInputs ++ [pkgs.makeWrapper];
            postInstall = ''
              wrapProgram $out/bin/noflex-server \
                --prefix PATH : ${pkgs.lib.makeBinPath runtimeDeps} \
                --set-default ORT_DYLIB_PATH ${pkgs.onnxruntime}/lib/libonnxruntime${pkgs.stdenv.hostPlatform.extensions.sharedLibrary}
            '';
            meta = with pkgs.lib; {
              description = "A self-hosted media server in Rust";
              license = licenses.agpl3Only;
              mainProgram = "noflex-server";
              platforms = platforms.unix;
            };
          });

        # First-party plugins, each a `<plugin_id>.wasm`. Each builds alone
        # against its own lockfile, as `cargo xtask plugin-build` does.
        firstPartyPlugins = import ./nix/plugins.nix;
        buildPlugin = id: plugin: let
          dir = ./backend/plugins + "/${plugin.dir}";
        in
          craneLib.buildPackage {
            src = pkgs.lib.fileset.toSource {
              root = ./backend;
              fileset = pkgs.lib.fileset.unions [
                ./backend/Cargo.toml
                ./backend/crates/noflex-plugin-sdk
                ./backend/crates/noflex-plugin-wit
                (pkgs.lib.fileset.difference dir (pkgs.lib.fileset.maybeMissing (dir + "/target")))
              ];
            };
            cargoToml = dir + "/Cargo.toml";
            cargoLock = dir + "/Cargo.lock";
            # From the plugin's own directory, so its `.cargo/config.toml` applies.
            postUnpack = ''
              cd $sourceRoot/plugins/${plugin.dir}
              sourceRoot=.
            '';
            cargoArtifacts = null;
            strictDeps = true;
            # Its tests run natively, through cargo.
            doCheck = false;
            CARGO_BUILD_TARGET = "wasm32-wasip3";
            installPhaseCommand = ''
              install -Dm644 ''${CARGO_TARGET_DIR:-target}/wasm32-wasip3/release/${builtins.replaceStrings ["-"] ["_"] plugin.crate}.wasm $out/${id}.wasm
            '';
          };
        plugins = builtins.mapAttrs buildPlugin firstPartyPlugins;

        # The embeddings plugin's model, laid out as `cargo xtask model-fetch`
        # does. Copied rather than linked: the host refuses an asset whose real
        # path leaves the assets directory.
        embeddingsModel = let
          pin = builtins.fromTOML (builtins.readFile ./packaging/model.toml);
        in
          pkgs.runCommand "noflex-embeddings-model" {} (pkgs.lib.concatMapStrings (file: ''
              install -Dm444 ${pkgs.fetchurl {
                url = "${pin.base_url}/${file.source}";
                inherit (file) sha256;
              }} $out/${pin.dir}/${baseNameOf file.source}
            '')
            pin.file);

        # Accelerator packs built for this platform (nix/accelerators.nix). The
        # unfree NVIDIA one is left out of the flake's packages, which `nix flake
        # check` evaluates; the NixOS module builds it on a host that allows it.
        acceleratorPacks = pkgs.lib.filterAttrs (_: pack: pack.meta.license.free)
          (import ./nix/accelerators.nix {inherit pkgs;});

        # Photos' models and gazetteer from packaging/photo-models.toml, laid out
        # as `cargo xtask model-fetch` does. The server downloads the models the
        # first time Photos needs them, so `assets` carries only the gazetteer,
        # which it can't derive. `photos-models` has the rest for a server that
        # can't reach their hosts (`assets-offline`, or the module's
        # `offlineModels`); `photos-face-model` has the weights pinned
        # `redistribute = false`, for an operator who accepts their terms.
        photoPins = (builtins.fromTOML (builtins.readFile ./packaging/photo-models.toml)).model;
        photoModel = model:
          if (model.derive or "") == "geonames"
          then let
            source = file:
              pkgs.fetchurl {
                url = "${model.base_url}/${file.source}";
                inherit (file) sha256;
              };
            files = map source model.file;
          in
            pkgs.runCommand "noflex-${model.dir}" {
              nativeBuildInputs = [pkgs.unzip pkgs.gawk];
              outputHashAlgo = "sha256";
              outputHashMode = "flat";
              outputHash = model.places_sha256;
            } ''
              unzip -p ${builtins.elemAt files 2} \
                | LC_ALL=C awk -f ${./packaging/geonames/derive.awk} \
                  ${builtins.elemAt files 0} ${builtins.elemAt files 1} - > $out
            ''
          else null;
        photosModelsWith = keep:
          pkgs.runCommand "noflex-photos-models" {} (pkgs.lib.concatMapStrings (model:
            if (model.derive or "") == "geonames"
            then "install -Dm444 ${photoModel model} $out/${model.dir}/places.tsv\n"
            else
              pkgs.lib.concatMapStrings (file: ''
                install -Dm444 ${pkgs.fetchurl {
                  url = "${model.base_url}/${file.source}";
                  inherit (file) sha256;
                }} $out/${model.dir}/${baseNameOf file.source}
              '')
              model.file)
          (builtins.filter keep photoPins));
        # Music's models from packaging/music-models.toml, for the same
        # servers: the server downloads them once a music library exists.
        musicPins = (builtins.fromTOML (builtins.readFile ./packaging/music-models.toml)).model;
        musicModels = pkgs.runCommand "noflex-music-models" {} (pkgs.lib.concatMapStrings (model:
          pkgs.lib.concatMapStrings (file: ''
            install -Dm444 ${pkgs.fetchurl {
              url = "${model.base_url}/${file.source}";
              inherit (file) sha256;
            }} $out/${model.dir}/${baseNameOf file.source}
          '')
          model.file)
        musicPins);
        isPlaces = model: (model.derive or "") == "geonames";
        photosModels = photosModelsWith (model: (model.redistribute or true) && !(isPlaces model));
        photosPlaces = photosModelsWith isPlaces;
        photosFaceModel = photosModelsWith (model: !(model.redistribute or true));

        # What first-party code reads from the assets directory, copied into
        # one: the host refuses an asset whose real path leaves it.
        assets = pkgs.runCommand "noflex-assets" {} ''
          mkdir -p $out
          cp -r --no-preserve=mode ${embeddingsModel}/. ${photosPlaces}/. $out/
        '';
        # The same, with Photos' redistributable models and music's, so
        # nothing downloads.
        assetsOffline = pkgs.runCommand "noflex-assets-offline" {} ''
          mkdir -p $out
          cp -r --no-preserve=mode ${assets}/. ${photosModels}/. ${musicModels}/. $out/
        '';

        # ---------------------------------------------------------------
        # Dev shells, composed from these groups
        # ---------------------------------------------------------------
        #
        # `default` is everything. People who never touch one side of the repo
        # opt out with `no-flutter` (skips the Android SDK and its gigabytes) or
        # `flutter-only`. See CONTRIBUTING.md for pinning a choice under direnv.

        # `just` and what its recipes call; see tasks/ and scripts/tasks/.
        taskPkgs = with pkgs; [
          just
          curl
          jq
          unzip
          shellcheck
          shfmt
          # The server's .deb and .rpm; see packaging/linux/.
          nfpm
        ];

        rustPkgs = with pkgs; [
          rustToolchain
          rustfmtNightly
          cargo-watch
          cargo-nextest
          cargo-deny
          cargo-public-api
          cargo-component
          # Release bundles link against an old glibc; see docs/PACKAGING.md.
          cargo-zigbuild
          zig
          rust-analyzer
          sccacheLocal
          sqlite-interactive
          nixpkgs-fmt
          # WASM plugin toolchain.
          wasm-tools
          wit-bindgen
        ];

        webPkgs = [pkgs.nodejs];

        rustEnv = {
          # Point `cargo fmt` at nightly rustfmt so it honors the
          # `imports_granularity = "Crate"` and `group_imports = ...` options
          # in `rustfmt.toml`. Stable rustfmt warns and silently skips them.
          RUSTFMT = "${rustfmtNightly}/bin/rustfmt";
          # Test threads default to 2 MiB, which the merged GraphQL root's
          # debug-build futures outgrow; the server sets its own workers to match.
          RUST_MIN_STACK = "8388608";
          # ort loads ONNX Runtime at runtime rather than linking it.
          ORT_DYLIB_PATH = "${pkgs.onnxruntime}/lib/libonnxruntime${pkgs.stdenv.hostPlatform.extensions.sharedLibrary}";
        };

        rustShellHook = ''
          # Create cache directories
          export PROJECT_ROOT="$(git rev-parse --git-common-dir | xargs dirname | xargs realpath)"
          mkdir -p "$PROJECT_ROOT/.cache"

          # Set up sccache for Rust. The wrapper shares compiled crates between worktrees.
          export RUSTC_WRAPPER="$(git rev-parse --show-toplevel)/scripts/sccache/sccache"
          # sccache can't cache incremental compiles; a new worktree's first build matters more
          export CARGO_INCREMENTAL=0
          # Default to local cache in the root of the repo
          export SCCACHE_DIR="''${SCCACHE_DIR:-$PROJECT_ROOT/.cache/sccache}"
          # Set local cache size to be bigger than default
          export SCCACHE_CACHE_SIZE="''${SCCACHE_CACHE_SIZE:-32G}"
          # Set a separate port so NoFlex gets a unique port
          export SCCACHE_SERVER_PORT=42226

          echo "🎬 NoFlex development environment loaded!"
          echo ""
          echo "Language runtimes:"
          echo "  - 🦀 Rust:      $(rustc --version 2>/dev/null || echo 'not found')"
          echo "  - ✨ rustfmt:   $(rustfmt --version 2>/dev/null || echo 'not found')"
          echo ""
          echo "Media toolchain:"
          echo "  - 🎞️ ffmpeg:    $(ffmpeg -version 2>/dev/null | head -1 | awk '{print $3}' || echo 'not found')"
          echo "  - 🗃️ sqlite:    $(sqlite3 --version 2>/dev/null | awk '{print $1}' || echo 'not found')"
          echo ""
          echo "Cargo tools:"
          echo "  - 🧪 nextest:   $(cargo nextest --version 2>/dev/null | head -1 | awk '{print $2}' || echo 'not found')"
          echo "  - 👁️ watch:     $(cargo watch --version 2>/dev/null | awk '{print $2}' || echo 'not found')"
          echo "  - 🛡️ deny:      $(cargo deny --version 2>/dev/null | awk '{print $2}' || echo 'not found')"
          echo ""
          echo "Caching:"
          echo "  - ⚡️ Using sccache with $SCCACHE_CACHE_SIZE limit at $SCCACHE_DIR"
          echo "    * SCCACHE_SERVER_PORT: $SCCACHE_SERVER_PORT"
          if [ -n "$SCCACHE_GHA_ENABLED" ]; then
            echo "    * SCCACHE_GHA_ENABLED: $SCCACHE_GHA_ENABLED"
          fi
          echo ""
          echo "WASM toolchain (for plugins):"
          echo "  - 🕸️ wasm-tools:      $(wasm-tools --version 2>/dev/null | awk '{print $2}' || echo 'not found')"
          echo "  - 🔗 wit-bindgen:     $(wit-bindgen --version 2>/dev/null | awk '{print $2}' || echo 'not found')"
          echo "  - 📦 cargo-component: $(cargo component --version 2>/dev/null | awk '{print $2}' || echo 'not found')"
          echo ""
          echo "Quickstart:"
          echo "  - 📋 commands: just"
          echo "  - 🚀 run:      just server run"
          echo "  - 🎬 demo:     just demo up --servers 2"
          echo "  - ✅ check:    just check crate <crate>"
          echo ""
        '';

        # ---- Flutter + Android -------------------------------------------
        pkgsFlutter = import nixpkgs-flutter {
          inherit system;
          config = {
            allowUnfree = true;
            android_sdk.accept_license = true;
          };
        };
        flutter = pkgsFlutter.flutter350;
        jdk = pkgsFlutter.jdk17;

        # Keep in step with flutter/android: AGP can't install anything into the
        # read-only store, so every compileSdk and the NDK a plugin asks for
        # must be composed here.
        androidBuildTools = "36.0.0";
        # The system images and emulator are what fill a CI runner's disk, and
        # only running the app on a virtual device needs them.
        composeAndroidSdk = {emulator}:
          ((pkgsFlutter.androidenv.override {licenseAccepted = true;}).composeAndroidPackages {
            buildToolsVersions = [androidBuildTools "35.0.0"];
            cmakeVersions = ["3.22.1"];
            platformVersions = ["36" "35" "34" "33"];
            abiVersions = ["x86_64" "arm64-v8a"];
            # Google publishes no emulator for arm64 Linux.
            includeEmulator = emulator && !(pkgsFlutter.stdenv.hostPlatform.isLinux && pkgsFlutter.stdenv.hostPlatform.isAarch64);
            includeSystemImages = emulator;
            systemImageTypes = ["google_apis_playstore"];
            includeNDK = true;
            ndkVersions = ["28.2.13676358"];
          }).androidsdk;
        androidSdk = composeAndroidSdk {emulator = true;};
        androidBuildSdk = composeAndroidSdk {emulator = false;};

        # mpv.pc lists every optional library mpv was built with, and pkg-config
        # insists on them all just to compile against its client header.
        mpvClient = pkgsFlutter.runCommand "mpv-client-pc" {} ''
          mkdir -p $out/lib/pkgconfig
          sed '/^Requires.private/d' ${pkgsFlutter.mpv-unwrapped.dev}/lib/pkgconfig/mpv.pc > $out/lib/pkgconfig/mpv.pc
        '';

        # What the Linux desktop build needs beyond Flutter's own GTK: the
        # player's libmpv and the keyring behind secure storage.
        flutterLinuxLibs = with pkgsFlutter;
          lib.optionals stdenv.hostPlatform.isLinux [
            mpvClient
            libepoxy
            libglvnd
            libsecret
            # The video plugin includes GDK's Wayland header, which includes this.
            wayland
          ];

        flutterBasePkgs = with pkgsFlutter;
          [
            flutter
            git
            curl
            unzip
            pkg-config
          ]
          # path_provider asks this for the documents folder on Linux.
          ++ lib.optional stdenv.hostPlatform.isLinux xdg-user-dirs;

        flutterEnv = {
          # The wrapper only sets this when unset, and a stale value makes it
          # write a broken `flutter.sdk` into android/local.properties.
          FLUTTER_ROOT = "${flutter}";
          # Linux builds here play through nixpkgs' libmpv: the one a release
          # bundles is built for Ubuntu (packages/noflex_libmpv_linux).
          NOFLEX_LIBMPV = "system";
        };

        androidEnvFor = sdk: let
          root = "${sdk}/libexec/android-sdk";
        in {
          # ANDROID_SDK_ROOT is deprecated, but older tools still consult it.
          ANDROID_HOME = root;
          ANDROID_SDK_ROOT = root;
          JAVA_HOME = "${jdk.home}";
          # Gradle's bundled aapt2 is a glibc ELF that won't run on NixOS.
          GRADLE_OPTS = "-Dorg.gradle.project.android.aapt2FromMavenOverride=${root}/build-tools/${androidBuildTools}/aapt2";
        };

        # The TV app's Android host has no Flutter to generate it a Gradle wrapper.
        flutterPkgs = flutterBasePkgs ++ [jdk androidSdk pkgsFlutter.gradle_9];
        flutterAndroidEnv = flutterEnv // androidEnvFor androidSdk;

        flutterShellHook = ''
          export PROJECT_ROOT="$(git rev-parse --git-common-dir | xargs dirname | xargs realpath)"
          # Keep AVDs with the repo so they don't collide on a shared ~/.android/avd.
          export ANDROID_AVD_HOME="$PROJECT_ROOT/.cache/android/avd"
          mkdir -p "$ANDROID_AVD_HOME"

          ${pkgsFlutter.lib.optionalString pkgsFlutter.stdenv.hostPlatform.isLinux ''
            # media_kit opens libmpv by name at runtime rather than linking it.
            export LD_LIBRARY_PATH="${pkgsFlutter.lib.makeLibraryPath [pkgsFlutter.mpv-unwrapped]}''${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}"
          ''}
          echo "🦋 Flutter ${flutter.version}''${ANDROID_HOME:+, Java ${jdk.version}, Android SDK at $ANDROID_HOME}"
          echo "   Test devices: see flutter/AGENTS.md"
          echo ""
        '';
      in {
        packages =
          {
            default = noflex;
            inherit noflex web site ffmpeg;
            embeddings-model = embeddingsModel;
            photos-models = photosModels;
            photos-face-model = photosFaceModel;
            music-models = musicModels;
            inherit assets;
            assets-offline = assetsOffline;
            # Every first-party plugin in one directory, for a plugin search path.
            plugins = pkgs.symlinkJoin {
              name = "noflex-plugins";
              paths = builtins.attrValues plugins;
            };
          }
          // pkgs.lib.mapAttrs' (id: pkgs.lib.nameValuePair "plugin-${id}") plugins
          // pkgs.lib.mapAttrs' (id: pkgs.lib.nameValuePair "accelerator-${id}") acceleratorPacks;

        apps.default = flake-utils.lib.mkApp {
          drv = noflex;
          name = "noflex-server";
        };

        devShells = {
          # Server, web and Flutter: what a plain `nix develop` lands in.
          default = pkgs.mkShell ({
              inputsFrom = [noflex];
              packages = taskPkgs ++ rustPkgs ++ webPkgs ++ flutterPkgs;
              buildInputs = flutterLinuxLibs;
              shellHook = rustShellHook + flutterShellHook;
            }
            // rustEnv
            // flutterAndroidEnv);

          # Server and web, without the Flutter and Android downloads.
          no-flutter = pkgs.mkShell ({
              inputsFrom = [noflex];
              packages = taskPkgs ++ rustPkgs ++ webPkgs;
              shellHook = rustShellHook;
            }
            // rustEnv);

          # Flutter and Android alone, for working on the apps only.
          flutter-only = pkgsFlutter.mkShell ({
              packages = taskPkgs ++ flutterPkgs;
              buildInputs = flutterLinuxLibs;
              shellHook = flutterShellHook;
            }
            // flutterAndroidEnv);

          # The website and its deploy to Cloudflare. wrangler stays out of the
          # other shells: its closure is over 2 GiB.
          site = pkgs.mkShell {
            packages = taskPkgs ++ webPkgs ++ [pkgs.wrangler];
          };

          # What CI's analysis and tests need: no Android at all.
          flutter-check = pkgsFlutter.mkShell ({
              packages = flutterBasePkgs;
              buildInputs = flutterLinuxLibs;
              shellHook = flutterShellHook;
            }
            // flutterEnv);

          # Enough to build for Android, without a device to run it on.
          flutter-android = pkgsFlutter.mkShell ({
              packages = flutterBasePkgs ++ [jdk androidBuildSdk pkgsFlutter.gradle_9];
              shellHook = flutterShellHook;
            }
            // flutterEnv
            // androidEnvFor androidBuildSdk);
        };

        checks =
          {
            inherit noflex site;
            inherit (self.packages.${system}) plugins;
            fmt = craneLib.cargoFmt {inherit src;};
          }
          // pkgs.lib.optionalAttrs pkgs.stdenv.isLinux {
            # Evaluates the module with every optional setting on, which the
            # default configuration never reaches.
            module = let
              host = nixpkgs.lib.nixosSystem {
                inherit system;
                modules = [
                  self.nixosModules.default
                  {
                    boot.isContainer = true;
                    system.stateVersion = "25.11";
                    services.noflex = {
                      enable = true;
                      package = pkgs.writeShellScriptBin "noflex-server" "";
                      openFirewall = true;
                      mediaPaths = ["/media"];
                      plugins = builtins.mapAttrs (id: _: {
                        enable = true;
                        package = pkgs.writeTextDir "${id}.wasm" "";
                      }) firstPartyPlugins;
                      pluginPath = ["/srv/noflex/plugins"];
                      pluginAssetsDir = "/srv/noflex/assets";
                      logFile = "/var/log/noflex/noflex.log";
                      backupDir = "/var/backups/noflex";
                      accelerators = ["webgpu" "openvino"];
                    };
                  }
                ];
              };
              service = host.config.systemd.services.noflex;
            in
              pkgs.writeText "noflex-module.json" (builtins.toJSON {
                inherit (service) environment serviceConfig;
                tmpfiles = host.config.systemd.tmpfiles.rules;
                ports = host.config.networking.firewall.allowedTCPPorts;
              });
          };
      }
    )
    // {
      # NixOS module: services.noflex.{enable, dataDir, ...}
      nixosModules.default = import ./nix/module.nix self;
      nixosModules.noflex = self.nixosModules.default;
    };
}
