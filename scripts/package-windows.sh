#!/bin/sh
# Build the Windows x64 test package on Linux: target/lexmit-app-windows-x64.zip.
#
# Everything it downloads is checked against a pinned digest or a package signature, and kept
# under target/ (git-ignored):
# - Rust 1.100.1 with the x86_64-pc-windows-gnu target, through rustup in an isolated home;
# - MinGW-w64 to link, from Arch Linux's signed packages (so this script needs pacman);
# - the npm Lexmit archives listed in sidecar/engines.json, compiled with Bun 1.4.5;
# - MinGit 2.56.1.2 (Git for Windows 2.56.1.windows.2).
#
# GPUI's Windows backend normally needs fxc.exe at build time. vendor/gpui-pre-windows is
# patched to compile its shaders at run time instead, so the build works from Linux.
set -eu

root=$(CDPATH='' cd -- "$(dirname -- "$0")/.." && pwd)
cd "$root"
tools=$root/target/windows-toolchain
work=$root/target/windows-package-work
out=$root/target/lexmit-app-windows-x64.zip
target=x86_64-pc-windows-gnu
rust=1.100.1

mingit_url=https://github.com/git-for-windows/git/releases/download/v2.56.1.windows.2/MinGit-2.56.1.2-64-bit.zip
mingit_sha256=e9a9cad9be796c049d2bf709aadb728d85615011675b8e0c67548bda66f30d28
case "$(bun --version)" in
  1.4.5) ;;
  *) echo "Building the package requires Bun 1.4.5." >&2; exit 1 ;;
esac

# Rust for Windows, without touching the system toolchain or ~/.cargo/bin.
if [ ! -d "$tools/rustup/toolchains/$rust-x86_64-unknown-linux-gnu/lib/rustlib/$target" ]; then
    mkdir -p "$tools/dl"
    curl -sSfL -o "$tools/dl/rustup-init" \
        https://static.rust-lang.org/rustup/dist/x86_64-unknown-linux-gnu/rustup-init
    expected=$(curl -sSfL https://static.rust-lang.org/rustup/dist/x86_64-unknown-linux-gnu/rustup-init.sha256 | cut -d' ' -f1)
    echo "$expected  $tools/dl/rustup-init" | sha256sum -c --quiet
    chmod 755 "$tools/dl/rustup-init"
    CARGO_HOME=$tools/cargo RUSTUP_HOME=$tools/rustup "$tools/dl/rustup-init" -y -q \
        --no-modify-path --profile minimal --default-toolchain "$rust" --target "$target"
fi

# MinGW-w64 from Arch's signed packages, unpacked locally.
if [ ! -x "$tools/mingw/usr/bin/x86_64-w64-mingw32-gcc" ]; then
    mkdir -p "$tools/pkgs" "$tools/mingw"
    for url in $(pacman -Sp mingw-w64-gcc mingw-w64-binutils mingw-w64-crt mingw-w64-headers \
        mingw-w64-winpthreads); do
        file=$tools/pkgs/$(basename "$url")
        curl -sSfL -o "$file" "$url"
        curl -sSfL -o "$file.sig" "$url.sig"
        pacman-key --verify "$file.sig" "$file" >/dev/null 2>&1 ||
            { echo "Signature check failed: $file" >&2; exit 1; }
        bsdtar -xf "$file" -C "$tools/mingw" --exclude .PKGINFO --exclude .BUILDINFO \
            --exclude .MTREE --exclude .INSTALL
    done
fi

toolchain=$tools/rustup/toolchains/$rust-x86_64-unknown-linux-gnu
export RUSTUP_HOME=$tools/rustup RUSTC=$toolchain/bin/rustc
export PATH=$tools/mingw/usr/bin:$toolchain/bin:$PATH
export CARGO_TARGET_X86_64_PC_WINDOWS_GNU_LINKER=x86_64-w64-mingw32-gcc
export CC_x86_64_pc_windows_gnu=x86_64-w64-mingw32-gcc
export CXX_x86_64_pc_windows_gnu=x86_64-w64-mingw32-g++
export AR_x86_64_pc_windows_gnu=x86_64-w64-mingw32-ar
rm -rf "$work"
mkdir -p "$work/package/sidecar" "$work/package/tests" "$work/build"

# The shared builder also prepares the catalog runtime needed by Cargo.
sh sidecar/build.sh --windows "$work/package/sidecar/lexmit-sidecar.exe"
"$toolchain/bin/cargo" build --locked --release --target "$target" -p lexmit-app

curl -sSfL -o "$work/build/MinGit.zip" "$mingit_url"
echo "$mingit_sha256  $work/build/MinGit.zip" | sha256sum -c --quiet
mkdir -p "$work/package/sidecar/git"
bsdtar -xf "$work/build/MinGit.zip" -C "$work/package/sidecar/git"

# A single file outside the workspace, so rustc builds it directly.
"$toolchain/bin/rustc" --edition 2024 --target "$target" -C opt-level=2 -C strip=symbols \
    -C linker=x86_64-w64-mingw32-gcc -D warnings -o "$work/package/tests/decoy-git.exe" \
    scripts/windows/decoy-git.rs
cp scripts/windows/bunfig.toml scripts/windows/preload-marker.mts "$work/package/tests/"
cp "${CARGO_TARGET_DIR:-target}/$target/release/lexmit-app.exe" "$work/package/"
cp crates/desktop/fonts/OFL.txt "$work/package/NotoSerif-OFL.txt"
# Notepad reads either line ending, but older versions only CRLF.
sed 's/$/\r/' scripts/windows/TESTING.txt > "$work/package/TESTING.txt"
git rev-parse HEAD > "$work/package/COMMIT.txt"
sh scripts/windows/review-fixture.sh "$work/package/tests/review-0.4.0"

rm -f "$out"
(cd "$work/package" && bsdtar -a -cf "$out" -- *)
ls -l "$out"
sha256sum "$out"
