# Takt

Takt is a native Music Assistant client for LG webOS 4 TVs: a Rust daemon (Noise-encrypted Sendspin,
GStreamer, PulseAudio) plus a dependency-free ES5 TV UI served by the daemon. What is deployed and
what comes next: `.work/HANDOFF.md` - local, git-ignored scratch. Keep it current.

This file is for agents and contributors working in this repository.

Language: everything in the repository, issues, pull requests and commits is English.

## Layout

| Path            | Contents                                                                                    |
| --------------- | ------------------------------------------------------------------------------------------- |
| `daemon/`       | Crate `takt`: protocol, sink, Luna bridge, HTTP API, SSE                                    |
| `daemon/tests/` | Hermetic integration suites; `fixtures/fake-gst.sh`/`fake-pacat.sh`                         |
| `app/`          | Crate `takt-app`: native TV screen (SDL2, GLES2), not packaged yet                          |
| `web/`          | TV UI (ES5, no build step), `include_str!`-embedded into the binary                         |
| `packaging/`    | IPK build, appinfo, LS2 files, init.d entry                                                 |
| `scripts/`      | Host harnesses: TV SSH, CDP, MA CLI, headless UI test, `scripts/viz/` (docs/viz-harness.md) |
| `.claude/`      | Agent settings, skills, the reviewer agent and small hooks                                  |
| `tests/hooks/`  | Tests of the hooks and the commit message check                                             |
| `opencode.json` | Deny and ask rules for OpenCode, which reads this file too                                  |

Skills live in `.claude/skills/` (OpenCode reads them too): read the relevant one before the work.

## Build, test, deploy

```sh
# local checks (same order as the skill verify); everything here is TV-free
node --check web/app.js && node --check web/visual.js && node --check web/progress.js
node scripts/test-visual.js && node scripts/test-progress.js
node scripts/test-viz-analysis.js && node scripts/test-viz-calibrate.js   # the viz harness, docs/viz-harness.md
node scripts/version-check.js          # appinfo.json, both Cargo.toml and Cargo.lock, setup.sh, ls2 manifest
node scripts/skills-check.js            # validates the skill frontmatter
pnpm exec prettier --check .            # pinned prettier 3.9.10
(for t in tests/hooks/*.sh; do bash "$t" || exit 1; done) # hook tests
node scripts/tv/ui-test.js              # headless Chrome; needs google-chrome + Node 22

(cd daemon && cargo fmt --check && cargo test --locked && cargo clippy --all-targets --all-features --locked -- -D warnings)
(cd app && cargo fmt --check && cargo test --locked && cargo clippy --all-targets --all-features --locked -- -D warnings)

packaging/build-ipk.sh                  # cargo zigbuild ARMv7 (glibc 2.24) + dist/*.ipk
sha256sum dist/com.github.acuntex.takt_<version>_all.ipk  # the artifact a device check names
TV_HOST=<tv-ip> TV_PASSWORD=... bash scripts/deploy.sh  # binary + service files over SSH, no reboot
TV_HOST=<tv-ip> TV_PASSWORD=... bash scripts/install-tv.sh [--reboot]
```

Both scripts require `TV_HOST` and use `scripts/tv-ssh.sh` with `TV_PASSWORD`; a reboot is only
needed for a new or renamed app entry. Packaging needs `cargo-zigbuild`, `zig` and Python 3.
Details: skill `webos-tv-manual-install`.

Before ticking the device box, follow `docs/release-process.md`; it holds the evidence a device
check needs.

## CI

`.github/workflows/ci.yml` runs the gates that need no hardware on every pull request: `lint`,
`test`, `arm` (ARMv7 against the TV's glibc 2.24), `web`, `ui`, `format` and `secrets`. `pr title`
checks the pull request title. A deploy and the Channel check stay local. `release.yml` (tag `v*`,
or a dry run by hand) verifies, builds the Channel IPK and creates a DRAFT release; it never
publishes.

## Public repository

- This repository is public: no LAN addresses, hostnames, home-directory paths, personal names,
  account names, device identifiers or token-file locations in code, tests, scripts, docs, comments,
  issues or commits.
- Use `<tv-ip>`, `<music-assistant-host>` and `<repo>` in documentation, and environment variables
  (never literals) in scripts.
- Never commit `TV_PASSWORD`, MA tokens, the player identity file or the local `opencode.jsonc`.
- If a value is needed for a test, use the TEST-NET ranges (`192.0.2.0/24`, `198.51.100.0/24`,
  `203.0.113.0/24`).
- When porting code or docs from anywhere else, rewrite the details instead of copying them.

## Hard constraints

- **ES5 / Chromium 53.** No modules, classes, optional chaining or modern CSS. Icons are inline SVG.
  Verify with `node --check`. See `.claude/skills/webos-chromium53-ui`.
- **Encrypted Sendspin only** (Noise `KKpsk2`, Sentinel guest). No plaintext fallback.
- **Keep `/media/internal/takt.json`.** A new keypair means MA sees a new player and needs a manual
  re-approval.
- **Volume:** the TV's job. The daemon never writes the TV volume, sets its own sink to 100 % at
  stream start and tells MA a fixed 100; mute works both ways. Details in
  `.claude/skills/sendspin-player-runtime`.
- **Performance:** animate only `transform`/`opacity`; no masks or transitions on large layers.
  Measure with `node scripts/tv/fps.js 4` before and after a UI change.

## Things that bite

- Assets are `include_str!`-embedded: after any `web/` change, rebuild the binary. Also bump every
  `?v=` query in `web/index.html` and `packaging/app-index.html` so the launcher wrapper navigates
  to a fresh URL.
- The daemon serves the UI on `0.0.0.0:3927`; the TV app loads `http://127.0.0.1:3927/`. CDP debug
  port is `9998`, the daemon log is `/tmp/takt.log`.
- Writing endpoints (`/api/transport`, `/api/config`) need the 4-digit boot PIN, and `/api/pin`
  answers **loopback only**. From the host you must read the PIN off the TV screen.
- The daemon owns the leave rule: a held Lua foreground subscription pauses on a departure, with a 5
  s query fallback. The page has no leave rule; `GET /api/foreground` stays as the readout.
- The TV volume rules the loudness; the PulseAudio sink `pcm_output` stays at 100 %.
  `TAKT_PULSE_SINK` and `TAKT_CONFIG` override sink and config path.
- Identifiers are fixed: crate/binary `takt`, app id `com.github.acuntex.takt`, LS2 service
  `com.github.acuntex.takt.service`, service directory
  `/media/developer/apps/usr/palm/services/com.github.acuntex.takt.service`, init script
  `90-start_takt`, log `/tmp/takt.log`, identity + config `/media/internal/takt.json`.

## Working agreements

- The TV is shared. Do not launch, close, reboot or change volume while the user is watching; ask
  before a reboot.
- Leave the TV in the state the user had it (app open, volume restored) after manual tests.
- Keep tests hermetic: no test may bind the TV, start audio processes or need the network.
- Never commit `TV_PASSWORD`, the MA token or a local token file. Include the IPK hash when
  deploying.

## Music Assistant

The project MCP `music-assistant` is configured in a local, git-ignored `opencode.jsonc` (template:
`opencode.example.jsonc`) or in a global config. Control permissions are enabled on the MA side, so
writes reach MA; they go through `scripts/ma/ma.mjs`.

## Autonomy: level 4 (approver) at most

Levels as in Feng et al., "Levels of Autonomy for AI Agents". Work at most up to the pull request.
The maintainer reviews and merges.

- Never merge, never approve (also not with `gh pr review` or `gh api`), never push to `main`, never
  change protection rules or settings of the repository. Comment with `gh pr comment`.

## Plans

- Anything beyond a cheap fix gets a plan (`superpowers:writing-plans`) before code. A cheap fix is
  at most about 30 changed lines in one component (the daemon, the UI, packaging, the docs or the
  harness), with no change to the HTTP API, protocol behaviour, volume rules or key handling.
- Plans and brainstorming notes live in the ignored `docs/superpowers/` and are never committed. The
  issue and the pull request are the public record.
- While a plan is executed, commits on the local branch need no question. The review loop runs on
  the whole branch before the first push. Reviews inside a superpowers skill do not replace it, and
  use Sonnet.

## Tasks, issues and priorities

- Tasks are GitHub issues. An issue text you write goes through the skill `review-loop` ("Issue
  texts") before it is posted. Issue titles are short phrases without type or scope.
- `/propose-feature` takes an idea to an issue and, if wanted, to a pull request. `/triage-tasks`
  sets the labels `value:`, `effort:` and the derived `priority:`.
- Cut work into small, architecturally coherent tasks (one component or responsibility, defined
  interfaces) so that implementer and reviewer are not overloaded. Split a task that touches several
  components before starting.

## Formats

- Commit message and pull request title: Conventional Commits, checked by
  `scripts/check-commit-msg.sh`.
- Branch: `<type>/<short-description>`. No commit goes to `main` directly; `main` requires its CI
  checks, also for administrators.
- Commit hygiene: while the pull request is draft, you may rewrite the commits of your own feature
  branch, for a history that is easier to follow or to remove content that should not be there
  (force push: see Security). After it is marked ready, fix with new commits.
- Create pull requests as draft. `gh pr create --body` does not apply the template, so copy the
  headings and order of `.github/pull_request_template.md` into the description, filled in.
- A change that affects behaviour on the TV is checked on the device before merge (skill
  `takt-device-check`), or is named as unchecked in the pull request.
- Check CI at sensible intervals until it finishes. Fix failures under the review loop rules; stop
  and ask the user if a fix needs a new review round and none is left (a hanging pipeline: see
  Security). When it is green, ask the user whether the pull request may leave draft. On no, it
  stays draft: ask what is missing, change it (review loop) and ask again once green; on "not yet",
  ask in the next message, no polling. Only on their yes in chat, mark it ready (`gh pr ready`). The
  maintainer merges (squash); set no reviewers.

## Review loop

- Procedure: skill `review-loop` (`.claude/skills/review-loop/`), reviewer agent `reviewer`
  (`.claude/agents/`).
- The author agent never reviews its own work. Each round uses a fresh reviewer subagent (Sonnet at
  most; Opus only on the user's explicit wish). At most 3 rounds. Never push or open a pull request
  on a state that no reviewer has seen.

## Proportion (no over-engineering)

- Do the minimum the task or plan asks for. No extra files, abstractions, options or configuration
  "for later" (YAGNI). YAGNI applies to features and options, not to foundations: encryption, the
  HTTP API, protocol behaviour, error handling and input validation are done properly now, because
  they are expensive to fix later.
- Real enforcement lives in branch protection, CI and human review. Local guards (settings rules,
  hooks) are a convenience: never build or harden a script to model the shell, and never grow a
  guard beyond a few lines.
- Reviewer scope: the diff against its plan only. A finding needs a concrete failure a real user or
  maintainer would hit, with the failing input. Hypothetical attacks, "could be more robust" and
  style ideas are nits or dropped. Put this into every reviewer prompt.
- Triage findings as the skill `review-loop` says. For findings about encryption, key material,
  protocol behaviour or secrets the cost cutoff never applies: fix them or ask the user.
- A new dependency needs a one-line reason in the pull request; a significant one is a question for
  the user.
- Say so when a requested change adds more complexity than it removes.

## Quality gates

- Test-driven development for code changes: write the test first and see it fail for the right
  reason (red), then write the minimum code that passes (green), then refactor. A bug fix starts
  with a failing test. In `daemon/` follow the skill `superpowers:test-driven-development`;
  docs-only and harness-only changes do not need it.
- Before fixing a bug, a failing test or a red pipeline, find the cause with the skill
  `superpowers:systematic-debugging`.
- Run the quick checks of what you changed before every commit; CI runs the full set. Never weaken a
  test or a lint to get green. Never claim red, green or a passed check without running it. Follow
  the skill `superpowers:verification-before-completion` before such a claim, before a commit and
  before a pull request leaves draft (every kind of change).

## Asking the user

- Use the question dialog (AskUserQuestion) with options, explanations and a recommendation for
  every question to the user, including how to go on after a denied action; plain text only for a
  question the dialog cannot hold. Ask about architecture, scope and anything touching the HTTP API,
  protocol behaviour, volume rules or key handling; decide everything else within the plan yourself,
  including naming and file or module layout.
- Before creating a new skill, agent, hook, review procedure, CI job or tool setup (a new file or a
  new entry in an existing file; changes to existing ones are exempt), ask once in the question
  dialog whether to research best practices online first. Yes: research (official docs, web search),
  report the sources and what conflicts with the plan, then write. No: write.

## Local development and tools

- Set up once per clone: `pnpm install --frozen-lockfile`, then `pnpm exec lefthook install`.
- Missing tool: if a needed tool is missing (also when a command fails with "not found"), tell the
  user, offer the installation and install only after agreement. No silent installs, no `sudo`
  without asking, no pipe-to-shell installers.
- Context hygiene: keep this file under about 250 lines and link to skills and docs for details.
  Personal notes go to the ignored `CLAUDE.local.md`. Open work goes to GitHub issues, local agent
  memory is for personal preferences only.
- Skills and plugins: keep the set small. `superpowers` is the base (do not vendor its skills). Add
  further plugins only through a reviewed pull request, because every installed skill costs context.
- Process diagrams: [`docs/processes.md`](docs/processes.md); keep them current.

## Security

- Never use, print, store or commit real credentials, tokens or keys. Use placeholders in examples
  and tests.
- A secret was committed: tell the user, and stop if the pull request is ready. If it exists only in
  local commits, rewrite them and do not push it. While the pull request is draft, remove it by
  rewriting the commits, never by a follow-up commit. If it was pushed, it counts as leaked even
  after the rewrite, because GitHub can still serve the old commits: tell the user so the value is
  revoked.
- A failing secret scan is a stop sign: never bypass it, also not with `[ci skip]` or `--no-verify`.
- Hanging pipeline (pending, no runner, infrastructure error): stop and ask the user. Never disable
  a required check or any other protection to get past it.
- Push only as `git push [-u] [--force-with-lease] <remote> <branch>`; force only as
  `--force-with-lease` to your own feature branch while the pull request is draft.
  `.claude/settings.json` blocks the risky forms as a convenience; branch protection of `main` is
  the enforcement.
