set windows-shell := ["powershell.exe", "-NoLogo", "-Command"]

rootdir := ''
prefix := home_directory() / '.local'
debug := '1'
name := 'visora'
appid := 'io.github.VisoraLab.Visora'
# The release, year and month, shown by `visora --version` with the commit and the profile.
version := '26.12'
# The commit, 7 characters. Read from git unless given: the Flatpak has no `.git`.
commit := ''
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

default: build

pull: fix test

[env('VISORA_COMMIT', if commit == '' { `git rev-parse --short=7 HEAD` } else { commit })]
[env('VISORA_VERSION', version)]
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

# Build the Flatpak and install it for the current user.
flatpak:
    packaging/flatpak/build.sh

# Shrink a screenshot to 1920x1080 at most and compress it without loss, as a PNG, into `output`, or in place without it.
compress_screenshot input output='':
    magick {{ quote(input) }} -resize '1920x1080>' {{ quote(if output == '' { input } else { output }) }}
    oxipng -o max --strip safe --alpha {{ quote(if output == '' { input } else { output }) }}

metainfo-check:
    appstreamcli validate --pedantic --explain --strict assets/linux/{{ appid }}.metainfo.xml
