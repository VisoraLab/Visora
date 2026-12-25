#!/bin/bash
# Writes update.json in the folder of the files of a release: what the app reads to find out that
# a newer build exists (crates/updates), with its notes and, for each APK, its processor, its link,
# its size and its digest.
# Usage: update-manifest.sh <tag> <version> <build> <notes.md> <folder>
#   tag      the tag of the GitHub release, such as v26.12.2 or nightly
#   version  as the user reads it
#   build    the versionCode of the APKs
#   notes.md a section of CHANGELOG.md, as release-notes.sh prints it; may be empty
set -euo pipefail

TAG="${1:?usage: update-manifest.sh <tag> <version> <build> <notes.md> <folder>}"
VERSION="${2:?missing the version}"
BUILD="${3:?missing the build}"
NOTES="${4:?missing the notes}"
FOLDER="${5:?missing the folder}"
REPOSITORY="${GITHUB_REPOSITORY:?missing GITHUB_REPOSITORY}"

# The sections of Keep a Changelog (### Added), each with its lines (- ...), without the
# backquotes of Markdown, which the app does not draw.
notes="$(jq -R -s '
  split("\n") | reduce .[] as $line ([];
    if ($line | startswith("### ")) then
      . + [{section: ($line | ltrimstr("### ")), items: []}]
    elif ($line | startswith("- ")) and length > 0 then
      .[-1].items += [$line | ltrimstr("- ") | gsub("`"; "")]
    else . end)
' "$NOTES")"

assets='[]'
for apk in "$FOLDER"/*.apk; do
  file="$(basename "$apk")"
  # As Rust names the processor (target_arch).
  case "$file" in
    *arm64-v8a*) arch=aarch64 ;;
    *armeabi-v7a*) arch=arm ;;
    *x86_64*) arch=x86_64 ;;
    *)
      echo "error: cannot tell the processor of $file" >&2
      exit 1
      ;;
  esac
  assets="$(jq \
    --arg arch "$arch" \
    --arg url "https://github.com/$REPOSITORY/releases/download/$TAG/$file" \
    --argjson size "$(stat -c %s "$apk")" \
    --arg sha256 "$(sha256sum "$apk" | cut -d ' ' -f 1)" \
    '. + [{platform: "android", arch: $arch, url: $url, size: $size, sha256: $sha256}]' \
    <<< "$assets")"
done
if [[ "$assets" == '[]' ]]; then
  echo "error: no APK in $FOLDER" >&2
  exit 1
fi

jq -n \
  --arg version "$VERSION" \
  --argjson build "$BUILD" \
  --argjson notes "$notes" \
  --argjson assets "$assets" \
  '{version: $version, build: $build, notes: $notes, assets: $assets}' \
  > "$FOLDER/update.json"
cat "$FOLDER/update.json"
