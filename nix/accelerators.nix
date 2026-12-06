# Accelerator packs (packaging/accelerators.toml) for a NixOS host: each pack's
# pinned wheel, keeping its package directory, patched to find the system's
# libraries, in `<id>/` as the server's `inference.packs_dir` lays them out. A
# downloaded pack can't run on NixOS, where nothing is at the paths a wheel's
# libraries look in.
{ pkgs }:
let
  inherit (pkgs) lib;
  pins = (builtins.fromTOML (builtins.readFile ../packaging/accelerators.toml)).pack;
  target = {
    x86_64-linux = "x86_64-unknown-linux-gnu";
    aarch64-linux = "aarch64-unknown-linux-gnu";
  }.${pkgs.stdenv.hostPlatform.system} or null;
  buildFor = pin: lib.findFirst (build: build.target == target) null pin.build;
  pack = pin:
    let build = buildFor pin;
    in pkgs.stdenv.mkDerivation {
      pname = "noflex-accelerator-${pin.id}";
      version = builtins.substring 0 12 build.sha256;
      src = pkgs.fetchurl { inherit (build) url sha256; };
      nativeBuildInputs = [ pkgs.unzip pkgs.autoPatchelfHook pkgs.autoAddDriverRunpath ];
      buildInputs = [ pkgs.stdenv.cc.cc.lib pkgs.zlib pkgs.ocl-icd pkgs.level-zero ];
      # Opened by name at runtime rather than linked: Dawn's Vulkan loader,
      # OpenVINO's OpenCL and Level Zero, each of which finds the drivers
      # NixOS puts under /run/opengl-driver. `runtimeDependencies` reaches
      # only executables, and these are libraries.
      appendRunpaths = map (pkg: "${lib.getLib pkg}/lib") [ pkgs.vulkan-loader pkgs.ocl-icd pkgs.level-zero ];
      # The NVIDIA driver's, which autoAddDriverRunpath points at.
      autoPatchelfIgnoreMissingDeps = [ "libcuda.so.1" "libnvidia-ml.so.1" ];
      unpackPhase = "unzip -q $src";
      dontConfigure = true;
      dontBuild = true;
      installPhase = ''
        mkdir -p $out/${pin.id}
        cp -r ${pin.dir}/. $out/${pin.id}/
        find $out/${pin.id} \( -name '*.py' -o -name __pycache__ \) -prune -exec rm -rf {} +
        printf %s ${build.sha256} > $out/${pin.id}/.pack-sha256
        # Wheels hold only a library's full version, `libcudart.so.13.5.18`; the
        # loader looks for its soname, `libcudart.so.13`.
        for lib in $out/${pin.id}/*.so.*; do
          soname=$(patchelf --print-soname "$lib" 2>/dev/null || true)
          if [ -n "$soname" ] && [ ! -e "$out/${pin.id}/$soname" ]; then
            ln -s "$(basename "$lib")" "$out/${pin.id}/$soname"
          fi
        done
      '';
      meta = {
        description = "${pin.name} accelerator pack for NoFlex";
        license =
          if pin.license == "MIT" then lib.licenses.mit
          else if pin.license == "Apache-2.0" then lib.licenses.asl20
          else lib.licenses.unfree;
        platforms = lib.platforms.linux;
      };
    };
in
lib.listToAttrs (map (pin: lib.nameValuePair pin.id (pack pin))
  (lib.filter (pin: target != null && buildFor pin != null) pins))
