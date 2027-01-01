#!/bin/bash
# Prints the section of a version in CHANGELOG.md, without its heading: the notes of its GitHub
# release. Fails if the version has no section, or an empty one. Usage: release-notes.sh <version>
set -euo pipefail

VERSION="${1:?usage: release-notes.sh <version>}"
CHANGELOG="$(dirname "$(readlink -f "$0")")/../CHANGELOG.md"

# Without the CR that git adds to the lines on Windows.
notes="$(awk -v heading="## [$VERSION]" '
  { sub(/\r$/, "") }
  index($0, heading) == 1 { found = 1; next }
  found && /^## \[/ { exit }
  found && /^\[[^]]+\]: / { exit }
  found { print }
' "$CHANGELOG" | sed -e '/./,$!d')"

if [[ -z "${notes//[[:space:]]/}" ]]; then
  echo "error: CHANGELOG.md has no notes for $VERSION" >&2
  exit 1
fi
printf '%s\n' "$notes"
