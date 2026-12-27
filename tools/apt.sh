#!/bin/bash
# Builds a signed package source for apt from one package.
# Usage: tools/apt.sh PACKAGE.deb FOLDER   (the signing key must be in the keyring of gpg)
set -euo pipefail
package=$(realpath "$1") folder=$2

version=$(dpkg-deb --field "$package" Version)
mkdir -p "$folder/pool" "$folder/dists/stable/main/binary-amd64"
cp "$package" "$folder/pool/consigliere_${version}_amd64.deb"
cd "$folder"

apt-ftparchive packages pool > dists/stable/main/binary-amd64/Packages
gzip -9nk dists/stable/main/binary-amd64/Packages
release=$(mktemp)
trap 'rm -f "$release"' EXIT
apt-ftparchive \
  -o APT::FTPArchive::Release::Origin=Consigliere \
  -o APT::FTPArchive::Release::Label=Consigliere \
  -o APT::FTPArchive::Release::Suite=stable \
  -o APT::FTPArchive::Release::Codename=stable \
  -o APT::FTPArchive::Release::Architectures=amd64 \
  -o APT::FTPArchive::Release::Components=main \
  release dists/stable > "$release"
cp "$release" dists/stable/Release
gpg --batch --yes --clearsign --output dists/stable/InRelease dists/stable/Release
gpg --batch --yes --armor --detach-sign --output dists/stable/Release.gpg dists/stable/Release

cat > index.html <<END
<!doctype html>
<html lang="de">
<meta charset="utf-8">
<meta name="viewport" content="width=device-width">
<title>Consigliere</title>
<h1>Consigliere $version</h1>
<p>Paketquelle für Linux Mint und Ubuntu. Sie wird bei der Installation des Pakets eingerichtet.</p>
<p><a href="https://github.com/bany08/consigliere/releases">Herunterladen</a> · <a href="https://github.com/bany08/consigliere">Beschreibung</a></p>
</html>
END
