#!/bin/sh
# Create the disposable 0.4.0 project used in TESTING.txt.
set -eu

root=${1:?Pass a new directory for the review fixture}
mkdir -- "$root"
mkdir -- "$root/locales"

fixture_git() {
    git -C "$root" -c core.hooksPath=/dev/null -c core.autocrlf=false \
        -c user.name="Lexmit Test Fixture" -c user.email=fixture@example.test "$@"
}

fixture_git init -q --template= --initial-branch=main
printf '%s\n' '{"devDependencies":{"@shulha/lexmit":"0.4.0"}}' > "$root/package.json"
printf '%s\n' '{"localeDir":"locales","contributorsFile":"credits.json"}' > "$root/lexmit.config.json"
printf '%s\n' '{"filesSingle":"One file","files":"{{count}} files"}' > "$root/locales/en.json"
printf '%s\n' '{"filesSingle":"Un file","files":"{{count}} file"}' > "$root/locales/it.json"
printf '%s\n' '{"filesSingle":"Один файл","files":"{{count}} файлів"}' > "$root/locales/uk.json"
fixture_git add package.json lexmit.config.json locales
fixture_git commit -qm "Accept file count translations" --no-gpg-sign

# The plural stays Accepted. The singular needs Review in both languages.
printf '%s\n' '{"filesSingle":"One file selected","files":"{{count}} files"}' > "$root/locales/en.json"
fixture_git commit -qam "Clarify the singular file label" --no-gpg-sign
