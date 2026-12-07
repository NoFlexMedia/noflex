# SPDX-License-Identifier: AGPL-3.0-only
#
# NoFlex's development commands. Run `just` for every documented recipe, or
# `just GROUP` for one group. Recipes expect the dev shell (`nix develop`).

# List every recipe, organized by command group.
default:
    @just --list --list-submodules

# Rust workspace: run, build, test, and regenerate what's generated from it.
mod server "tasks/server.just"

# First-party WASM plugins.
mod plugin "tasks/plugin.just"

# SvelteKit web client.
mod web "tasks/web.just"

# Flutter app and its test devices.
mod app "tasks/app.just"

# SolidTV app for TVs: Samsung, LG, Android TV, RDK, Apple TV, and any browser.
mod tv "tasks/tv.just"

# Svelte TV app for Android TV.
mod svelte-tv "tasks/svelte-tv.just"

# The website at noflex.dev, which also hosts the Cast receiver.
mod site "tasks/site.just"

# The sample library of Blender open movies, on one server or several.
mod demo "tasks/demo.just"

# The gates CI runs, whole or scoped.
mod check "tasks/check.just"

# Release bundles, client builds, and the ffmpeg behind them.
mod release "tasks/release.just"
