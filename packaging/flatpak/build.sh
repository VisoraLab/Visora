#!/bin/bash
# Builds the Flatpak from this checkout and installs it for the current user.
# Needs flatpak-builder and flatpak-cargo-generator; the runtime and SDK come from Flathub.
set -euo pipefail

HERE="$(dirname "$(readlink -f "$0")")"
cd "$HERE"

./generate-sources.sh
# --ccache keeps the compiled C and Rust between builds, in .flatpak-builder/ccache (see the manifest).
flatpak-builder --user --install-deps-from=flathub --force-clean --ccache --install \
  --repo=repo build io.github.VisoraLab.Visora.yaml
echo "==> run it with: flatpak run io.github.VisoraLab.Visora"
