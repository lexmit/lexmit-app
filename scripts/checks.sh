#!/bin/sh
# Runs the checks CI requires on a pull request. Needs Bun, Node 22 or later, Rust, and
# bun install for Lexmit and Bun's type definitions.
set -eu
cd "$(dirname -- "$0")/.."

step() { printf '\n== %s\n' "$*"; }

if [ ! -d node_modules/@types/bun ] || [ ! -x node_modules/.bin/lexmit ]; then
    printf '%s\n' 'Run bun install first. See CONTRIBUTING.md#requirements.' >&2
    exit 1
fi

step 'Repository scripts'
bun check
bun test ./scripts ./.github/scripts
for script in sidecar/build.sh scripts/*.sh scripts/windows/*.sh .githooks/pre-commit .githooks/commit-msg; do sh -n "$script"; done

step 'Pinned versions'
bun scripts/consistency.mts

step 'Release notes'
bun scripts/changes.mts check

step 'Translations'
bun run i18n:check
bun run i18n:verify

step 'Rust formatting'
cargo fmt --all --check

step 'Windows test decoy'
sh scripts/windows/check-decoy.sh

# Always rebuild, so the tests never run against a sidecar from older build inputs.
step 'Sidecar'
sh sidecar/build.sh
bun sidecar/smoke.mts

step 'Clippy'
cargo clippy --locked --workspace --all-targets -- -D warnings

step 'Tests'
cargo test --locked --workspace
