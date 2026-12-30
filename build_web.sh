#!/usr/bin/env bash
# Build the browser version and its page into dist/. Requires:
#   * rustup target: wasm32-unknown-unknown
#   * trunk          (brew install trunk)
#   * brotli         (brew install brotli)
set -euo pipefail
cd "$(dirname "$0")"

# getrandom 0.3+ (pulled in by Bevy) needs to be told to use the browser's randomness.
export RUSTFLAGS='--cfg getrandom_backend="wasm_js"'

rm -rf dist
mkdir dist
cp -R site/. dist/
trunk build web/index.html --release --public-url ./ --dist dist/bevy

# The web server sends these smaller copies to browsers that accept Brotli.
brotli -q 9 dist/bevy/*.wasm dist/bevy/*.js
du -h dist/bevy/*
