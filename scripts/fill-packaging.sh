#!/bin/sh
# Writes the Homebrew formula and the AUR PKGBUILD for a published release into dist/, with the
# version and checksums filled in, ready to copy into the tap and the AUR repository.
#
#   scripts/fill-packaging.sh 0.1.0
#
# Reads SHA256SUMS of the GitHub release and the checksum of the tag's source archive.
set -eu

version=${1:?usage: scripts/fill-packaging.sh <version>}
repo=https://github.com/maxwellscode/tilog
mkdir -p dist
sums=$(curl -fsSL "$repo/releases/download/v$version/SHA256SUMS")
source_sha=$(curl -fsSL "$repo/archive/v$version.tar.gz" | shasum -a 256 | cut -d' ' -f1)

fill() { # template, output
  out=$(sed "s/@VERSION@/$version/g; s/@SHA_source@/$source_sha/" "$1")
  for target in aarch64-apple-darwin x86_64-apple-darwin aarch64-unknown-linux-musl \
    x86_64-unknown-linux-musl; do
    sha=$(printf '%s\n' "$sums" | awk -v f="tilog-$version-$target.tar.gz" '$2 == f { print $1 }')
    [ -n "$sha" ] || { echo "no checksum for $target in SHA256SUMS" >&2; exit 1; }
    out=$(printf '%s\n' "$out" | sed "s/@SHA_$target@/$sha/")
  done
  printf '%s\n' "$out" > "$2"
  echo "$2"
}

fill packaging/homebrew/tilog.rb dist/tilog.rb
fill packaging/aur/PKGBUILD dist/PKGBUILD
