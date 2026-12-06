# Git worktrees

Run NoFlex as linked worktrees of one bare repo: every branch gets its own working directory, and all of them share one git object store, one `sccache` cache, and one set of local config.

## Layout

```
noflex/
├── .bare/                 # bare clone: objects, config, hooks
│   └── hooks/
│       └── post-checkout  # config-sync hook
├── .git                   # a file: "gitdir: <abs path>/noflex/.bare"
├── .cache/                # sccache, shared by every worktree (gitignored)
├── main/                  # worktree; the hook's source of truth
├── feature-a/             # worktree
└── feature-b/             # worktree
```

- The parent's `.git` is a file pointing at `.bare`, so `git worktree add` run from `noflex/` puts new worktrees beside `main/`.
- Each worktree's own `.git` file points at `.bare/worktrees/<name>`.
- With `core.hooksPath` unset, git runs hooks from `.bare/hooks/` for every worktree.

## Set up

From the directory that will hold everything:

```sh
mkdir noflex && cd noflex
git clone --bare <repo-url> .bare
echo "gitdir: $PWD/.bare" > .git
git worktree add main main   # first: the hook copies local config from here
```

Then [install the hook](#config-sync-hook).

## Add and remove worktrees

From `noflex/`:

```sh
git worktree add feature-a            # new branch "feature-a"
git worktree add feature-b origin/x   # existing branch or remote ref
git worktree list
```

- `node_modules/` is per worktree: run `npm install` in a new worktree's `web/` before building the client.
- To remove a worktree and delete its branch in one step, add this alias to your global git config (`~/.config/git/config`), then run `git kill-tree feature-a`:

```gitconfig
[alias]
    kill-tree = "!f() { if git show-ref --verify --quiet refs/heads/\"$1\"; then git worktree remove -f \"$1\" && git branch -D \"$1\"; else echo \"Branch $1 not found\"; fi; }; f"
```

## Shared sccache

The dev shell's `rustShellHook` in `flake.nix` sets this up whenever direnv or `nix develop` enters a worktree:

```sh
export PROJECT_ROOT="$(git rev-parse --git-common-dir | xargs dirname | xargs realpath)"
mkdir -p "$PROJECT_ROOT/.cache"
export RUSTC_WRAPPER="$(git rev-parse --show-toplevel)/scripts/sccache/sccache"
export CARGO_INCREMENTAL=0
export SCCACHE_DIR="${SCCACHE_DIR:-$PROJECT_ROOT/.cache/sccache}"
export SCCACHE_CACHE_SIZE="${SCCACHE_CACHE_SIZE:-32G}"
export SCCACHE_SERVER_PORT=42226
```

| Variable              | Effect                                                                                                                                                |
| --------------------- | ----------------------------------------------------------------------------------------------------------------------------------------------------- |
| `PROJECT_ROOT`        | The worktrees' parent (`noflex/`), the same from every worktree. In a plain clone, the checkout.                                                      |
| `RUSTC_WRAPPER`       | [`scripts/sccache/sccache`](../scripts/sccache/sccache): takes the checkout's path out of cache keys and `rustc`'s output, so worktrees share crates. |
| `CARGO_INCREMENTAL`   | Off, because sccache can't cache incremental compiles.                                                                                                |
| `SCCACHE_DIR`         | One on-disk cache under the parent. Overridable.                                                                                                      |
| `SCCACHE_SERVER_PORT` | A NoFlex-only sccache server that every worktree shares, apart from other projects' servers.                                                          |
| `SCCACHE_CACHE_SIZE`  | 32 GiB. Overridable.                                                                                                                                  |

- **A new worktree's first server build takes under a minute**, against about three with incremental builds. The price is edit-and-rebuild: 30–90 s after a change to a low crate, against 8–20 s incremental.
- **A crate that bakes its checkout path into its output never hits** in another worktree, and every crate above it misses too. Keep `env!("CARGO_MANIFEST_DIR")` and the like out of non-test code; `include!` from `OUT_DIR` is fine.
- **The wrapper is named `sccache`** because `cc-rs` only caches C compiles through a `RUSTC_WRAPPER` of that name.
- **rust-analyzer's checks inherit `CARGO_INCREMENTAL=0`.** To keep them incremental, set `CARGO_INCREMENTAL=1` in its `cargo.extraEnv` and `cargo.targetDir` to `true`, so they don't rebuild over the shell's builds.
- Each worktree has its own `backend/target/`, which only grows. `just server sweep [days]` deletes build units no build has written in 30 days, from every worktree; `git worktree remove` deletes a worktree's with it.
- `cargo clean` in `backend/` leaves the plugin-host fixture guests (`backend/crates/noflex-plugin-host/tests/fixtures/target/`) and each first-party plugin's `backend/plugins/<name>/target/`.
- Moving `noflex/` moves the cache path unless you set `SCCACHE_DIR`.
- CI restores `.cache/sccache` with `actions/cache` and prints `sccache --show-stats` at the end.

## Config-sync hook

A `post-checkout` hook copies untracked local config from `main/` into the worktree you just created or switched in. It runs on `git checkout`, `git switch`, `git worktree add` and `git clone` in any worktree other than `main`, and:

1. Copies `.envrc.local`, `.mcp.json` and `.claude/settings.local.json`.
2. Copies every `.env.local` under `main/` (outside `node_modules/` and `target/`) to the same relative path.
3. Runs `direnv allow`.

Save it as `noflex/.bare/hooks/post-checkout` and `chmod +x` it:

```sh
#!/bin/sh

# The worktree local config is copied from.
SOURCE_SLOT_NAME="main"

BARE_DIR=$(git rev-parse --git-common-dir)
TOP_LEVEL=$(realpath "$BARE_DIR/..")
SOURCE_PATH="$TOP_LEVEL/$SOURCE_SLOT_NAME"
CURRENT_WORKTREE=$(pwd)

# Nothing to do in the source slot or the parent.
if [ "$CURRENT_WORKTREE" = "$SOURCE_PATH" ] || [ "$CURRENT_WORKTREE" = "$TOP_LEVEL" ]; then
    exit 0
fi

# Top-level local files, copied only when absent.
for file in .envrc.local .mcp.json .claude/settings.local.json; do
    if [ -f "$SOURCE_PATH/$file" ] && [ ! -e "$CURRENT_WORKTREE/$file" ] && [ ! -L "$CURRENT_WORKTREE/$file" ]; then
        mkdir -p "$(dirname "$CURRENT_WORKTREE/$file")"
        cp "$SOURCE_PATH/$file" "$CURRENT_WORKTREE/$file"
    fi
done

# Every .env.local, at the same relative path, copied only when absent.
find "$SOURCE_PATH" -name ".env.local" -not -path "*/node_modules/*" -not -path "*/target/*" | while read -r src_file; do
    rel_path="${src_file#$SOURCE_PATH/}"
    dest_file="$CURRENT_WORKTREE/$rel_path"

    if [ -e "$dest_file" ] || [ -L "$dest_file" ]; then
        continue
    fi

    mkdir -p "$(dirname "$dest_file")"
    cp "$src_file" "$dest_file"
done

if command -v direnv > /dev/null 2>&1; then
    direnv allow
fi

echo "Local configs synced from $SOURCE_SLOT_NAME"
```

The committed `.envrc` loads `.envrc.local` and then the flake's dev shell, so a new worktree has its environment, cache and config as soon as you enter it:

```sh
source_env_if_exists .envrc.local
use flake ".#${NOFLEX_SHELL:-default}"
```

Set `NOFLEX_SHELL` in `.envrc.local` to pick a lighter shell (`no-flutter`, `flutter-only`).

## Gotchas

- **`main` is hardcoded** as the source (`SOURCE_SLOT_NAME`). Set it up first and keep canonical local config there; rename it and you must edit the hook.
- **The hook never overwrites**, so it never updates a stale copy either. Delete the stale file and check out again to re-sync it from `main`.
- **`.bare/hooks/` isn't version-controlled.** Reinstall the hook from this page on every new machine.
- **Server state is shared.** `noflex-server` keeps its database, plugins and config under your XDG directories, so every worktree uses the same dev database. To isolate one, export `NOFLEX_DATA_DIR` and `NOFLEX_CACHE_DIR` from its `.envrc.local`, and `NOFLEX_BIND` to run two servers at once.
