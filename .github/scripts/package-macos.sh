#!/usr/bin/env bash
# Signing credentials are optional. With none of the six MACOS_* secrets the
# build ships unsigned; with all six it is signed, notarized and stapled; a
# partial set fails naming the missing secrets. They come from the
# maintainer's Apple Developer account (Developer ID Application certificate
# and a 10-character Team ID):
#   MACOS_CERTIFICATE          base64 of the Developer ID .p12 exported from
#                              Keychain Access "My Certificates" (includes the key)
#   MACOS_CERTIFICATE_PASSWORD password chosen for that .p12 export
#   MACOS_SIGN_IDENTITY        exact string from `security find-identity -v -p codesigning`
#   MACOS_NOTARY_APPLE_ID      Apple ID email used for notarization
#   MACOS_NOTARY_TEAM_ID       the Team ID
#   MACOS_NOTARY_PASSWORD      an app-specific password from account.apple.com
# Verify a signed release locally with
#   spctl -a -vvv -t open --context context:primary-signature tcode-*.dmg
#   xcrun stapler validate tcode-*.dmg
#   spctl -a -vvv -t exec /Applications/Tcode.app
#   xcrun stapler validate /Applications/Tcode.app
# Windows builds ship unsigned; there is no Sparkle-style updater.
set -euo pipefail

if [[ $# -ne 2 ]]; then
  echo "Usage: VERSION=<version> $0 <rust-target> <arch>" >&2
  exit 2
fi
target="$1"
arch="$2"

app="dist/Tcode.app"
zip="dist/tcode-${VERSION}-macos-${arch}.zip"
dmg="dist/tcode-${VERSION}-macos-${arch}.dmg"

mkdir -p \
  "$app/Contents/MacOS" \
  "$app/Contents/Resources"
cp "target/$target/release/tcode" "$app/Contents/MacOS/tcode"
cp assets/icons/app/tcode.icns "$app/Contents/Resources/tcode.icns"
chmod +x "$app/Contents/MacOS/tcode"
cat > "$app/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
  <key>CFBundleExecutable</key><string>tcode</string>
  <key>CFBundleIconFile</key><string>tcode.icns</string>
  <key>CFBundleIdentifier</key><string>com.tryanks.tcode</string>
  <key>CFBundleInfoDictionaryVersion</key><string>6.0</string>
  <key>CFBundleName</key><string>Tcode</string>
  <key>CFBundleDisplayName</key><string>Tcode</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleShortVersionString</key><string>${VERSION}</string>
  <key>CFBundleVersion</key><string>${VERSION}</string>
  <key>LSApplicationCategoryType</key><string>public.app-category.developer-tools</string>
  <key>LSMinimumSystemVersion</key><string>27.0</string>
  <key>NSHighResolutionCapable</key><true/>
  <key>NSMicrophoneUsageDescription</key><string>Tcode uses the microphone for voice input in the message composer.</string>
  <key>NSSpeechRecognitionUsageDescription</key><string>Tcode transcribes your speech on-device to type messages by voice.</string>
</dict></plist>
PLIST
plutil -lint "$app/Contents/Info.plist"

missing=()
for var in MACOS_CERTIFICATE MACOS_CERTIFICATE_PASSWORD MACOS_SIGN_IDENTITY \
           MACOS_NOTARY_APPLE_ID MACOS_NOTARY_TEAM_ID MACOS_NOTARY_PASSWORD; do
  [[ -n "${!var:-}" ]] || missing+=("$var")
done
signed=false
if (( ${#missing[@]} == 0 )); then
  signed=true
elif (( ${#missing[@]} < 6 )); then
  echo "::error::macOS signing partially configured; missing: ${missing[*]}" >&2
  exit 1
else
  echo "::notice::macOS signing secrets not configured — shipping an unsigned build."
fi

notarize() {
  local out status id
  out="$(xcrun notarytool submit "$1" \
    --apple-id "$MACOS_NOTARY_APPLE_ID" --team-id "$MACOS_NOTARY_TEAM_ID" \
    --password "$MACOS_NOTARY_PASSWORD" --wait --output-format json)"
  status="$(printf '%s' "$out" | plutil -extract status raw -)"
  id="$(printf '%s' "$out" | plutil -extract id raw -)"
  if [[ "$status" != "Accepted" ]]; then
    echo "::error::notarization $status for $1" >&2
    xcrun notarytool log "$id" --apple-id "$MACOS_NOTARY_APPLE_ID" \
      --team-id "$MACOS_NOTARY_TEAM_ID" --password "$MACOS_NOTARY_PASSWORD" >&2 || true
    exit 1
  fi
}

if [[ "$signed" == "true" ]]; then
  # Delete the temporary signing keychain and certificate even if signing fails.
  keychain="$RUNNER_TEMP/tcode-signing.keychain-db"
  cert_path="$RUNNER_TEMP/developer_id.p12"
  trap 'security delete-keychain "$keychain" 2>/dev/null || true; rm -f "$cert_path"' EXIT
  keychain_password="$(openssl rand -base64 24)"
  echo "$MACOS_CERTIFICATE" | base64 --decode > "$cert_path"
  security create-keychain -p "$keychain_password" "$keychain"
  security set-keychain-settings -lut 21600 "$keychain"
  security unlock-keychain -p "$keychain_password" "$keychain"
  security import "$cert_path" -P "$MACOS_CERTIFICATE_PASSWORD" \
    -t cert -f pkcs12 -k "$keychain" -T /usr/bin/codesign -T /usr/bin/security
  security set-key-partition-list -S apple-tool:,apple: \
    -k "$keychain_password" "$keychain" >/dev/null
  security list-keychain -d user -s "$keychain" login.keychain-db
  rm -f "$cert_path"

  # Notarization requires the hardened runtime.
  codesign --force --timestamp --options runtime \
    --entitlements assets/macos/tcode.entitlements \
    --sign "$MACOS_SIGN_IDENTITY" "$app"
  codesign --verify --strict --verbose=2 "$app"

  # Notarize + staple the app, so the .zip (built next) carries its ticket.
  notarize_zip="$RUNNER_TEMP/tcode-notarize.zip"
  ditto -c -k --sequesterRsrc --keepParent "$app" "$notarize_zip"
  notarize "$notarize_zip"
  xcrun stapler staple "$app"
  rm -f "$notarize_zip"

  codesign -dv --verbose=4 "$app" 2>&1 | grep 'flags=.*runtime' >/dev/null \
    || { echo "::error::hardened runtime flag missing on the app" >&2; exit 1; }
  spctl -a -vvv -t exec "$app"
fi

ditto -c -k --sequesterRsrc --keepParent "$app" "$zip"

mkdir -p dmg-root
ditto "$app" "dmg-root/Tcode.app"
ln -s /Applications dmg-root/Applications
hdiutil create -volname Tcode -srcfolder "$PWD/dmg-root" -ov \
  -fs HFS+ -format UDZO "$PWD/$dmg"

if [[ "$signed" == "true" ]]; then
  # The DMG needs its own notarization ticket, separate from the app inside.
  codesign --force --timestamp --sign "$MACOS_SIGN_IDENTITY" "$dmg"
  notarize "$dmg"
  xcrun stapler staple "$dmg"
  spctl -a -vvv -t open --context context:primary-signature "$dmg"
  echo "::notice::macOS build signed and notarized (app + DMG)."
fi

rm -rf "$app" dmg-root
