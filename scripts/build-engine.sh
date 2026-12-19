#!/usr/bin/env bash
# Builds every engine in engine/wasm/* to web/src/engines/<name>/pkg.
# Needs: rustup target wasm32-unknown-unknown, wasm-bindgen-cli (same version as
# the wasm-bindgen crate), and web/node_modules (for wasm-opt from binaryen).
set -euo pipefail
root="$(cd "$(dirname "$0")/.." && pwd)"
wasm_opt="$root/web/node_modules/.bin/wasm-opt"

cd "$root/engine"
cargo build --release --target wasm32-unknown-unknown --workspace --exclude pdf-ops

for dir in wasm/*/; do
  name="$(basename "$dir")"                     # e.g. pdf
  crate="$(sed -n 's/^name = "\(.*\)"/\1/p' "$dir/Cargo.toml" | head -1 | tr - _)"
  out="$root/web/src/engines/$name/pkg"
  rm -rf "$out"
  wasm-bindgen --target web --out-dir "$out" --out-name engine \
    "target/wasm32-unknown-unknown/release/$crate.wasm"
  "$wasm_opt" -Oz --strip-debug --strip-producers --strip-target-features \
    "$out/engine_bg.wasm" -o "$out/engine_bg.wasm"
  printf '%-6s %8d bytes  (gzip %d)\n' "$name" \
    "$(wc -c < "$out/engine_bg.wasm")" "$(gzip -9c "$out/engine_bg.wasm" | wc -c)"
done
