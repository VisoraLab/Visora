#!/bin/bash
# Builds the Flatpak from this checkout and installs it for the current user: the release, or the
# nightly with `nightly`.
# Needs flatpak-builder and flatpak-cargo-generator; the runtime and SDK come from Flathub.
set -euo pipefail

HERE="$(dirname "$(readlink -f "$0")")"
cd "$HERE"

case "${1:-release}" in
  release) APP=io.github.VisoraLab.Visora ;;
  nightly) APP=io.github.VisoraLab.Visora.Nightly ;;
  *)
    echo "usage: $0 [release|nightly]" >&2
    exit 1
    ;;
esac

./generate-sources.sh
# --ccache keeps the compiled C and Rust between builds, in .flatpak-builder/ccache (see the manifest).
flatpak-builder --user --install-deps-from=flathub --force-clean --ccache --install \
  --repo=repo build "$APP.yaml"
echo "==> run it with: flatpak run $APP"
