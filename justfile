set windows-shell := ["powershell.exe", "-NoLogo", "-Command"]
# For the functions of Android below.
set unstable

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
# The processors to build the application for, separated by spaces: `arm64-v8a` (phones),
# `armeabi-v7a` (older phones, 32-bit) or `x86_64` (the emulator). `adb shell getprop ro.product.cpu.abi` gives the phone's.
android-abi := 'arm64-v8a'
# The `minSdk` of packaging/android/*/build.gradle.kts.
android-api := '29'
# The `-t` of cargo-ndk for every processor.
android-targets := '-t ' + replace_regex(trim(android-abi), '\s+', ' -t ')
# The build type of packaging/android/app/build.gradle.kts. A debug build is a second app, "Visora
# Debug", beside the release.
android-build-type := if debug == '1' { 'Debug' } else { 'Release' }
android-app-id := appid + if debug == '1' { '.Debug' } else { '' }
# The logs of the application: its own, GPUI's backend and wgpu (all under `visora`), the GameActivity
# glue, and panics.
android-app-log-tags := '-s visora android-activity RustStdoutStderr'

# The target of Rust for a processor.
android-triple(abi) := if abi == 'arm64-v8a' { 'aarch64-linux-android' } else if abi == 'armeabi-v7a' { 'armv7-linux-androideabi' } else if abi == 'x86_64' { 'x86_64-linux-android' } else { error('unsupported android abi: ' + abi) }
# The target of the NDK's clang, which differs from Rust's for 32-bit ARM.
android-clang-triple(abi) := if abi == 'armeabi-v7a' { 'armv7a-linux-androideabi' } else { android-triple(abi) }
# FFmpeg and dav1d for Android, static: the FFMPEG_DIR of the engine.
android-ffmpeg-dir(abi) := justfile_directory() / 'packaging' / 'android' / 'ffmpeg' / abi
# The NDK 30 refuses a target without an API level, which cargo-ndk gives to bindgen (through
# FFmpeg's headers). bindgen reads BINDGEN_EXTRA_CLANG_ARGS_<triple>, with dashes, before the one
# cargo-ndk sets.
android-bindgen-args(abi) := '--target=' + android-clang-triple(abi) + android-api + ' --sysroot=' + android-ndk / 'toolchains' / 'llvm' / 'prebuilt' / 'linux-x86_64' / 'sysroot'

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

# Build the application for Android, install it on the phone connected to adb, start it and follow its logs.
android-app: android-app-install
    since="$(adb shell "date '+%m-%d %H:%M:%S.000'")" && adb shell am start -S -n {{ android-app-id }}/{{ appid }}.MainActivity && adb logcat -T "$since" {{ android-app-log-tags }}

# Build the application for Android: one APK, with a library for every processor of `android-abi`. The libraries of processors no longer built are removed first: Gradle would package them.
[env('ANDROID_HOME', android-sdk)]
[env('ANDROID_NDK_HOME', android-ndk)]
android-app-build:
    rm -rf packaging/android/app/src/main/jniLibs
    cargo ndk {{ android-targets }} -P {{ android-api }} -o packaging/android/app/src/main/jniLibs rustc -p app_mobile --lib --crate-type cdylib {{ profile-flag }}
    cd packaging/android && ./gradlew :app:assemble{{ android-build-type }}

# Install the application built by `android-app-build` on the phone connected to adb.
[env('ANDROID_HOME', android-sdk)]
android-app-install: android-app-build
    cd packaging/android && ./gradlew :app:install{{ android-build-type }}

# Build FFmpeg and dav1d for Android, once for each processor: packaging/android/ffmpeg/build.sh.
[env('ANDROID_NDK_HOME', android-ndk)]
android-ffmpeg:
    for abi in {{ android-abi }}; do packaging/android/ffmpeg/build.sh "$abi" {{ android-api }}; done

# Run the unit tests of the engine on the phone connected to adb, built for its processor unless `abi` is given. Not its integration tests: they make their media with the ffmpeg program.
[env('ANDROID_HOME', android-sdk)]
[env('ANDROID_NDK_HOME', android-ndk)]
android-test abi=`adb shell getprop ro.product.cpu.abi | tr -d '\r'`:
    packaging/android/ffmpeg/build.sh {{ abi }} {{ android-api }}
    env 'BINDGEN_EXTRA_CLANG_ARGS_{{ android-triple(abi) }}={{ android-bindgen-args(abi) }}' FFMPEG_DIR={{ quote(android-ffmpeg-dir(abi)) }} cargo ndk -t {{ abi }} -P {{ android-api }} test -p engine --lib {{ profile-flag }}

# Build the Flatpak and install it for the current user.
flatpak:
    packaging/flatpak/build.sh

# Shrink a screenshot to 1920x1080 at most and compress it without loss, as a PNG, into `output`, or in place without it.
compress_screenshot input output='':
    magick {{ quote(input) }} -resize '1920x1080>' {{ quote(if output == '' { input } else { output }) }}
    oxipng -o max --strip safe --alpha {{ quote(if output == '' { input } else { output }) }}

metainfo-check:
    appstreamcli validate --pedantic --explain --strict assets/linux/{{ appid }}.metainfo.xml
