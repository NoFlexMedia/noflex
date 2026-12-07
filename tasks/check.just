# SPDX-License-Identifier: AGPL-3.0-only

# List check recipes and their descriptions.
default:
    @just --list check

# Type-check one crate without building its tests or linking its binaries.
[working-directory('../backend')]
fast name *args:
    cargo check -p {{ name }} {{ args }}

# Format-check, lint and test one crate.
[working-directory('../backend')]
crate name *args:
    cargo fmt --all -- --check
    cargo clippy -p {{ name }} --all-targets -- -D warnings
    cargo nextest run -p {{ name }} {{ args }}

# Run every backend gate over the whole workspace (slow).
[working-directory('../backend')]
backend:
    cargo fmt --all -- --check
    cargo clippy --workspace --all-targets -- -D warnings
    cargo nextest run --workspace

# Check the web client.
[working-directory('../web')]
web:
    npm run check

# Check the website and build it, which also checks every internal link.
[working-directory('../site')]
site:
    npm run check
    npm run build

# Check both TV apps and build their web-based targets.
[working-directory('..')]
tv:
    just tv check
    just tv build
    just svelte-tv check
    cd sveltetv && npm run build
    just svelte-tv build
    just svelte-tv build webos

# Format-check, analyze and test the Flutter app.
[working-directory('../flutter')]
app:
    git ls-files '*.dart' | xargs dart format --output=none --set-exit-if-changed
    flutter analyze --no-pub
    flutter test --no-pub

# Format-check and lint the justfiles, task scripts and the rustc wrapper.
[working-directory('..')]
tasks:
    just --fmt --check
    for file in tasks/*.just; do just --fmt --check --justfile "$file" || exit 1; done
    shfmt --diff --indent 2 scripts/tasks scripts/ci scripts/sccache/sccache
    shellcheck scripts/tasks/*.sh scripts/ci/*.sh scripts/sccache/sccache

# Build the release package and check formatting through the flake, as CI does (slowest).
[working-directory('..')]
nix:
    nix flake check

# Run every client and backend gate; `just check nix` is the one left out.
all: tasks backend web site tv app
