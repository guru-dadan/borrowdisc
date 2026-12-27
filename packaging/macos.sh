#!/usr/bin/env bash
# Usage: macos.sh VERSION
#
# Builds one application for Apple Silicon and Intel, and puts it in dist/ as a
# .dmg to install from and an archive to update with.
set -euo pipefail

version="$1"
work="$(mktemp -d)"
app="$work/BorrowDisc.app"
mkdir -p dist "$app/Contents/MacOS" "$app/Contents/Resources"

lipo -create -output "$app/Contents/MacOS/borrowdisc" \
    target/aarch64-apple-darwin/release/borrowdisc \
    target/x86_64-apple-darwin/release/borrowdisc
sed "s/@VERSION@/$version/g" packaging/Info.plist > "$app/Contents/Info.plist"
cp assets/icon.icns "$app/Contents/Resources/icon.icns"
cp LICENSE "$app/Contents/Resources/LICENSE"
# Ad-hoc signature only: without any, macOS reports the download as damaged.
codesign --force --sign - "$app"

tar -C "$work" -czf "dist/BorrowDisc-Update-$version-macos.tar.gz" BorrowDisc.app
# The link lets people drag the application into Applications.
ln -s /Applications "$work/Applications"
hdiutil create -volname BorrowDisc -srcfolder "$work" -ov -format UDZO "dist/BorrowDisc-$version-macos.dmg"
rm -rf "$work"
