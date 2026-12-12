#!/bin/sh
set -eu
root=$(CDPATH='' cd -- "$(dirname -- "$0")/.." && pwd)
name=lexmit-sidecar
out=$root/sidecar/bin/$name
if [ "${1-}" = "--windows" ]; then
    name=lexmit-sidecar.exe
    out=$(realpath -m -- "$2")
    shift 2
fi
case "$(bun --version)" in
  1.4.5) ;;
  *) echo "Building the prototype requires Bun 1.4.5." >&2; exit 1 ;;
esac

tmp=$(mktemp -d "$root/sidecar/.build.XXXXXX")
trap 'rm -rf -- "$tmp"' EXIT
trap 'exit 1' HUP INT TERM
bun "$root/sidecar/prepare.mts" "$tmp" "$@"
set -- --compile --no-compile-autoload-dotenv --no-compile-autoload-bunfig
if [ "$name" = lexmit-sidecar.exe ]; then
    set -- "$@" --target=bun-windows-x64
fi
(cd "$tmp" && bun build "$@" main.mjs --outfile "$name")

mkdir -p "$(dirname -- "$out")" "$root/sidecar/package/dist"
if [ "$name" = lexmit-sidecar ]; then
    cp -- "$(command -v git)" "$tmp/git"
    chmod 755 "$tmp/git"
    mv -- "$tmp/git" "$root/sidecar/bin/git"
fi
mv -- "$tmp/$name" "$out"
mv -- "$tmp/runtime.mjs" "$root/sidecar/package/dist/runtime.mjs"
