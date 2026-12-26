#!/bin/sh
# Builds target/Sidestack.app, with the window and the `sidestack` command. Needs Xcode for the icon.
# It is signed for this Mac only, unless SIGN_IDENTITY names a certificate.
# With --install, also copies it to /Applications, closing the running copy before and opening it after, and links
# the command where Homebrew would.
set -eu
cd "$(dirname "$0")/.."
# Whatever is set outside: what is packed below has to be what was just built.
export CARGO_TARGET_DIR="$PWD/target"

installed=/Applications/Sidestack.app
running() { pgrep -qf "^$installed/Contents/MacOS/sidestack-app"; }

scripts/zig.sh
cargo build --release --locked -p sidestack-app -p sidestack
version=$(cargo pkgid -p sidestack-app | sed 's/.*[#@]//')

app=target/Sidestack.app
rm -rf "$app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
cp target/release/sidestack-app target/release/sidestack "$app/Contents/MacOS/"
sed "s/VERSION/$version/" app/macos/Info.plist > "$app/Contents/Info.plist"
scripts/notices.sh > "$app/Contents/Resources/Licenses.txt"
# actool reports errors on stdout, as a property list.
xcrun actool app/macos/Sidestack.icon --compile "$app/Contents/Resources" --app-icon Sidestack \
    --platform macosx --minimum-deployment-target 13.0 \
    --output-partial-info-plist target/icon.plist > target/icon.log || { cat target/icon.log; exit 1; }
[ -f "$app/Contents/Resources/Sidestack.icns" ] || { cat target/icon.log; exit 1; }

# The hardened runtime, which Apple asks for, is always on, so that what it forbids shows here first.
identity=${SIGN_IDENTITY:--}
[ "$identity" = - ] && time=--timestamp=none || time=--timestamp
sign() { codesign --force --options runtime $time --sign "$identity" "$@"; }
sign --identifier de.techscene.sidestack.command "$app/Contents/MacOS/sidestack"
sign "$app"
codesign --verify --strict --deep "$app"
echo "Built $app"

if [ "${1:-}" = --install ]; then
    if running; then
        osascript -e 'tell application "Sidestack" to quit'
        tries=0
        while running; do
            tries=$((tries + 1))
            [ "$tries" -le 50 ] || { echo "Sidestack doesn't quit." >&2; exit 1; }
            sleep 0.2
        done
    fi
    rm -rf "$installed"
    ditto "$app" "$installed"
    # `open` hands its environment to the app: a leftover SIDESTACK_DATA would change where it keeps its data.
    env -i HOME="$HOME" PATH=/usr/bin:/bin /usr/bin/open -a "$installed"
    echo "Installed and opened $installed"
    bin=/opt/homebrew/bin
    if [ -d "$bin" ]; then
        ln -sf "$installed/Contents/MacOS/sidestack" "$bin/sidestack"
        echo "Linked $bin/sidestack"
    fi
fi
