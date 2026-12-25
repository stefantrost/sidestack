#!/bin/sh
# Makes Homebrew install a version: cask.sh VERSION SHA256. The release workflow calls it.
set -eu
cd "$(dirname "$0")/.."
cask=Casks/sidestack.rb
sed -i '' -e "s/^  version .*/  version \"$1\"/" -e "s/^  sha256 .*/  sha256 \"$2\"/" "$cask"
grep -qF "\"$1\"" "$cask" && grep -qF "\"$2\"" "$cask"
