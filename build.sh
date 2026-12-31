#!/bin/sh
# Builds Fire for Linux: bin/fire, without the name of your home folder in it.
#   ./build.sh              for this computer and others with a system as new as this one
#   ./build.sh --portable   for every Linux since 2018 (glibc 2.28). Needs `pip install ziglang cargo-zigbuild`
set -eu
cd "$(dirname "$0")"
separator=$(printf '\037')
export CARGO_ENCODED_RUSTFLAGS="-Cstrip=symbols${separator}--remap-path-prefix=$HOME=~${separator}--remap-path-prefix=$PWD=fire"
target="$(uname -m)-unknown-linux-gnu"
if [ "${1:-}" = "--portable" ]; then
    cargo zigbuild --release --target "$target.2.28"
else
    cargo build --release --target "$target"
fi
mkdir -p bin
# A new file, so that a running Fire can go on with the old one.
cp "${CARGO_TARGET_DIR:-target}/$target/release/fire" bin/fire.new
mv bin/fire.new bin/fire
echo "made $PWD/bin/fire"
