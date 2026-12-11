#!/bin/sh
set -eu
cd "$(dirname "$0")"
case "$1" in
    ios-arm64) sdk=iphoneos; target=arm64-apple-ios27.0 ;;
    iossimulator-arm64) sdk=iphonesimulator; target=arm64-apple-ios27.0-simulator ;;
    *) exit 1 ;;
esac
shared=../../../crates/ios/host/Sources
xcrun --sdk "$sdk" swiftc -swift-version 5 -parse-as-library -emit-library -static -O \
    -target "$target" -sdk "$(xcrun --sdk "$sdk" --show-sdk-path)" -module-name TcodeMobileServices \
    "$shared/NativeUi.swift" "$shared/NativeDictation.swift" "$shared/NativeCamera.swift" "$shared/MachineBrowse.swift" \
    ../../../crates/client/src/speech/apple/Transcription.swift Services.swift -o "$2"
