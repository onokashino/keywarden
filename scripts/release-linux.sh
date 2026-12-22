#!/bin/sh
# Build the Linux release folder: the service, kw, the browser bridge, the wallet service and the
# windows with their own copy of Qt. Runs inside the image from docker/Dockerfile.release:
#   release-linux.sh <output dir>
# The folder is what a release archive holds: install.sh next to the programs installs them.
set -eu
OUT=$1
ROOT=$(cd "$(dirname "$0")/.." && pwd)
cd "$ROOT"
# its own build folders: objects built against another C library must not be mixed in
T=${CARGO_TARGET_DIR:-$ROOT/target/release-linux}
export CARGO_TARGET_DIR=$T

cargo build --release --locked -p keywarden-daemon -p keywarden-cli -p keywarden-host \
  -p keywarden-wallet-core --bin keywardend --bin kw --bin keywarden-host --bin keywarden-walletd
cmake -S qt -B "$T/qt" -G Ninja -DCMAKE_BUILD_TYPE=Release
cmake --build "$T/qt" -j4 --target keywarden-qt
# overlays need layer-shell: without it the launcher would be an ordinary window
grep -q '^LayerShellQt_DIR:PATH=/' "$T/qt/CMakeCache.txt" || { echo "LayerShellQt not found" >&2; exit 1; }

rm -rf "$OUT"
mkdir -p "$OUT"
sh scripts/bundle-qt.sh "$T/qt" "$OUT"
for b in keywardend kw keywarden-host keywarden-walletd; do cp "$T/release/$b" "$OUT/"; done
cp -r README.md dist scripts/install.sh "$OUT/"
