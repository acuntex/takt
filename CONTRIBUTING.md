# Contributing

Takt is a personal project, but the rules apply to me too: small, verified steps instead of large
rewrites.

## Before the first command

- The daemon depends on `syncspin-client` from crates.io, pinned to `=0.7.1`; a local `syncspin`
  checkout is not needed.
- Tools: Rust stable (1.89 or newer) with the `armv7-unknown-linux-gnueabi` target, Node 22, pnpm,
  [mise](https://mise.jdx.dev/installing-mise.html), Python 3 (read by `build-ipk.sh` and the
  release generator), and for builds and deploys `cargo-zigbuild` plus a `zig` binary.
- Once per clone: `pnpm install --frozen-lockfile`, then `mise install --locked` and
  `pnpm exec lefthook install`. A clone that used pre-commit before runs `pre-commit uninstall`
  first.
- `mise.toml` and `mise.lock` pin `gitleaks` and `shellcheck` for the Git hooks and CI. To change a
  version, edit `mise.toml`, run the `mise lock` command in its header and commit both files.
- Without mise the installed hooks stop a commit, so that the secret scan is never skipped silently.
  If you do not want mise, leave out `pnpm exec lefthook install`: CI runs the secret scan, but not
  `shellcheck` or editorconfig.
- `TV_PASSWORD` and the MA token files live outside the repository and are never committed.

## Gates

The same commands as in `AGENTS.md` and in CI:

```sh
node scripts/test-viz-analysis.js && node scripts/test-viz-calibrate.js
node scripts/test-picture-test.js
node scripts/version-check.js
node scripts/skills-check.js
pnpm exec prettier --check .
(for t in tests/hooks/*.sh; do bash "$t" || exit 1; done)

(cd daemon && cargo fmt --check && cargo test --locked \
  && cargo clippy --all-targets --all-features --locked -- -D warnings)
(cd app && cargo fmt --check && cargo test --locked \
  && cargo clippy --all-targets --all-features --locked -- -D warnings)
```

The ARMv7 cross-build runs in CI (`arm`). The `build-ipk.sh` packaging step stays local. A deploy
and the Channel check stay local too and happen only after asking, because they touch the TV. The
device check and the release follow [`docs/release-process.md`](docs/release-process.md).

### Mutation testing

`mutants (diff)` runs [cargo-mutants](https://mutants.rs) over the lines a pull request changes in
`daemon/` and `app/`, split over four runners. A mutant that survives means no test fails when that
line is changed: add the test. A mutant that cannot change behaviour is exempted in
`daemon/.cargo/mutants.toml` or `app/.cargo/mutants.toml` with the reason written next to it; never
accept a survivor as a number. Locally:
`cd daemon && cargo mutants --in-diff <(git diff --relative=daemon origin/main...)`; for the app:
`cd app && cargo mutants --in-place --in-diff <(git diff --relative=app origin/main...)`
(`--in-place` because its tests read files outside the crate). Weekly and on demand, `Mutants` also
sweeps both crates in shards; it reports and does not gate. The app's drawing modules are left out
as a whole (`app/.cargo/mutants.toml`): a mutant there changes a look, not logic.

## What does not happen here

- No deploy, reboot or volume change while someone is watching TV — ask first.
- No secrets in the repository: neither tokens nor passwords nor the player's identity file.
- No private paths, device names or hostnames in docs or commits that could be published. Working
  notes belong in `.work/` or `docs/superpowers/` (both git-ignored), not in the tree.
- A change to the screen is checked on the TV before the merge or named as unchecked
  ([`docs/release-process.md`](docs/release-process.md)).

## Commits

Conventional Commits (`fix(ui):`, `docs:`, `build:` …), one topic per commit, checked by
[`scripts/check-commit-msg.sh`](scripts/check-commit-msg.sh) on commit and on the pull request
title. `lefthook.yml` checks Prettier, editorconfig, gitleaks, shellcheck, rustfmt and clippy
locally. Pull requests are squash-merged by the maintainer; the flow is drawn in
[`docs/processes.md`](docs/processes.md).
