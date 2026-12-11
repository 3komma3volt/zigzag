#!/usr/bin/env bash
# Build the web package (wasm/: ZigZag's machine-file engine as
# WebAssembly, for JavaScript), test it, and pack it as an npm tarball.
# Usage: bash packaging/web/package.sh <source checkout> <version> [<pre-release>]
#
# <version> is the source's (ZigZag's). With <pre-release> (x.y.z-name.n),
# the tested package is given that version instead: a package tried out on
# npm between ZigZag releases, built from source that has no release tag.
#
# Needs Rust with the wasm32-unknown-unknown target, wasm-bindgen-cli at the
# version wasm/editor/Cargo.toml pins (for the editor), and Node 18+ with npm.
# binaryen's wasm-opt, if found, makes both modules smaller.
# Leaves dist/zigzag-embroidery-<version or pre-release>.tgz and
# dist/SHA256SUMS-web.txt in the source checkout.
set -euo pipefail
[[ ($# == 2 || $# == 3) && "$2" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]] || {
    echo "Usage: $0 <source checkout> <version x.y.z> [<pre-release x.y.z-name.n>]" >&2
    exit 1
}
source_dir=$(cd "$1" && pwd)
version=$2
label=${3:-$version}
[[ "$label" == "$version" || "$label" =~ ^[0-9]+\.[0-9]+\.[0-9]+-[0-9A-Za-z]+(\.[0-9A-Za-z]+)*$ ]] || {
    echo "A pre-release is named like 0.1.21-pre.1, not '$label'." >&2
    exit 1
}
[[ -f "$source_dir/wasm/build.sh" ]] || {
    echo "This source has no web package (wasm/): it came after it." >&2
    exit 1
}
dist="$source_dir/dist"
mkdir -p "$dist"
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
cd "$source_dir/wasm"

# The engine natively, then as WebAssembly.
cargo test --locked --quiet
bash build.sh
built=$(sed -n 's/.*"version": "\([^"]*\)".*/\1/p' pkg/package.json)
[[ "$built" == "$version" ]] || {
    echo "The package is version $built, not $version." >&2
    exit 1
}

# Every way of loading it, and every output for sample files in every
# format, the same from the WebAssembly as from native code.
ZZ_CORPUS="$work/corpus" cargo test --locked --quiet --release -- --ignored --exact tests::samples
ZZ_CORPUS="$work/corpus" ZZ_OUT="$work/native" cargo test --locked --quiet --release -- --ignored --exact tests::corpus
node test/load.mjs pkg "$work/corpus/planned.pes"
node test/corpus.mjs pkg "$work/corpus" "$work/wasm"
node test/compare.mjs "$work/native" "$work/wasm"
node test/editor.mjs pkg

# The tarball, and that it installs and runs as a dependency would.
name=$(sed -n 's/.*"name": "\([^"]*\)".*/\1/p' pkg/package.json)
if [[ "$label" != "$version" ]]; then
    sed "s/\"version\": \"$version\"/\"version\": \"$label\"/" pkg/package.json > "$work/package.json"
    cp "$work/package.json" pkg/package.json
fi
tarball="$name-$label.tgz"
(cd pkg && npm pack --silent --pack-destination "$dist" >/dev/null)
[[ -f "$dist/$tarball" ]] || {
    echo "npm pack didn't make $tarball." >&2
    exit 1
}
mkdir "$work/app"
tar -xzf "$dist/$tarball" -C "$work/app"
cat > "$work/app/try.mjs" <<JS
import { readFile } from "node:fs/promises";
import { load } from "./package/index.js";
import { readFileSync } from "node:fs";
const zz = await load();
if (zz.version !== "$version") throw new Error("engine is " + zz.version);
const pkg = JSON.parse(readFileSync(new URL("./package/package.json", import.meta.url)));
if (pkg.version !== "$label") throw new Error("package is " + pkg.version);
const d = zz.read(await readFile(process.argv[2]), "pes");
if (!(d.info().stats.stitches > 0)) throw new Error("no stitches read");
if (!(d.write("dst").length > 512)) throw new Error("no DST written");
JS
node "$work/app/try.mjs" "$work/corpus/planned.pes"
node test/editor.mjs "$work/app/package"

cd "$dist"
if command -v sha256sum >/dev/null 2>&1; then
    sha256sum "$tarball" > SHA256SUMS-web.txt
else
    shasum -a 256 "$tarball" > SHA256SUMS-web.txt
fi
echo "packed dist/$tarball ($(($(wc -c < "$tarball") / 1024)) KB)"
