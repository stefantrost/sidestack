#!/bin/sh
# Builds target/Sidestack.app, signed for this Mac only. Needs Xcode for the icon.
set -eu
cd "$(dirname "$0")/.."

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
