#!/bin/sh
set -eu

repo=https://github.com/Tryanks/tcode
script=https://raw.githubusercontent.com/Tryanks/tcode/main/install.sh
app_id=com.tryanks.tcode

usage() {
  cat <<USAGE
Installs, updates or removes Tcode on Linux, for this account, without sudo.

  curl -fsSL $script | sh
  curl -fsSL $script | sh -s -- [option...]

  --headless    install tcode-headless, the server without a window
  --uninstall   remove Tcode and tcode-headless, and keep ~/.tcode
  --purge       with --uninstall, also delete ~/.tcode: threads, settings, worktrees
  --yes         with --purge, do not ask first
  --help        print this
USAGE
}

say() { printf '%s\n' "$@"; }

fail() {
  printf 'tcode: %s\n' "$*" >&2
  exit 1
}

fetch() {
  if command -v curl >/dev/null 2>&1; then
    if [ "$3" = quiet ]; then curl -fsSL "$1" -o "$2"; else curl -fL --progress-bar "$1" -o "$2"; fi
  elif command -v wget >/dev/null 2>&1; then
    if [ "$3" = quiet ]; then wget -q "$1" -O "$2"; else wget "$1" -O "$2"; fi
  else
    fail "curl or wget is needed to download Tcode"
  fi
}

is_running() {
  for process in /proc/[0-9]*/exe; do
    case "$(readlink "$process" 2>/dev/null)" in
      "$1" | "$1 (deleted)" | "$1.previous" | "$1.previous (deleted)") return 0 ;;
    esac
  done
  return 1
}

check_runs() {
  report="$(ldd "$1" 2>&1)" || :
  glibc="$(say "$report" | sed -n "s/.*version .GLIBC_\([0-9.]*\)' not found.*/\1/p" | sort -V | tail -n 1)"
  [ -z "$glibc" ] || fail "this release needs glibc $glibc or newer, and this system's is older. Nothing was installed."
  missing="$(say "$report" | sed -n 's/^[[:space:]]*\(.*\) => not found$/\1/p')"
  if [ -z "$missing" ]; then
    said="$("$1" --version 2>&1 </dev/null)" || fail "this release does not run on this system. Nothing was installed.
$said"
  fi
  if [ "$name" = tcode ] && ! PATH="$PATH:/usr/sbin:/sbin" ldconfig -p 2>/dev/null | grep -q 'libvulkan\.so\.1 '; then
    missing="${missing:+$missing
}libvulkan.so.1"
  fi
}

say_missing() {
  say "" "Before it can start, Tcode needs libraries this system does not have:"
  say "$missing" | sed 's/^/  /'
  [ "$name" = tcode ] || return 0
  if command -v apt-get >/dev/null 2>&1; then
    packages="sudo apt install libasound2t64 libfontconfig1 libgbm1 libwayland-client0 libx11-6 libxkbcommon0 libxkbcommon-x11-0 libvulkan1 mesa-vulkan-drivers"
  elif command -v dnf >/dev/null 2>&1; then
    packages="sudo dnf install alsa-lib fontconfig mesa-libgbm libwayland-client libX11 libxkbcommon libxkbcommon-x11 vulkan-loader mesa-vulkan-drivers"
  elif command -v pacman >/dev/null 2>&1; then
    packages="sudo pacman -S --needed alsa-lib fontconfig mesa wayland libx11 libxkbcommon libxkbcommon-x11 vulkan-icd-loader"
  else
    return 0
  fi
  say "Install them with:" "  $packages"
}

say_path() {
  case ":$PATH:" in *":$bin:"* | *":$HOME/.local/bin:"*) return 0 ;; esac
  say "" "$bin is not on your PATH. To run $name by name, add it and open a new terminal:"
  # shellcheck disable=SC2016
  case "${SHELL:-}" in
    */fish) say '  fish_add_path ~/.local/bin' ;;
    */zsh) say '  echo '\''export PATH="$HOME/.local/bin:$PATH"'\'' >> ~/.zshrc' ;;
    *) say '  echo '\''export PATH="$HOME/.local/bin:$PATH"'\'' >> ~/.bashrc' ;;
  esac
}

install_tcode() {
  case "$(uname -m)" in
    x86_64 | amd64) arch=x64 ;;
    aarch64 | arm64) arch=arm64 ;;
    *) fail "there is no Linux release for $(uname -m), only x86_64 and aarch64" ;;
  esac
  mkdir -p "$HOME/.local/bin"
  bin="$(cd "$HOME/.local/bin" && pwd -P)"

  stage="$(mktemp -d "$bin/.tcode-install.XXXXXX")"
  trap 'rm -rf "$stage"' EXIT
  trap 'exit 130' INT
  trap 'exit 143' TERM HUP

  fetch "$repo/releases/latest/download/SHA256SUMS.txt" "$stage/SHA256SUMS.txt" quiet ||
    fail "could not read the latest release from $repo/releases"
  archive="$(sed -n "s/^[0-9a-f]\{64\}  \($name-[0-9][^ ]*-linux-$arch\.tar\.gz\)\$/\1/p" "$stage/SHA256SUMS.txt")"
  [ -n "$archive" ] || fail "the latest release has no $name for Linux $arch"
  version="${archive#"$name"-}"
  version="${version%-linux-"$arch".tar.gz}"

  say "Downloading $name $version"
  fetch "$repo/releases/download/v$version/$archive" "$stage/$archive" progress ||
    fail "could not download $archive"
  (cd "$stage" && grep "  $archive\$" SHA256SUMS.txt | sha256sum -c - >/dev/null 2>&1) ||
    fail "$archive does not match its published checksum. Nothing was installed."
  tar -xzof "$stage/$archive" -C "$stage"

  if [ "$name" = tcode ]; then
    unpacked="$stage/${archive%.tar.gz}"
    binary="$unpacked/bin/tcode"
  else
    binary="$stage/tcode-headless"
  fi
  check_runs "$binary"

  if [ "$name" = tcode ]; then
    mkdir -p "${desktop_entry%/*}" "${icon%/*}"
    mv -f "$unpacked/share/icons/hicolor/1024x1024/apps/$app_id.png" "$icon"
    sed -e "s|^Exec=tcode\$|Exec=\"$bin/tcode\"|" -e "s|^Icon=.*|Icon=$icon|" \
      "$unpacked/share/applications/$app_id.desktop" >"$stage/entry"
    mv -f "$stage/entry" "$desktop_entry"
  fi
  mv -f "$binary" "$bin/$name"

  say "" "Installed $name $version in $bin"
  if [ "$name" = tcode ]; then
    say "Open Tcode from your applications, or run: tcode"
  else
    say "Start it with: tcode-headless serve"
  fi
  if is_running "$bin/$name"; then say "The $name that is running is still the old one. Restart it."; fi
  [ -z "$missing" ] || say_missing
  say_path
  first="$(command -v "$name" || :)"
  case "$first" in
    "" | "$bin/$name" | "$HOME/.local/bin/$name") ;;
    *) say "" "Another $name comes first on your PATH: $first" ;;
  esac
  say "" "To remove it:" "  curl -fsSL $script | sh -s -- --uninstall"
}

confirm_purge() {
  [ -e "$data" ] || return 0
  say "This deletes $data for good: threads, settings, pairings and sign-ins."
  worktrees=0
  for worktree in "$data"/worktrees/*/; do
    [ ! -d "$worktree" ] || worktrees=$((worktrees + 1))
  done
  [ "$worktrees" = 0 ] ||
    say "It holds $worktrees thread worktree(s) in $data/worktrees. Work in them that is not committed is lost."
  [ "$yes" = false ] || return 0
  (: </dev/tty) 2>/dev/null || fail "there is no terminal to ask on. Add --yes to delete it. Nothing was removed."
  printf 'Delete it? [y/N] '
  read -r answer </dev/tty || answer=
  case "$answer" in
    y | Y | yes) ;;
    *) fail "nothing was removed" ;;
  esac
}

uninstall_tcode() {
  bin="$HOME/.local/bin"
  [ ! -d "$bin" ] || bin="$(cd "$bin" && pwd -P)"
  data="$HOME/.tcode"
  for name in tcode tcode-headless; do
    if is_running "$bin/$name"; then fail "$name is running. Quit it and run this again. Nothing was removed."; fi
  done
  [ "$purge" = false ] || confirm_purge

  autostart="${XDG_CONFIG_HOME:-$HOME/.config}/autostart/$app_id.desktop"
  grep -qF "$bin/tcode" "$autostart" 2>/dev/null || autostart=
  removed=false
  for file in \
    "$bin/tcode" "$bin/tcode.previous" "$bin/.tcode.incoming" \
    "$bin/tcode-headless" "$bin/tcode-headless.previous" "$bin/.tcode-headless.incoming" \
    "$desktop_entry" "$icon" "$autostart"; do
    if [ -e "$file" ] || [ -L "$file" ]; then
      rm -f "$file"
      say "Removed $file"
      removed=true
    fi
  done
  if [ "$purge" = true ] && [ -e "$data" ]; then
    rm -rf "$data"
    say "Removed $data"
    removed=true
  fi

  [ "$removed" = true ] || say "Tcode is not installed in $bin."
  if [ -e "$data" ]; then
    say "" "Kept your threads and settings in $data. To delete them too:" \
      "  curl -fsSL $script | sh -s -- --uninstall --purge"
  fi
  for name in tcode tcode-headless; do
    other="$(command -v "$name" || :)"
    [ -z "$other" ] || say "" "$other was installed another way. Remove it the way it was installed."
  done
}

main() {
  name=tcode
  uninstall=false
  purge=false
  yes=false
  for option in "$@"; do
    case "$option" in
      --headless) name=tcode-headless ;;
      --uninstall) uninstall=true ;;
      --purge) purge=true ;;
      --yes) yes=true ;;
      --help | -h)
        usage
        exit 0
        ;;
      *) fail "unknown option $option; see --help" ;;
    esac
  done
  [ "$purge" = false ] || [ "$uninstall" = true ] || fail "--purge goes with --uninstall"
  [ "$(uname -s)" = Linux ] || fail "this script is for Linux. Other downloads: $repo/releases/latest"
  desktop_entry="${XDG_DATA_HOME:-$HOME/.local/share}/applications/$app_id.desktop"
  icon="${XDG_DATA_HOME:-$HOME/.local/share}/icons/hicolor/1024x1024/apps/$app_id.png"
  if [ "$uninstall" = true ]; then uninstall_tcode; else install_tcode; fi
}

main "$@"
