#!/bin/sh
# Checks the Windows test decoy on any platform, since it is outside the Cargo workspace: it is
# formatted, builds without warnings, and on each run appends its line beside itself, prints its
# message and exits 1, as scripts/windows/TESTING.txt expects of decoy-git.exe.
set -eu
root=$(CDPATH='' cd -- "$(dirname -- "$0")/../.." && pwd)
cd "$root"
# Under target/, since a temporary folder may not allow running programs.
mkdir -p target
tmp=$(mktemp -d "$root/target/decoy-check.XXXXXXXX")
trap 'rm -rf -- "$tmp"' 0
trap 'exit 1' HUP INT TERM

rustfmt --check --edition 2024 scripts/windows/decoy-git.rs
rustc --edition 2024 -D warnings -o "$tmp/decoy-git" scripts/windows/decoy-git.rs

fail() {
    printf '%s\n' "$1" 'Its error output:' >&2
    cat "$tmp/stderr" >&2
    exit 1
}
for run in 1 2; do
    status=0
    "$tmp/decoy-git" status 2>"$tmp/stderr" || status=$?
    [ "$status" = 1 ] || fail "Run $run of the decoy exited $status, not 1."
    printf 'decoy git.exe: this is not Git\n' | cmp -s - "$tmp/stderr" || fail "Run $run printed something else."
done
line='The decoy git.exe ran instead of the bundled Git.'
printf '%s\n%s\n' "$line" "$line" | cmp -s - "$tmp/decoy-git-ran.txt" ||
    fail 'decoy-git-ran.txt should hold one line for each of the two runs.'
echo 'Windows test decoy OK.'
