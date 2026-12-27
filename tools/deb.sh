#!/bin/bash
# Packs the finished program as an installer for Linux Mint, Ubuntu and Debian.
# Usage: tools/deb.sh PROGRAM LICENCES OUTPUT   (run in the folder with Cargo.toml)
set -euo pipefail
program=$1 licences=$2 output=$3

version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -n 1)
# The newest system library the program was linked against.
libc=$(objdump -T "$program" | grep -o 'GLIBC_[0-9.]*' | sort -Vu | tail -n 1 | cut -d_ -f2)
root=$(mktemp -d)
trap 'rm -rf "$root"' EXIT
chmod 755 "$root"

install -D -m 755 "$program" "$root/usr/bin/consigliere"
install -D -m 644 packaging/consigliere.desktop "$root/usr/share/applications/consigliere.desktop"
install -D -m 644 packaging/consigliere.svg "$root/usr/share/icons/hicolor/scalable/apps/consigliere.svg"
install -D -m 644 LICENSE "$root/usr/share/doc/consigliere/copyright"
install -D -m 644 "$licences" "$root/usr/share/doc/consigliere/Lizenzen-Bibliotheken.txt"
gzip -9n "$root/usr/share/doc/consigliere/Lizenzen-Bibliotheken.txt"
mkdir -m 755 "$root/DEBIAN"

# Most of these are loaded while the program starts, so no tool would find them.
cat > "$root/DEBIAN/control" <<END
Package: consigliere
Version: $version
Architecture: amd64
Section: sound
Priority: optional
Maintainer: bany08 <2777743+bany08@users.noreply.github.com>
Homepage: https://github.com/bany08/consigliere
Installed-Size: $(du -sk --apparent-size "$root/usr" | cut -f1)
Depends: libc6 (>= $libc), libgcc-s1, libegl1, libfontconfig1, libgl1, libwayland-client0, libwayland-egl1, libx11-6, libx11-xcb1, libxcursor1, libxi6, libxkbcommon0, libxkbcommon-x11-0, xdg-utils
Recommends: ffmpeg, lame, vorbis-tools, xdg-desktop-portal
Suggests: musepack-tools
Description: Verwaltung für die eigene Musiksammlung
 Bearbeitet die Angaben in Musikdateien, benennt Dateien um, ordnet sie in
 Ordner, findet doppelte Lieder und erstellt kurze Ausschnitte.
 .
 Manages music files: edit tags, rename, sort, find duplicates, make excerpts.
END
dpkg-deb --root-owner-group -Zxz --build "$root" "$output"
