# Contributing to lexmit-app

Thanks for helping improve lexmit-app. This guide explains how to set up the project, make
changes and open a pull request. To translate the app, see the
[translation guide](locales/README.md) instead.

## Project layout

- `crates/desktop` is the GPUI app: the project library, the editor and local recording.
- `crates/lexmit-session` holds the editor's session model: rows, drafts, filters and search.
- `crates/lexmit-protocol` runs the Lexmit sidecar and reads a project's pin and Git state.
- `sidecar` builds one executable from every supported Lexmit release listed in
  `sidecar/engines.json`.
- `locales` holds the app's own interface strings.
- `vendor/gpui_renderer_d3d11` is GPUI's Windows renderer, patched to compile its shaders at startup.

## Requirements

- Rust, at the version in `rust-toolchain.toml`. rustup selects it for you.
- Bun 1.5.0, which builds the sidecar and the interface catalog and runs the repository
  scripts, written in TypeScript.
- Node.js 22 or later, which runs the Lexmit command line.
- Git, curl, tar and OpenSSL.
- On macOS 13 or later, Apple's command line tools: `xcode-select --install`.
- On Linux, the X11 and font development packages. On Ubuntu:
  `pkg-config libxcb1-dev libxcb-xkb-dev libxkbcommon-dev libxkbcommon-x11-dev libfontconfig1-dev libfreetype-dev`.

The app is developed and tested on Linux. Windows and macOS builds are experimental.

## Setup

```sh
git clone https://github.com/lexmit/lexmit-app.git
cd lexmit-app
bun install
cargo run
```

`bun install` installs the Lexmit version the app's own translations use and Bun's type
definitions. It sets up two Git hooks, builds the sidecar and prepares Git and the catalog runtime.
Windows and macOS use the same verified Git as their test packages. No shell script is needed for setup.
When Bun resolves dependencies, it skips npm versions
less than seven days old, as `bunfig.toml` sets. Lexmit is exempt, because each release is
reviewed and bundled by hand (see [Pinned versions](#pinned-versions)).

The pre-commit hook checks staged Rust formatting, release-note entries, pinned versions and
translations. It checks what you staged and never changes files. The commit-msg hook checks
that the message follows [Conventional Commits](#pull-request-rules). Setup stays out of the
way if you already use your own Git hooks.

## Checks before a pull request

Run every check CI requires:

```sh
bun run checks
```

Or run the ones that match your change:

```sh
cargo fmt --all --check
sh scripts/windows/check-decoy.sh
cargo clippy --locked --workspace --all-targets -- -D warnings
cargo test --locked --workspace
bun check
bun test ./scripts ./.github/scripts
bun scripts/consistency.mts
bun scripts/changes.mts check
bun run i18n:check
bun run i18n:verify
```

The tests run the real sidecar against temporary Git repositories. They need no display.
After changing `sidecar/`, run `bun install` again before running individual tests.
`bun run checks` also rebuilds the sidecar if its inputs or outputs changed.

### Pinned versions

Several files name the same versions, and `scripts/consistency.mts` checks that they agree:

- `sidecar/engines.json` lists every bundled Lexmit release with its npm package name and
  SHA-512 integrity. Its `catalogVersion` is the release that builds the interface catalog.
- `package.json` pins that same release for the app's own translations, under `dependencies`
  or `devDependencies`. No other `package.json` in the repository may declare Lexmit, because
  the app reads every tracked one and refuses a project whose pins disagree.
- `.github/workflows/translation-status.yml` calls that release's workflow, pinned by commit
  with a `# vX.Y.Z` comment. The commit must be the one listed for that release in
  `LEXMIT_RELEASE_COMMITS` in `scripts/consistency.mts`, because the bot runs it with write
  access.
- The sidecar reads the Bun pin from `package.json`. The Windows package script requires the same
  Bun. The macOS package script gets that check from the sidecar build. `@types/bun` in `package.json` matches that Bun, so the type check describes the Bun
  the scripts run on.
- The README has one translation status block. The paths in `lexmit.config.json` follow
  Lexmit's rules and name a file or folder as expected. It doesn't check each language's
  status image: the translation bot regenerates those after a merge, and
  `bun run i18n:presentation-check` shows whether they are current.

The Rust version is only in `rust-toolchain.toml`. rustup and the package scripts read
it from there.

To bundle a new Lexmit release, add it to `sidecar/engines.json` with the integrity npm
publishes, check the commit its tag points to on GitHub and add it to `LEXMIT_RELEASE_COMMITS`,
rebuild the sidecar, and run the tests for every engine. Then move the `package.json` pin and the
translation bot's workflow pin to that release. Dependabot leaves Lexmit and Bun alone, because
both are part of the sidecar and only change together with it. To move Bun, update
`packageManager` and `@types/bun` together with `scripts/package-windows.sh` and Bun's license in
`sidecar/licenses`. That folder also names the bundled Git version.

### Dependencies

New crate versions must be at least seven days old. `.cargo/config.toml` sets this, and Cargo
refuses newer versions when it resolves dependencies. For an urgent security fix, resolve the
one crate with `CARGO_RESOLVER_INCOMPATIBLE_PUBLISH_AGE=allow cargo update -p <crate> --precise <version>`
and explain why in the pull request.

Keep lockfile changes only when dependency resolution changed.

### What GitHub runs

CI uses the same changed-file rules on pull requests and pushes to `main`. A pull request run
tests GitHub's proposed merge commit. Open **CI passed** to see which jobs ran and why the
others were skipped. Changes to CI, unclassified paths and diffs CI cannot verify run every
job. Weekly and manual runs do too.

CI picks its jobs with `.github/scripts/ci-plan.mts`. `bun test ./.github/scripts` runs its
tests, and `bun run checks` includes them.

- Rust, sidecar, locale and dependency changes build the sidecar and run Clippy and the tests on Linux.
- The same changes build, lint and run tests on Windows and on macOS, for Apple Silicon and Intel.
  Those jobs are experimental and do not decide **CI passed**.
- Locale, README and Lexmit config changes run Lexmit's full-history checks.
- Release-note entries run the changelog check.
- Dependency Review checks pull requests that change `Cargo.toml`, `Cargo.lock`,
  `package.json` or `bun.lock`.

Security Audit runs `cargo audit` and `bun audit` every Monday and when a lockfile changes on
`main`. The translation bot runs when locale changes reach `main`. See
[After a translation is merged](locales/README.md#after-a-translation-is-merged).

Before making **CI passed** required on `main`, verify it on a regular pull request and a fork
pull request. The translation bot pushes its generated files directly to `main` with
`GITHUB_TOKEN`, so those pushes don't start another CI run. Verify that the bot can still push
under the proposed rules before enforcing them. If it needs a bypass, scope it to the bot.

## Pull request rules

Use the [pull request template](.github/pull_request_template.md) to summarize the change,
select its type and report validation results.

- Keep each pull request focused on one feature, fix or cleanup.
- Write commit messages in the [Conventional Commits](https://www.conventionalcommits.org/)
  style, `type(scope): subject`, such as `fix(editor): keep the draft when switching projects`.
  The commit-msg hook applies the same rules as Modrex's commitlint setup, the conventional
  preset: the type is one of `build`, `chore`, `ci`, `docs`, `feat`, `fix`, `perf`, `refactor`,
  `revert`, `style` or `test`; the subject starts in lowercase and has no full stop; the first
  line is at most 100 characters; and so is every other line, unless it holds a link. Git's
  usual merge, revert and fixup messages, such as `Merge branch 'main'`, are left alone, and
  lines starting with Git's comment character are not checked.
- List the commands you ran and their results.
- Add screenshots or a recording for visible interface changes.
- Don't commit secrets, tokens, private keys, build outputs or local logs.
- Don't rewrite unrelated code while fixing a small issue.

## Code style

- Prefer the project's existing patterns over new abstractions.
- The app never writes locale files itself. Every save goes through Lexmit.
- Run a project only with the exact Lexmit version it pins.
- Keep interface text in `locales/en.json`.
- Use clear errors that can be shown to translators.
- Use normal hyphens. Don't use em dashes.

## Release notes

For a change people using the app will notice, add a file such as
`.changes/keep-draft-on-switch.md`. Don't edit `CHANGELOG.md`: the release tooling builds the
next version's section from these files and removes them. If the same change already has an
entry, edit that one instead.

```md
---
category: fixed
---

Fixed an unfinished translation being lost when switching projects.
```

- Name the file in lowercase words separated by hyphens.
- `category` is one of `added`, `changed`, `deprecated`, `removed`, `fixed` or `security`.
- Write one sentence or a short paragraph in the past tense, for translators rather than
  developers. Leave out the list marker, pull request numbers and your name. They are added
  for you.

Two optional header lines:

- `prs: [12, 15]` names the pull requests the change came from. Without it, the entry links
  the pull request that created the file. Every later pull request that edits the file is
  linked too.
- `thanks: [@login, someone (Discord)]` credits people who didn't open a pull request, such as
  whoever reported the bug. `@login` becomes a link to that GitHub account.

A pull request with several user-visible changes adds several files. Internal changes, such as
refactors, tests and CI, need no entry. Run `bun scripts/changes.mts check` to check the
files the way CI does.

### Who gets credit

Release tooling isn't set up yet. When it is, it follows these rules, and until then the check
enforces the file format and the maintainer rule. Each entry names the authors and co-authors of
its pull requests. Maintainers are left out of
entries because they take part in nearly every change, and an entry can't thank a maintainer
either. The notes end with a thank-you to everyone whose pull request landed since the last
release.

Bots are never credited. A `Co-authored-by` email with no GitHub account is credited by name
only once a maintainer lists it under `people` in `.changes/co-authors.json`. One listed under
`bots` is never credited.

## Security

Report security issues privately, as described in [SECURITY.md](SECURITY.md). Don't open a
public issue with exploit details, tokens or private data.
