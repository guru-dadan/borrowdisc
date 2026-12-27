#!/usr/bin/env bash
# Usage: linux.sh VERSION APPIMAGETOOL
#
# Builds the AppImage and the .deb in dist/ from target/release/borrowdisc.
set -euo pipefail

version="$1"
appimagetool="$2"
work="$(mktemp -d)"
mkdir -p dist

# The files both packages install.
tree() {
    install -Dm755 target/release/borrowdisc "$1/usr/bin/borrowdisc"
    install -Dm644 packaging/borrowdisc.desktop "$1/usr/share/applications/borrowdisc.desktop"
    install -Dm644 assets/icon-256.png "$1/usr/share/icons/hicolor/256x256/apps/borrowdisc.png"
    install -Dm644 LICENSE "$1/usr/share/doc/borrowdisc/copyright"
}

app="$work/AppDir"
tree "$app"
cp packaging/borrowdisc.desktop "$app/"
cp assets/icon-256.png "$app/borrowdisc.png"
ln -s usr/bin/borrowdisc "$app/AppRun"
# The build container has no FUSE, so the tool unpacks itself to run.
ARCH=x86_64 "$appimagetool" --appimage-extract-and-run "$app" "dist/BorrowDisc-$version-x86_64.AppImage"

deb="$work/deb"
tree "$deb"
mkdir "$deb/DEBIAN"
# Most libraries are loaded while running, so they are listed by hand.
cat > "$deb/DEBIAN/control" <<CONTROL
Package: borrowdisc
Version: $version
Architecture: amd64
Maintainer: BorrowDisc project <noreply@github.com>
Section: games
Priority: optional
Homepage: https://github.com/guru-dadan/borrowdisc
Depends: libc6 (>= 2.35), libfontconfig1, libasound2, libudev1, libx11-6, libxcursor1, libxi6, libxkbcommon0, libxkbcommon-x11-0, libwayland-client0, curl
Recommends: libgl1, libvulkan1, pkexec | policykit-1
Description: PS1 emulator with full lid control
 Open the lid, swap the disc and close it again, as on the real console.
CONTROL
dpkg-deb --root-owner-group --build "$deb" "dist/borrowdisc_${version}_amd64.deb"
rm -rf "$work"
