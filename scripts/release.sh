#!/bin/sh
# Builds target/Sidestack-VERSION.dmg for other Macs. docs/releasing.md says where these come from:
#   SIGN_IDENTITY                               name of the certificate, such as "Developer ID Application"
#   NOTARY_KEY, NOTARY_KEY_ID, NOTARY_ISSUER    key for Apple's check: its file, id and issuer
# With --trial it does without them. macOS refuses such a .dmg on other Macs.
set -eu
cd "$(dirname "$0")/.."

if [ "${1:-}" = --trial ]; then
    trial=1
    unset SIGN_IDENTITY
else
    trial=
    : "${SIGN_IDENTITY:?}" "${NOTARY_KEY:?}" "${NOTARY_KEY_ID:?}" "${NOTARY_ISSUER:?}"
fi

notarytool() {
    command=$1
    shift
    xcrun notarytool "$command" "$@" --key "$NOTARY_KEY" --key-id "$NOTARY_KEY_ID" --issuer "$NOTARY_ISSUER"
}

# Has Apple check the file $1. Shows why when the answer is no.
notarize() {
    answer=$(notarytool submit "$1" --wait --output-format json)
    [ "$(echo "$answer" | jq -r .status)" = Accepted ] && return
    echo "$answer" >&2
    notarytool log "$(echo "$answer" | jq -r .id)" >&2
    exit 1
}

scripts/bundle.sh
app=target/Sidestack.app
version=$(cargo pkgid -p sidestack-app | sed 's/.*[#@]//')
dmg=target/Sidestack-$version.dmg

if [ -z "$trial" ]; then
    # Apple's answer goes into the app too, so that it opens without a connection once it is copied.
    ditto -c -k --keepParent "$app" target/Sidestack.zip
    notarize target/Sidestack.zip
    xcrun stapler staple "$app"
fi

rm -rf target/dmg "$dmg"
mkdir target/dmg
ditto "$app" target/dmg/Sidestack.app
ln -s /Applications target/dmg/Applications
hdiutil create -quiet -volname Sidestack -srcfolder target/dmg -format UDZO "$dmg"
rm -rf target/dmg

if [ -z "$trial" ]; then
    codesign --timestamp --sign "$SIGN_IDENTITY" "$dmg"
    notarize "$dmg"
    xcrun stapler staple "$dmg"
    spctl --assess --type open --context context:primary-signature --verbose "$dmg"
fi
echo "Built $dmg"
