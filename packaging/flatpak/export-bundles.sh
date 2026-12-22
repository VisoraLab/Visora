#!/bin/bash
# Exports a standalone .flatpak per architecture from the published repository. Installing one
# adds the repository as a remote, so that the app then updates through `flatpak update`.
set -euo pipefail

if [ "$#" -ne 3 ]; then
  echo "usage: $0 <ostree repo> <version> <out dir>" >&2
  exit 1
fi

REPO="$1"
VERSION="$2"
OUT="$3"
APP=io.github.VisoraLab.Visora
BRANCH=stable
FLATPAKREPO="$(dirname "$(readlink -f "$0")")/pages/visora.flatpakrepo"

URL="$(sed -n 's/^Url=//p' "$FLATPAKREPO")"
KEYRING="$(mktemp)"
trap 'rm -f "$KEYRING"' EXIT
sed -n 's/^GPGKey=//p' "$FLATPAKREPO" | base64 -d > "$KEYRING"

mkdir -p "$OUT" "$REPO/tmp" "$REPO/refs/remotes" "$REPO/refs/mirrors"
ARCHES="$(ostree refs --repo="$REPO" | sed -n "s#^app/$APP/\([^/]*\)/$BRANCH\$#\1#p")"
if [ -z "$ARCHES" ]; then
  echo "error: no $APP in $REPO" >&2
  exit 1
fi
for arch in $ARCHES; do
  bundle="$OUT/visora-$VERSION-$arch.flatpak"
  echo "==> $bundle"
  flatpak build-bundle --arch="$arch" --repo-url="$URL" \
    --runtime-repo=https://dl.flathub.org/repo/flathub.flatpakrepo \
    --gpg-keys="$KEYRING" "$REPO" "$bundle" "$APP" "$BRANCH"
done
rm -rf "$REPO/tmp"
