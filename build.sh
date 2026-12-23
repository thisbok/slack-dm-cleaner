#!/bin/sh
# dist/SlackDMCleaner.app 을 만든다. UNIVERSAL=1이면 Apple silicon과 Intel을 모두 지원한다.
set -eu
cd "$(dirname "$0")"
bin=target/release/slack-dm-cleaner
if [ "${UNIVERSAL:-}" = 1 ]; then
  cargo build --release --locked --target aarch64-apple-darwin --target x86_64-apple-darwin
  mkdir -p target/release
  lipo -create -output "$bin" target/aarch64-apple-darwin/release/slack-dm-cleaner target/x86_64-apple-darwin/release/slack-dm-cleaner
else
  cargo build --release --locked
fi
app="dist/SlackDMCleaner.app"
rm -rf "$app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
cp "$bin" "$app/Contents/MacOS/"
cp assets/AppIcon.icns "$app/Contents/Resources/"
cp assets/Info.plist "$app/Contents/"
codesign --force --sign - "$app"
echo "완료: $PWD/$app"
