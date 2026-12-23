#!/bin/sh
# dist/SlackDMCleaner.app 을 만든다.
set -eu
cd "$(dirname "$0")"
cargo build --release --locked
app="dist/SlackDMCleaner.app"
rm -rf "$app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
cp target/release/slack-dm-cleaner "$app/Contents/MacOS/"
cp assets/AppIcon.icns "$app/Contents/Resources/"
cp assets/Info.plist "$app/Contents/"
codesign --force --sign - "$app"
echo "완료: $PWD/$app"
