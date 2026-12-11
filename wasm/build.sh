#!/bin/sh
# Build the npm package into pkg/: zigzag.wasm, the JavaScript wrapper and
# its types. Needs Rust's wasm32-unknown-unknown target
# (`rustup target add wasm32-unknown-unknown`). If binaryen's wasm-opt is
# installed, the module is run through it too (smaller).
#
#   wasm/build.sh
#   FEATURES=--no-default-features wasm/build.sh   # without thread charts
#   FEATURES="--features cse" wasm/build.sh        # reading CSE too
#   EDITOR=0 wasm/build.sh                         # without the editor
#
# The editor (pkg/editor/, editor/) also needs wasm-bindgen-cli at the
# version editor/Cargo.toml pins, and is built unless EDITOR=0.
set -e
here="$(cd "$(dirname "$0")" && pwd)"
cd "$here"
cargo build --locked --release --target wasm32-unknown-unknown --lib --quiet $FEATURES
rm -rf pkg && mkdir -p pkg
wasm=target/wasm32-unknown-unknown/release/zigzag_wasm.wasm
# wasm-opt may use only what Rust's wasm32 target already uses (it records
# none of it in the module). --all-features let it add stringref, which
# Node 22 and today's browsers can't load: 0.1.21's first web build failed.
opt_features="--enable-bulk-memory --enable-bulk-memory-opt --enable-sign-ext \
--enable-mutable-globals --enable-nontrapping-float-to-int --enable-multivalue \
--enable-reference-types"
if command -v wasm-opt >/dev/null 2>&1; then
    if ! wasm-opt -Oz --converge $opt_features \
        --strip-debug --strip-producers "$wasm" -o pkg/zigzag.wasm; then
        echo "warning: wasm-opt failed on zigzag.wasm; using unoptimized module" >&2
        cp "$wasm" pkg/zigzag.wasm
    fi
else
    cp "$wasm" pkg/zigzag.wasm
fi
cp js/index.js js/index.d.ts README.md ../LICENSE ../NOTICE ../THIRD-PARTY-NOTICES.md pkg/

if [ "${EDITOR:-1}" != 0 ]; then
    want="$(sed -n 's/^wasm-bindgen = "=\(.*\)"/\1/p' editor/Cargo.toml)"
    have="$(wasm-bindgen --version 2>/dev/null | cut -d' ' -f2)"
    if [ "$have" != "$want" ]; then
        echo "The editor needs wasm-bindgen-cli $want (found '${have:-none}'):" >&2
        echo "  cargo install --locked wasm-bindgen-cli --version $want" >&2
        echo "or build without it: EDITOR=0 $0" >&2
        exit 1
    fi
    (cd editor && cargo build --locked --release --target wasm32-unknown-unknown --quiet)
    wasm-bindgen --target web --out-dir pkg/editor \
        editor/target/wasm32-unknown-unknown/release/zigzag_editor.wasm
    rm -f pkg/editor/.gitignore
    ewasm=pkg/editor/zigzag_editor_bg.wasm
    if command -v wasm-opt >/dev/null 2>&1; then
        if wasm-opt -Oz --converge $opt_features \
            --strip-debug --strip-producers "$ewasm" -o "$ewasm.opt"; then
            mv "$ewasm.opt" "$ewasm"
        else
            echo "warning: wasm-opt failed on zigzag_editor_bg.wasm; using unoptimized module" >&2
            rm -f "$ewasm.opt"
        fi
    fi
    (cd editor/icons && cargo run --locked --release --quiet -- ../../../src/editor/icon.rs) > pkg/editor/icons.json
    esize=$(wc -c < "$ewasm" | tr -d ' ')
    egz=$(gzip -9c "$ewasm" | wc -c | tr -d ' ')
    echo "built pkg/editor/: zigzag_editor_bg.wasm $((esize / 1024)) KB, $((egz / 1024)) KB gzipped"
fi
# The package's version is ZigZag's.
version="$(sed -n 's/^version = "\(.*\)"/\1/p' ../Cargo.toml | head -1)"
if [ "${EDITOR:-1}" = 0 ]; then
    node -e '
        const fs = require("fs");
        const p = JSON.parse(fs.readFileSync("js/package.json", "utf8"));
        p.version = process.argv[1];
        for (const k of Object.keys(p.exports)) if (k.startsWith("./editor")) delete p.exports[k];
        p.files = p.files.filter((f) => f !== "editor/");
        fs.writeFileSync("pkg/package.json", JSON.stringify(p, null, 2) + "\n");
    ' "$version"
else
    sed "s/\"version\": \"[^\"]*\"/\"version\": \"$version\"/" js/package.json > pkg/package.json
fi
size=$(wc -c < pkg/zigzag.wasm | tr -d ' ')
gz=$(gzip -9c pkg/zigzag.wasm | wc -c | tr -d ' ')
echo "built pkg/ $version: zigzag.wasm $((size / 1024)) KB, $((gz / 1024)) KB gzipped"
