#!/bin/sh
# Prints the licenses of all software built into the app and the command, which has to come with them.
# Needs a release build of the app: the terminal's engine is unpacked there.
set -eu
cd "$(dirname "$0")/.."
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

licenses() {
    find "$@" -type f \( -iname '*licen[sc]e*' -o -iname 'copying*' -o -iname '*notice*' \) ! -name '*.rs'
}

# Reads files with license texts of $1. A text that several parts share is printed once, below their names.
note() {
    while read -r file; do
        id=$(shasum "$file" | cut -d ' ' -f 1)
        cp "$file" "$work/$id.text"
        echo "$1" >> "$work/$id.names"
        touch "$work/found"
    done
    [ -f "$work/found" ] || { echo "No license text found for $1" >&2; exit 1; }
    rm "$work/found"
}

host=$(rustc -vV | sed -n 's/^host: //p')
linked=$(cargo tree --locked -p sidestack-app -p sidestack -e normal --target "$host" --prefix none --format '{p}' |
    sed 's/ (.*//' | sort -u)
cargo metadata --locked --format-version 1 --filter-platform "$host" > "$work/metadata"
jq -r '.packages[] | select(.source) | "\(.name) v\(.version)\t\(.source)\t\(.manifest_path)"' "$work/metadata" |
    while IFS="$(printf '\t')" read -r name source manifest; do
        echo "$linked" | grep -qxF "$name" || continue
        folder=$(dirname "$manifest")
        {
            licenses "$folder"
            # From the repository of one that is published without its license.
            missing=scripts/licenses/${name% v*}
            [ ! -f "$missing" ] || echo "$missing"
            # One repository with many crates has its license at the top.
            case $source in
            git+*) licenses "$(git -C "$folder" rev-parse --show-toplevel)" -maxdepth 1 ;;
            esac
        } | note "$name"
    done

engine=$(ls -td target/release/build/libghostty-vt-sys-*/out/src/libghostty-vt-*/ | head -1)
echo "$engine/LICENSE" | note "libghostty-vt"
jq -r '.third_party[] | select(.use == "linked") | "\(.name) \(.version)\t\(.path // "zig-pkg/" + .hash)"' \
    "$engine/deps/libghostty-vt-third-party.json" |
    while IFS="$(printf '\t')" read -r name folder; do
        licenses "$engine/$folder" -maxdepth 1 | note "$name"
    done

cat LICENSE
printf '\nSidestack contains the following software.\n'
for names in "$work"/*.names; do
    printf '\n%s\n\n' ================================================================================
    sort -u "$names"
    echo
    cat "${names%.names}.text"
done
