<!-- Title: Conventional Commit, it becomes the commit on main. -->

## What changes

<!-- One or two sentences: what is different afterwards, and why. -->

## Template fields

- Issue: <#number> | none
- Plan: <short description> | cheap fix: <reason>
- New dependencies: <one-line reason each> | none
- Created by agent: <yes or no>

## Review loop

<!-- One line per round: severity counts, what was fixed or dropped, follow-up issues. -->

## Evidence

<!-- Commands run and what they showed; screenshots for UI changes. -->

## Checks

- [ ] `cargo test --locked` (in `daemon/` and `app/`) green.
- [ ] `cargo fmt --check` and `cargo clippy --all-targets --all-features --locked -- -D warnings`
      clean (both crates).
- [ ] `node --check web/app.js && node --check web/visual.js && node --check web/progress.js` and
      the helper tests green.
- [ ] `node scripts/version-check.js` green.
- [ ] `node scripts/tv/ui-test.js` green.
- [ ] `pnpm exec prettier --check .` clean.
- [ ] No secret, no player identity and no private path in the diff.
- [ ] Code changes: tests were seen failing first, then passing (docs and harness only: not
      applicable).
- [ ] The process diagrams (`docs/processes.md`) are still accurate.
- [ ] No `[ci skip]` commits; changes to `.github/workflows/`, `lefthook.yml`, `opencode.json`,
      `scripts/check-commit-msg.sh` and `.claude/` are scrutinised.
- [ ] UI change: `?v=` bumped in `web/index.html` and `packaging/app-index.html`.
- [ ] Behaviour checked on the device — evidence in a comment, per
      [docs/release-process.md](https://github.com/acuntex/takt/blob/main/docs/release-process.md);
      or explicitly named as unchecked.
