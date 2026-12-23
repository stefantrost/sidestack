#!/bin/sh
# Gets Zig into .zig, which building the terminal's engine needs. Does nothing when it is there.
# libghostty-vt 1.1 needs Zig 0.17.
set -eu
cd "$(dirname "$0")/.."
version=0.17.1
[ "$(.zig/zig version 2>/dev/null || true)" = "$version" ] && exit 0
case "$(uname -sm)" in
"Darwin arm64")
    name=zig-aarch64-macos-$version
    sum=75f1bc7a1e9852f17ec9a0c1895f767c4ec56d46bc8a834920eece1d0359dd8d
    ;;
*)
    echo "Put Zig $version into .zig yourself: this script only knows Macs with Apple silicon." >&2
    exit 1
    ;;
esac
rm -rf .zig
mkdir .zig
curl -fsSL -o .zig/archive "https://ziglang.org/download/$version/$name.tar.xz"
echo "$sum  .zig/archive" | shasum -a 256 -c - > /dev/null
tar xf .zig/archive -C .zig --strip-components 1
rm .zig/archive
echo "Zig $(.zig/zig version) is in .zig"
