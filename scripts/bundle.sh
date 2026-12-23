#!/bin/sh
# Builds target/Sidestack.app, signed for this Mac only. Needs Xcode for the icon.
# With --install, also copies it to /Applications, closing the running copy before and opening it after.
set -eu
cd "$(dirname "$0")/.."

installed=/Applications/Sidestack.app
running() { pgrep -qf "^$installed/Contents/MacOS/"; }

scripts/zig.sh
cargo build --release -p sidestack-app
version=$(cargo pkgid -p sidestack-app | sed 's/.*[#@]//')

app=target/Sidestack.app
rm -rf "$app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
cp target/release/sidestack-app "$app/Contents/MacOS/"
sed "s/VERSION/$version/" app/macos/Info.plist > "$app/Contents/Info.plist"
# actool reports errors on stdout, as a property list.
xcrun actool app/macos/Sidestack.icon --compile "$app/Contents/Resources" --app-icon Sidestack \
    --platform macosx --minimum-deployment-target 13.0 \
    --output-partial-info-plist target/icon.plist > target/icon.log || { cat target/icon.log; exit 1; }
[ -f "$app/Contents/Resources/Sidestack.icns" ] || { cat target/icon.log; exit 1; }
codesign --force --sign - "$app"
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
fi
