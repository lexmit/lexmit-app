#!/bin/sh
# Build the Windows x64 test package on Linux: target/lexmit-app-windows-x64.zip.
#
# Everything it downloads is checked against a pinned digest or a package signature, and kept
# under target/ (git-ignored):
# - the Rust version in rust-toolchain.toml with the x86_64-pc-windows-gnu target, through
#   rustup in an isolated home;
# - MinGW-w64 to link, from Arch Linux's signed packages (so this script needs pacman);
# - the npm Lexmit archives listed in sidecar/engines.json, compiled with Bun 1.5.0;
# - MinGit 2.56.1.2 (Git for Windows 2.56.1.windows.2).
#
# GPUI's Windows renderer normally needs fxc.exe at build time. vendor/gpui_renderer_d3d11 is
# patched to compile its shaders at run time instead, so the build works from Linux.
set -eu

root=$(CDPATH='' cd -- "$(dirname -- "$0")/.." && pwd)
cd "$root"
tools=$root/target/windows-toolchain
work=$root/target/windows-package-work
out=$root/target/lexmit-app-windows-x64.zip
target=x86_64-pc-windows-gnu
rust=$(sed -n 's/^channel = "\([^"]*\)"$/\1/p' rust-toolchain.toml)
[ -n "$rust" ] || { echo "No Rust version found in rust-toolchain.toml." >&2; exit 1; }

case "$(bun --version)" in
  1.5.0) ;;
  *) echo "Building the package requires Bun 1.5.0." >&2; exit 1 ;;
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
mkdir -p "$work/package/sidecar" "$work/package/tests"

# The shared builder also prepares the catalog runtime needed by Cargo.
bun sidecar/build.mts --windows "$work/package/sidecar/lexmit-sidecar.exe"
"$toolchain/bin/cargo" build --locked --release --target "$target" -p lexmit-app

# A single file outside the workspace, so rustc builds it directly.
"$toolchain/bin/rustc" --edition 2024 --target "$target" -C opt-level=2 -C strip=symbols \
    -C linker=x86_64-w64-mingw32-gcc -D warnings -o "$work/package/tests/decoy-git.exe" \
    scripts/windows/decoy-git.rs
cp scripts/windows/bunfig.toml scripts/windows/preload-marker.mts "$work/package/tests/"
cp "${CARGO_TARGET_DIR:-target}/$target/release/lexmit-app.exe" "$work/package/"
cp crates/desktop/fonts/OFL.txt "$work/package/NotoSerif-OFL.txt"
cp -R sidecar/licenses "$work/package/"
# Notepad reads either line ending, but older versions only CRLF.
sed 's/$/\r/' scripts/windows/TESTING.txt > "$work/package/TESTING.txt"
git rev-parse HEAD > "$work/package/COMMIT.txt"
sh scripts/windows/review-fixture.sh "$work/package/tests/review-0.4.0"

rm -f "$out"
(cd "$work/package" && bsdtar -a -cf "$out" -- *)
ls -l "$out"
sha256sum "$out"
