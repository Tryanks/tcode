#!/usr/bin/env bash
set -euo pipefail

bin="$HOME/.cargo/bin"
mkdir -p "$bin"

fetch() {
  curl --fail --location --silent --show-error --retry 3 "$1"
}

release() {
  fetch "https://github.com/$1/releases/download/$2/$3" | tar -xzf - -C "$bin" --strip-components=1 "${3%.t*}/$4"
}

for tool in "$@"; do
  case "$tool" in
    nextest)
      case "$RUNNER_OS" in
        Linux) platform=linux ;;
        macOS) platform=mac ;;
        Windows) platform=windows-tar ;;
      esac
      fetch "https://get.nexte.st/0.9.154/$platform" | tar -xzf - -C "$bin"
      ;;
    cargo-machete)
      release bnjbvr/cargo-machete v0.10.1 cargo-machete-v0.10.1-x86_64-unknown-linux-musl.tar.gz cargo-machete
      ;;
    cargo-ndk)
      release bbqsrc/cargo-ndk v4.1.2 cargo-ndk-x86_64-unknown-linux-musl-v4.1.2.tgz cargo-ndk
      ;;
    wasm-bindgen)
      version="$(sed -n '/^name = "wasm-bindgen"$/{n;s/^version = "\(.*\)"$/\1/p;q;}' Cargo.lock)"
      release wasm-bindgen/wasm-bindgen "$version" "wasm-bindgen-$version-x86_64-unknown-linux-musl.tar.gz" wasm-bindgen
      ;;
    *)
      echo "Unknown tool: $tool" >&2
      exit 2
      ;;
  esac
done
