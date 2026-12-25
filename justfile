set windows-shell := ["powershell.exe", "-NoLogo", "-Command"]
set unstable
set lists

rootdir := ''
prefix := home_directory() / '.local'
debug := '1'
name := 'visora'
appid := 'io.github.VisoraLab.Visora'
# The release, `AA.MM` (year and month), then `.N` for the Nth release within the month, shown by
# `visora --version` with the commit and the profile.
version := '26.12.1'
# The commit, 7 characters. Read from git unless given: the Flatpak has no `.git`.
commit := `git rev-parse --short=7 HEAD`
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
# Space-separated: arm64-v8a, armeabi-v7a, x86_64.
android-abi := 'arm64-v8a'
# The `minSdk` of packaging/android/*/build.gradle.kts.
android-min-api := '29'
android-build-type := if debug == '1' { 'Debug' } else { 'Release' }
android-app-id := appid + if debug == '1' { '.Debug' } else { '' }
android-app-log-tags := '-s visora android-activity RustStdoutStderr'
# The `versionCode` of the APK, AAMMNN: 26.12 is 261200, 26.12.1 is 261201, so that each release,
# the next month's included, is greater than the one before (at most 99 within a month).
android-version-code := if version =~ '^\d{2}\.\d{2}(\.\d{1,2})?$' { replace(replace_regex(replace_regex(version, '^(\d+\.\d+)$', '${1}.0'), '\.(\d)$', '.0${1}'), '.', '') } else { error('the version is not AA.MM or AA.MM.N: ' + version) }
android-app-apk := 'packaging/android/app/build/outputs/apk' / lowercase(android-build-type) / 'app-' + lowercase(android-build-type) + '.apk'

default: build

pull: fix test

[env('VISORA_COMMIT', commit)]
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

android-triple(abi) := if abi == 'arm64-v8a' { 'aarch64-linux-android' } else if abi == 'armeabi-v7a' { 'armv7-linux-androideabi' } else if abi == 'x86_64' { 'x86_64-linux-android' } else { error('unsupported android abi: ' + abi) }
# The NDK's clang names 32-bit ARM differently from Rust.
android-clang-triple(abi) := if abi == 'armeabi-v7a' { 'armv7a-linux-androideabi' } else { android-triple(abi) }
android-ffmpeg-dir(abi) := justfile_directory() / 'packaging' / 'android' / 'ffmpeg' / abi
# The NDK 30 refuses the target without an API level that cargo-ndk gives to bindgen.
android-bindgen-args(abi) := '--target=' + android-clang-triple(abi) + android-min-api + ' --sysroot=' + android-ndk / 'toolchains' / 'llvm' / 'prebuilt' / 'linux-x86_64' / 'sysroot'
# What a build of the engine needs: FFmpeg's folder and bindgen's target, for one processor.
android-engine-env(abi) := 'env ' + quote('BINDGEN_EXTRA_CLANG_ARGS_' + android-triple(abi) + '=' + android-bindgen-args(abi)) + ' FFMPEG_DIR=' + quote(android-ffmpeg-dir(abi))

# Build, install and start the Android app, then follow its logs.
android-app: android-app-install
    since="$(adb shell "date '+%m-%d %H:%M:%S.000'")" && adb shell am start -S -n {{ android-app-id }}/{{ appid }}.MainActivity && adb logcat -T "$since" {{ android-app-log-tags }}

# Build the Android APK, for every processor of `android-abi`.
[env('ANDROID_HOME', android-sdk)]
android-app-build: _android-app-clean *(_android-app-lib *split(android-abi))
    cd packaging/android && ./gradlew :app:assemble{{ android-build-type }} -PversionName={{ version }} -PversionCode={{ android-version-code }}

# Gradle would package the libraries of processors no longer built.
_android-app-clean:
    rm -rf packaging/android/app/src/main/jniLibs

# One processor at a time: FFmpeg is not the same for each.
[env('ANDROID_HOME', android-sdk)]
[env('ANDROID_NDK_HOME', android-ndk)]
[env('VISORA_COMMIT', commit)]
[env('VISORA_VERSION', version)]
_android-app-lib abi: (_android-ffmpeg abi)
    {{ android-engine-env(abi) }} cargo ndk -t {{ abi }} -P {{ android-min-api }} -o packaging/android/app/src/main/jniLibs rustc -p app --lib --crate-type cdylib {{ profile-flag }}

# Build the Android app and install it on the phone connected to adb.
# Pushed compressed, then installed on the phone: `adb install` and Gradle stream the APK as it is,
# three times slower over Wi-Fi.
android-app-install: android-app-build
    adb push -z zstd {{ android-app-apk }} /data/local/tmp/visora.apk
    adb shell 'pm install -r -t /data/local/tmp/visora.apk; status=$?; rm -f /data/local/tmp/visora.apk; exit $status'

# Build FFmpeg and dav1d for every processor of `android-abi`, once.
android-ffmpeg: *(_android-ffmpeg *split(android-abi))

[env('ANDROID_NDK_HOME', android-ndk)]
_android-ffmpeg abi:
    packaging/android/ffmpeg/build.sh {{ abi }} {{ android-min-api }}

# Print the key of the CI cache of FFmpeg for one processor: it changes with the NDK, the API and the script.
android-ffmpeg-cache-key abi:
    @echo android-ffmpeg-{{ abi }}-{{ file_name(android-ndk) }}-api{{ android-min-api }}-{{ sha256_file('packaging/android/ffmpeg/build.sh') }}

# Run the unit tests of the engine on the phone connected to adb.
[env('ANDROID_HOME', android-sdk)]
[env('ANDROID_NDK_HOME', android-ndk)]
android-test abi=`adb shell getprop ro.product.cpu.abi | tr -d '\r'`: (_android-ffmpeg abi)
    {{ android-engine-env(abi) }} cargo ndk -t {{ abi }} -P {{ android-min-api }} test -p engine --lib {{ profile-flag }}

# Lint the code built for Android, for every processor of `android-abi`.
android-clippy: *(_android-clippy *split(android-abi))

[env('ANDROID_HOME', android-sdk)]
[env('ANDROID_NDK_HOME', android-ndk)]
_android-clippy abi: (_android-ffmpeg abi)
    {{ android-engine-env(abi) }} cargo ndk -t {{ abi }} -P {{ android-min-api }} clippy -p engine -p app --all-targets -- -D warnings

# Build the Flatpak and install it for the current user.
flatpak:
    packaging/flatpak/build.sh

# Shrink a screenshot to 1920x1080 at most and compress it without loss, as a PNG, into `output`, or in place without it.
compress_screenshot input output='':
    magick {{ quote(input) }} -resize '1920x1080>' {{ quote(if output == '' { input } else { output }) }}
    oxipng -o max --strip safe --alpha {{ quote(if output == '' { input } else { output }) }}

metainfo-check:
    appstreamcli validate --pedantic --explain --strict assets/linux/{{ appid }}.metainfo.xml
