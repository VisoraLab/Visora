set windows-shell := ["powershell.exe", "-NoLogo", "-Command"]

rootdir := ''
prefix := home_directory() / '.local'
debug := '1'
name := 'visora'
appid := 'io.github.VisoraLab.Visora'
cargo-target-dir := env('CARGO_TARGET_DIR', 'target')
profile-flag := if debug == '1' { '' } else { '--release' }
bin-src := cargo-target-dir / if debug == '1' { 'debug' / name } else { 'release' / name }
base-dir := absolute_path(clean(rootdir / prefix))
share-dst := base-dir / 'share'
bin-dst := base-dir / 'bin' / name
desktop-dst := share-dst / 'applications' / appid + '.desktop'
metainfo-dst := share-dst / 'metainfo' / appid + '.metainfo.xml'
icon-dst := share-dst / 'icons/hicolor/scalable/apps' / appid + '.svg'
license-dst := share-dst / 'licenses' / appid / 'LICENSE'
flatpak-dir := 'packaging/flatpak'
flatpak-manifest := flatpak-dir / appid + '.json'

default: build

pull: fix test

build *args:
    cargo build {{ profile-flag }} {{ args }}

run *args: build
    {{ bin-src }} {{ args }}

install:
    install -Dm0755 {{ bin-src }} {{ bin-dst }}
    install -Dm0644 assets/linux/{{ appid }}.desktop {{ desktop-dst }}
    install -Dm0644 assets/linux/{{ appid }}.metainfo.xml {{ metainfo-dst }}
    install -Dm0644 assets/linux/{{ appid }}.svg {{ icon-dst }}
    install -Dm0644 LICENSE {{ license-dst }}

uninstall:
    rm -f {{ bin-dst }}
    rm -f {{ desktop-dst }}
    rm -f {{ metainfo-dst }}
    rm -f {{ icon-dst }}
    rm -f {{ license-dst }}

test:
    cargo test --workspace --all-features

fix: fmt fmt-just
    cargo clippy --workspace --all-targets --all-features --fix --allow-dirty --allow-staged

fmt:
    cargo fmt --all

fmt-just:
    just --fmt --unstable

# Build the Flatpak and install it for the current user. Needs flatpak-builder.
flatpak: flatpak-sources
    flatpak-builder --user --install-deps-from=flathub --force-clean --install \
        --state-dir={{ flatpak-dir }}/.flatpak-builder --repo={{ flatpak-dir }}/repo \
        {{ flatpak-dir }}/build {{ flatpak-manifest }}

# Write what the manifest needs besides the repository: a Cargo.lock resolved against the GPUI
# fork on GitHub (the root one may point to a local clone through .cargo/config.toml), every
# crate of it for a build without network, and the OpenSubtitles key ($VISORA_OPENSUBTITLES_KEY).
# Needs flatpak-cargo-generator (pipx install flatpak-cargo-generator).
flatpak-sources:
    #!/usr/bin/env bash
    set -euo pipefail
    out="$(realpath {{ flatpak-dir }})"
    work="$(mktemp -d)"
    trap 'rm -rf "$work"' EXIT
    # A copy without .cargo/: Cargo reads it from the working directory.
    git ls-files -z --cached --others --exclude-standard \
        | tar --null --ignore-failed-read -T - -c 2> /dev/null | tar -C "$work" -x
    (cd "$work" && cargo metadata --format-version 1 > /dev/null)
    cp "$work/Cargo.lock" "$out/Cargo.lock"
    # cargo-generator.py patches the generator, so it runs on the generator's interpreter, whose
    # shebang can carry arguments (`python -E` from pipx).
    read -r -a python <<< "$(sed -n '1s/^#!//p' "$(command -v flatpak-cargo-generator)")"
    "${python[@]}" "$out/cargo-generator.py" -o "$out/cargo-sources.json" "$out/Cargo.lock"
    printf '%s' "${VISORA_OPENSUBTITLES_KEY:-}" > "$out/opensubtitles-key"

# Export a standalone .flatpak per architecture from a published OSTree repository. Installing
# one adds that repository as a remote, for `flatpak update`. Needs flatpak and ostree.
flatpak-bundles repo version out:
    #!/usr/bin/env bash
    set -euo pipefail
    repofile={{ flatpak-dir }}/pages/visora.flatpakrepo
    keyring="$(mktemp)"
    trap 'rm -f "$keyring"' EXIT
    sed -n 's/^GPGKey=//p' "$repofile" | base64 -d > "$keyring"
    mkdir -p {{ out }} {{ repo }}/tmp {{ repo }}/refs/remotes {{ repo }}/refs/mirrors
    arches="$(ostree refs --repo={{ repo }} | sed -n 's#^app/{{ appid }}/\([^/]*\)/stable$#\1#p')"
    [ -n "$arches" ] || { echo "error: no {{ appid }} in {{ repo }}" >&2; exit 1; }
    for arch in $arches; do
        flatpak build-bundle --arch="$arch" --repo-url="$(sed -n 's/^Url=//p' "$repofile")" \
            --runtime-repo=https://dl.flathub.org/repo/flathub.flatpakrepo --gpg-keys="$keyring" \
            {{ repo }} {{ out }}/{{ name }}-{{ version }}-"$arch".flatpak {{ appid }} stable
    done
    rm -rf {{ repo }}/tmp

metainfo-check:
    appstreamcli validate --pedantic --explain --strict assets/linux/{{ appid }}.metainfo.xml
