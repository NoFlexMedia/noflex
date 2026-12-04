# SPDX-License-Identifier: AGPL-3.0-only
#
# The first-party plugins, found as `cargo xtask` finds them: every crate under
# backend/plugins/, named by the `plugin_id` its embedded manifest declares.
let
  root = ../backend/plugins;
  dirs = builtins.attrNames (builtins.readDir root);
  isPlugin = dir: builtins.pathExists (root + "/${dir}/Cargo.toml");
  describe = dir:
    let
      manifest = builtins.fromTOML (builtins.readFile (root + "/${dir}/src/manifest.toml"));
    in
    {
      name = manifest.plugin_id;
      value = {
        inherit dir;
        inherit (manifest) display_name;
        crate = (builtins.fromTOML (builtins.readFile (root + "/${dir}/Cargo.toml"))).package.name;
      };
    };
in
builtins.listToAttrs (map describe (builtins.filter isPlugin dirs))
