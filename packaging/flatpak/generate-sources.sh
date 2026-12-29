#!/bin/bash
# Writes what the manifest needs besides the repository:
# - Cargo.lock, resolved against the GPUI fork on GitHub. The one at the root may point to a
#   local clone of GPUI (the [patch] of .cargo/config.toml), which the sandbox cannot reach.
# - cargo-sources.json, every crate of that lock, for a build without network.
# - opensubtitles-key, from $VISORA_OPENSUBTITLES_KEY, empty without it.
# - commit, the commit built, for `visora --version`: the sandbox has no .git.
# - io.github.VisoraLab.Visora.Nightly.yaml, the manifest of the nightly: the release's, with the
#   id, branch, program and variant of the nightly.
set -euo pipefail

HERE="$(dirname "$(readlink -f "$0")")"
ROOT="$(readlink -f "$HERE/../..")"

if ! command -v flatpak-cargo-generator > /dev/null; then
  echo "error: flatpak-cargo-generator is missing: pipx install flatpak-cargo-generator" >&2
  exit 1
fi

# A copy of the sources without .cargo/, so that Cargo resolves GPUI from git.
WORK="$(mktemp -d)"
trap 'rm -rf "$WORK"' EXIT
git -C "$ROOT" ls-files -z --cached --others --exclude-standard \
  | tar -C "$ROOT" --null --ignore-failed-read -T - -c 2> /dev/null \
  | tar -C "$WORK" -x
echo "==> resolving Cargo.lock"
# Cargo reads .cargo/ from the working directory, not from the manifest's.
(cd "$WORK" && cargo metadata --format-version 1 > /dev/null)
cp "$WORK/Cargo.lock" "$HERE/Cargo.lock"

echo "==> generating cargo-sources.json"
# cargo-generator.py patches the generator, so it runs on the interpreter the generator runs on.
# Its shebang can carry arguments, such as `python -E` from pipx.
read -r -a python <<< "$(sed -n '1s/^#!//p' "$(command -v flatpak-cargo-generator)")"
"${python[@]}" "$HERE/cargo-generator.py" -o "$HERE/cargo-sources.json" "$HERE/Cargo.lock"

printf '%s' "${VISORA_OPENSUBTITLES_KEY:-}" > "$HERE/opensubtitles-key"
git -C "$ROOT" rev-parse --short=7 HEAD > "$HERE/commit"

sed -e 's/^id: io\.github\.VisoraLab\.Visora$/id: io.github.VisoraLab.Visora.Nightly/' \
  -e 's/^branch: stable$/branch: nightly/' \
  -e 's/^command: visora$/command: visora-nightly/' \
  -e 's/variant=release/variant=nightly/g' \
  -e 's/org\.mpris\.MediaPlayer2\.visora$/org.mpris.MediaPlayer2.visora-nightly/' \
  "$HERE/io.github.VisoraLab.Visora.yaml" > "$HERE/io.github.VisoraLab.Visora.Nightly.yaml"
