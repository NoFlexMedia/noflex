# Contributing

How changes land in NoFlex. [`docs/GETTING_STARTED.md`](docs/GETTING_STARTED.md) covers building and running from source; the `AGENTS.md` at the root and in each directory you touch holds its conventions, for people as much as for tools.

## Workflow

- Work in the Nix dev shell (`nix develop`), the only supported toolchain. `nix develop .#no-flutter` and `nix develop .#flutter-only` are lighter; under direnv, pin one with `export NOFLEX_SHELL=no-flutter` in `.envrc.local`.
- Keep commits small and focused. Title them `area: imperative summary` (`scanner: keep year-like numbers in movie titles`), and explain why in the body.
- Before opening a pull request, run the gates CI runs: `just check all`, then `just check nix`.
- A schema change includes the regenerated GraphQL snapshot ([Check your work](docs/GETTING_STARTED.md#check-your-work)).
- Nix fetches the web client's and site's npm dependencies straight from their `package-lock.json`, so a lockfile change needs nothing in [`flake.nix`](flake.nix). Every lockfile entry needs its `integrity` hash, which `npm install` writes.
- A change that bends an invariant in a backend `AGENTS.md` (see [`backend/AGENTS.md`](backend/AGENTS.md)) needs a discussion in the pull request description first.

## Storage backends

A storage backend is a crate implementing the `Storage` trait from `noflex-storage`; Postgres or MySQL support is a new crate, not a fork. A backend is accepted once it passes the shared conformance suite:

```rust
// backend/crates/noflex-storage-<engine>/tests/conformance.rs
#[tokio::test]
async fn conformance() {
    let store = MyStore::open_temp().await.unwrap();
    noflex_storage::test_suite::run_all(&store).await;
}
```

[`backend/crates/noflex-storage/AGENTS.md`](backend/crates/noflex-storage/AGENTS.md) has the full recipe.

## Plugin API

The plugin ABI is the WIT world in `backend/crates/noflex-plugin-wit/`; each provider trait in `noflex-core/src/providers/` mirrors one hook. Plugin API changes that plugin authors see update [`docs/PLUGINS.md`](docs/PLUGINS.md).

- **Before 1.0**, a change to the WIT, manifest schema or traits lands as one co-versioned change: the WIT, host runtime, SDK, every first-party plugin and the test fixture guests move together. Keep the ABI at `0.1` during initial development; once the first version is released, bump the API version when the ABI changes. No compatibility shims.
- **From 1.0**, the trait surface is semver-stable. New methods get default implementations; a changed signature ships as a new trait (`MetadataProvider2`), and the old one is deprecated and removed after two minor versions.

## Licensing and the CLA

NoFlex is [AGPL-3.0-only](LICENSE), and so is everything contributed to it. **Before a pull request can merge, everyone who wrote its commits signs the [Contributor License Agreement](CLA.md).** One signature covers every later contribution.

### What the CLA does

- **You keep your copyright.** The CLA grants the maintainer a license to your contribution; it doesn't transfer ownership.
- **It lets the maintainer license NoFlex, your contribution included, under terms besides the AGPL.** App stores need this: Apple's terms put restrictions on users that the AGPL forbids, so AGPL code ships on the App Store only if every author allows it. The same permission covers commercial licenses: the maintainer may sell NoFlex under proprietary terms, build a commercial edition on it, and change its license later.
- **Your contribution stays free software.** Whatever else it's licensed under, it's always also licensed under the license NoFlex had on the day you submitted it, AGPL-3.0-only at present. See section 4 of the CLA.
- **It includes a patent license**, as Apache-2.0 does.

### How to sign

1. Open your pull request. The `cla` check names everyone on it who hasn't signed.
2. Each of them comments on the pull request:

   ```
   I have read the NoFlex CLA and I agree to its terms.
   ```

3. The check records the signature and passes. Comment `recheck` to run it again.

A new version of the CLA has a new version number, and the check asks everyone to sign it.

### Who signs

- **Every author of every commit in the pull request.** The check matches people by each commit's email, so that email must belong to your GitHub account (Settings → Emails). The check fails on a commit it can't match.
- **Co-authors too.** The check doesn't read `Co-authored-by:` trailers, so credit only a co-author who has signed, and ask them to comment on the pull request if they haven't.
- **If you write code as part of your job**, your employer may own it. Get their permission before you sign, as the CLA has you confirm that you have it.
- Bots, such as Dependabot, don't sign.

### What you can contribute

- **Your own work**, including what you write with tools such as AI assistants: you're responsible for being entitled to contribute it.
- **Someone else's code only with its license.** Put it in a commit of its own, keep its copyright and license notice, and say in the pull request where it came from and what its license is. The license must allow distribution as part of AGPL-3.0-only software.

### Signed commits

`main` accepts only signed commits. Sign with an SSH, GPG or S/MIME key added to your GitHub account, so your commits show as Verified. For an SSH key:

```sh
git config --global gpg.format ssh
git config --global user.signingkey ~/.ssh/id_ed25519.pub
git config --global commit.gpgsign true
```

### File headers

Every source file starts with an SPDX header:

```rust
// SPDX-License-Identifier: AGPL-3.0-only
```

Plugins are independent works and may use any license; see [`docs/PLUGIN_LICENSING.md`](docs/PLUGIN_LICENSING.md).
