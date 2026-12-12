#!/usr/bin/env bash
set -euo pipefail

manifest=$(cygpath -u "$1")
out=$(cygpath -u "$2")
if [[ -s "$out/fuju_native.lib" && -s "$out/fuju_native.dll" && -s "$out/linker-args.txt" ]]; then
    exit 0
fi
commit=$(sed -n 's|.*<repository type="git" url="https://github.com/eimsound/Fuju" commit="\([a-f0-9]\{40\}\)".*|\1|p' "$manifest")
[[ -n "$commit" ]] || { echo "Cannot resolve the Fuju.Sdk source revision in $manifest" >&2; exit 1; }

mkdir -p "$out"
stage=$(mktemp -d "$out/build.XXXXXX")
trap 'cd "$out" && rm -rf "$stage"' EXIT
git -C "$stage" init --quiet
git -C "$stage" fetch --quiet --depth 1 https://github.com/eimsound/Fuju.git "$commit"
git -C "$stage" checkout --quiet --detach FETCH_HEAD
cd "$stage/native"
sh fetch.sh
toolchain=$(sed -n 's/^channel = "\(.*\)"/\1/p' rust-toolchain.toml)
rustup toolchain install "$toolchain" --profile minimal --target aarch64-pc-windows-msvc
CARGO_TERM_COLOR=never RUSTFLAGS="-Ctarget-feature=+crt-static" cargo "+$toolchain" rustc --locked --release \
    -p fuju-native --lib --no-default-features --features windows \
    --target aarch64-pc-windows-msvc --target-dir "$stage/build" \
    --crate-type staticlib,cdylib -- --print native-static-libs 2>&1 | tee "$stage/cargo.log"

sed -n 's/^note: native-static-libs: //p' "$stage/cargo.log" | tr ' ' '\n' | awk 'NF && !seen[$0]++' > "$stage/linker-args.txt"
test -s "$stage/linker-args.txt"
for file in fuju_native.lib fuju_native.dll; do
    mv -f "$stage/build/aarch64-pc-windows-msvc/release/$file" "$out/$file"
done
mv -f "$stage/linker-args.txt" "$out/linker-args.txt"
