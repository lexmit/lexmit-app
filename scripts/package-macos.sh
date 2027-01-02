#!/bin/sh
# Build a macOS test package on a Mac: target/lexmit-app-macos-<arm64|x64>.zip.
#
# Usage: sh scripts/package-macos.sh [arm64|x64]. The default is this Mac's own processor:
# arm64 for Apple Silicon, x64 for Intel. Either Mac can build both packages, but one for the
# other processor is larger, and Bun downloads that processor's runtime without a pinned digest.
# Build on a matching Mac for a release.
#
# Everything else it downloads is checked against a pinned or published digest, and kept under
# target/ (git-ignored):
# - the Rust version in rust-toolchain.toml, through rustup in an isolated home;
# - the npm Lexmit archives listed in sidecar/engines.json, compiled with the pinned Bun;
# - Git 2.56.1 from dugite-native, the build that GitHub Desktop ships.
#
# The app has only an ad-hoc signature, which costs nothing and which Apple Silicon requires.
# It is not notarized, so macOS asks before opening a downloaded copy. See macos/TESTING.txt.
set -eu

root=$(CDPATH='' cd -- "$(dirname -- "$0")/.." && pwd)
cd "$root"
[ "$(uname -s)" = Darwin ] || { echo "Building the macOS package requires a Mac." >&2; exit 1; }
case "$(uname -m)" in
  arm64) host=aarch64 own=arm64 ;;
  *) host=x86_64 own=x64 ;;
esac
arch=${1:-$own}
case "$arch" in
  arm64) target=aarch64-apple-darwin machine=arm64 ;;
  x64) target=x86_64-apple-darwin machine=x86_64 ;;
  *) echo "Usage: sh scripts/package-macos.sh [arm64|x64]" >&2; exit 2 ;;
esac

tools=$root/target/macos-toolchain
work=$root/target/macos-package-work-$arch
out=$root/target/lexmit-app-macos-$arch.zip
app=$work/Lexmit.app
rust=$(sed -n 's/^channel = "\([^"]*\)"$/\1/p' rust-toolchain.toml)
[ -n "$rust" ] || { echo "No Rust version found in rust-toolchain.toml." >&2; exit 1; }
version=$(sed -n 's/^version = "\([^"]*\)"$/\1/p' Cargo.toml)
[ -n "$version" ] || { echo "No app version found in Cargo.toml." >&2; exit 1; }

# Rust for both processors, without touching the system toolchain or ~/.cargo/bin.
toolchain=$tools/rustup/toolchains/$rust-$host-apple-darwin
export CARGO_HOME="$tools/cargo" RUSTUP_HOME="$tools/rustup"
if [ ! -d "$toolchain/lib/rustlib/$target" ]; then
    if [ ! -x "$tools/cargo/bin/rustup" ]; then
        mkdir -p "$tools/dl"
        url=https://static.rust-lang.org/rustup/dist/$host-apple-darwin/rustup-init
        curl -sSfL -o "$tools/dl/rustup-init" "$url"
        expected=$(curl -sSfL "$url.sha256" | cut -d' ' -f1)
        echo "$expected  $tools/dl/rustup-init" | shasum -a 256 -c - >/dev/null
        chmod 755 "$tools/dl/rustup-init"
        "$tools/dl/rustup-init" -y -q --no-modify-path --default-toolchain none
    fi
    "$tools/cargo/bin/rustup" toolchain install "$rust" --profile minimal --target "$target" \
        --no-self-update
fi

rm -rf "$work"
mkdir -p "$app/Contents/MacOS/sidecar"

# The shared builder also prepares the catalog runtime needed by Cargo.
bun sidecar/build.mts "--macos-$arch" "$app/Contents/MacOS/sidecar/lexmit-sidecar"
# Bun's own programs need macOS 13, so nothing here has to run on an older one.
PATH=$toolchain/bin:$PATH RUSTC=$toolchain/bin/rustc MACOSX_DEPLOYMENT_TARGET=13.0 \
    "$toolchain/bin/cargo" build --locked --release --target "$target" -p lexmit-app
cp "${CARGO_TARGET_DIR:-target}/$target/release/lexmit-app" "$app/Contents/MacOS/"
sed "s/@VERSION@/$version/" scripts/macos/Info.plist > "$app/Contents/Info.plist"
plutil -lint -s "$app/Contents/Info.plist"

# Sign from the inside out. The seal on the app covers everything in it.
for program in git/bin/git git/libexec/git-core/git-remote-http lexmit-sidecar; do
    codesign --force --sign - "$app/Contents/MacOS/sidecar/$program"
done
codesign --force --sign - "$app"
codesign --verify --deep --strict "$app"
for program in lexmit-app sidecar/lexmit-sidecar sidecar/git/bin/git \
    sidecar/git/libexec/git-core/git-remote-http; do
    [ "$(lipo -archs "$app/Contents/MacOS/$program")" = "$machine" ] ||
        { echo "$program is not built for $machine." >&2; exit 1; }
done

cp crates/desktop/fonts/OFL.txt "$work/NotoSerif-OFL.txt"
cp -R sidecar/licenses "$work/"
cp scripts/macos/TESTING.txt "$work/"
# Ends in -dirty when the package holds uncommitted changes.
git describe --always --dirty --abbrev=40 --exclude '*' > "$work/COMMIT.txt"
sh scripts/windows/review-fixture.sh "$work/review-0.4.0"

# ditto keeps the links and signatures that a plain zip would lose.
rm -f "$out"
ditto -c -k --norsrc --noextattr "$work" "$out"
ls -l "$out"
shasum -a 256 "$out"
