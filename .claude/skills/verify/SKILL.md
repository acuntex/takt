---
name: verify
description:
  Use when running all local checks (harness, versions, skills, format, hooks, daemon, app) before a
  commit or a pull request.
---

Run the full local verification for $ARGUMENTS (default: the current tree) and report each result.
Stop and fix the first failure before continuing:

1. `node scripts/test-viz-analysis.js`, `node scripts/test-viz-calibrate.js` and
   `node scripts/test-picture-test.js`
2. `node scripts/version-check.js`
3. `node scripts/skills-check.js`
4. `pnpm exec prettier --check .` and `(for t in tests/hooks/*.sh; do bash "$t" || exit 1; done)`
5. `cd daemon && cargo fmt --check && cargo test --locked && cargo clippy --all-targets --all-features --locked -- -D warnings`
6. `cd app && cargo fmt --check && cargo test --locked && cargo clippy --all-targets --all-features --locked -- -D warnings`

Summarize pass/fail per step. Do not touch the TV; these checks are local.
