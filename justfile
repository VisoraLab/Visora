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
android-sdk := env('ANDROID_HOME', home_directory() / 'Android' / 'Sdk')
# Also in `ndkVersion` of packaging/android/*/build.gradle.kts.
android-ndk := env('ANDROID_NDK_HOME', android-sdk / 'ndk' / '30.0.16248370')
# The processor of the phone: `adb shell getprop ro.product.cpu.abi`.
android-abi := 'arm64-v8a'
# The `minSdk` of packaging/android/*/build.gradle.kts.
android-api := '29'
# Only this one is built for now: packaging/android/ffmpeg/build.sh.
android-triple := if android-abi == 'arm64-v8a' { 'aarch64-linux-android' } else { error('unsupported android-abi: ' + android-abi) }
# FFmpeg and dav1d for Android, static: the FFMPEG_DIR of the engine.
android-ffmpeg-dir := justfile_directory() / 'packaging' / 'android' / 'ffmpeg' / android-abi
# The NDK 30 refuses a target without an API level, which cargo-ndk gives to bindgen (through
# FFmpeg's headers). bindgen reads this name, with dashes, before the one cargo-ndk sets.
android-bindgen-args := '--target=' + android-triple + android-api + ' --sysroot=' + android-ndk / 'toolchains' / 'llvm' / 'prebuilt' / 'linux-x86_64' / 'sysroot'
# The `applicationId` of packaging/android/play/build.gradle.kts.
android-play-id := appid + '.Play'
# The logs of the dev player, and what Rust writes to stdout and stderr (panics).
android-log-tags := '-s play RustStdoutStderr'
# The logs of the application: its own, GPUI's backend and wgpu (all under `visora`), the GameActivity
# glue, and panics.
android-app-log-tags := '-s visora android-activity RustStdoutStderr'
# The test video of `android-sample`, in the folder of debug builds.
android-sample := 'debug/android/sample.mp4'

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

# `am start -S` stops the running one first, which would keep the previous library. The logs start from
# the launch, on the clock of the phone: Ctrl+C stops them, not the player.
# Build the dev player for Android, install it on the phone connected to adb, start it and follow its logs. It plays the media opened last.
android-play: android-install
    since="$(adb shell "date '+%m-%d %H:%M:%S.000'")" && adb shell am start -S -n {{ android-play-id }}/android.app.NativeActivity && adb logcat -T "$since" {{ android-log-tags }}

# Open a media file of this computer with the dev player, as another app of the phone would ("Open with"), and follow its logs: the file is copied to Movies/Visora on the phone, and given by a content:// URI of the media store.
android-open file: android-install
    #!/usr/bin/env bash
    set -euo pipefail
    name="$(basename {{ quote(file) }})"
    adb push {{ quote(file) }} "/sdcard/Movies/Visora/$name"
    adb shell am broadcast -a android.intent.action.MEDIA_SCANNER_SCAN_FILE -d "'file:///sdcard/Movies/Visora/$name'" >/dev/null
    # The media store reads the file in the background: wait for its row, such as
    # `Row: 0 _id=1000068061, mime_type=video/mp4, _display_name=sample.mp4`.
    row=''
    for _ in $(seq 20); do
        row="$(adb shell content query --uri content://media/external/file --projection _id:mime_type:_display_name --where "\"relative_path='Movies/Visora/'\"" \
            | tr -d '\r' | awk -v end=", _display_name=$name" 'substr($0, length($0) - length(end) + 1) == end' | head -n 1)"
        [ -n "$row" ] && break
        sleep 0.5
    done
    if [ -z "$row" ]; then
        echo "the phone did not add $name to its media store" >&2
        exit 1
    fi
    id="$(sed -E 's/.* _id=([0-9]+),.*/\1/' <<< "$row")"
    mime="$(sed -E 's/.* mime_type=([^,]*),.*/\1/' <<< "$row")"
    since="$(adb shell "date '+%m-%d %H:%M:%S.000'")"
    adb shell am start -S -a android.intent.action.VIEW --grant-read-uri-permission -t "$mime" -d "content://media/external/file/$id" -n {{ android-play-id }}/android.app.NativeActivity
    adb logcat -T "$since" {{ android-log-tags }}

# Make a video of 20 s with a test pattern and a beep (720p, H.264 and AAC), once, and open it on the phone as `android-open` does.
android-sample: _android-sample (android-open android-sample)

_android-sample:
    mkdir -p {{ parent_directory(android-sample) }}
    test -f {{ android-sample }} || ffmpeg -loglevel error -f lavfi -i testsrc2=size=1280x720:rate=30:duration=20 -f lavfi -i sine=frequency=440:duration=20 -c:v libx264 -pix_fmt yuv420p -c:a aac {{ android-sample }}

# Build the dev player for Android and install it on the phone connected to adb.
[env('BINDGEN_EXTRA_CLANG_ARGS_' + android-triple, android-bindgen-args)]
[env('ANDROID_HOME', android-sdk)]
[env('ANDROID_NDK_HOME', android-ndk)]
[env('FFMPEG_DIR', android-ffmpeg-dir)]
android-install: android-ffmpeg
    cargo ndk -t {{ android-abi }} -P {{ android-api }} -o packaging/android/play/src/main/jniLibs rustc -p play --lib --crate-type cdylib {{ profile-flag }}
    cd packaging/android && ./gradlew :play:installDebug

# Build the application for Android, install it on the phone connected to adb, start it and follow its logs.
android-app: android-app-install
    since="$(adb shell "date '+%m-%d %H:%M:%S.000'")" && adb shell am start -S -n {{ appid }}/.MainActivity && adb logcat -T "$since" {{ android-app-log-tags }}

# Build the application for Android and install it on the phone connected to adb.
[env('ANDROID_HOME', android-sdk)]
[env('ANDROID_NDK_HOME', android-ndk)]
android-app-install:
    cargo ndk -t {{ android-abi }} -P {{ android-api }} -o packaging/android/app/src/main/jniLibs rustc -p app_mobile --lib --crate-type cdylib {{ profile-flag }}
    cd packaging/android && ./gradlew :app:installDebug

# Build FFmpeg and dav1d for Android, once: packaging/android/ffmpeg/build.sh.
[env('ANDROID_NDK_HOME', android-ndk)]
android-ffmpeg:
    packaging/android/ffmpeg/build.sh {{ android-abi }} {{ android-api }}

# Run the unit tests of the engine on the phone connected to adb. Not its integration tests: they make their media with the ffmpeg program.
[env('BINDGEN_EXTRA_CLANG_ARGS_' + android-triple, android-bindgen-args)]
[env('ANDROID_HOME', android-sdk)]
[env('ANDROID_NDK_HOME', android-ndk)]
[env('FFMPEG_DIR', android-ffmpeg-dir)]
android-test: android-ffmpeg
    cargo ndk -t {{ android-abi }} -P {{ android-api }} test -p engine --lib {{ profile-flag }}

# Follow the logs of the dev player on the phone, earlier ones included.
android-logs:
    adb logcat {{ android-log-tags }}

# Build the Flatpak and install it for the current user.
flatpak:
    packaging/flatpak/build.sh

# Shrink a screenshot to 1920x1080 at most and compress it without loss, as a PNG, into `output`, or in place without it.
compress_screenshot input output='':
    magick {{ quote(input) }} -resize '1920x1080>' {{ quote(if output == '' { input } else { output }) }}
    oxipng -o max --strip safe --alpha {{ quote(if output == '' { input } else { output }) }}

metainfo-check:
    appstreamcli validate --pedantic --explain --strict assets/linux/{{ appid }}.metainfo.xml
