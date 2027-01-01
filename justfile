set windows-shell := ["powershell.exe", "-NoLogo", "-Command"]
set unstable
set lists
set dotenv-load

rootdir := ''
prefix := home_directory() / '.local'
# What is built: `debug`, `release`, or `nightly`, a release build beside the stable one, with its own
# name, icon and files.
variant := 'debug'
# Cargo features of the app for Android or of the installer for Windows, such as `fake-update`.
features := ''
name := 'visora'
# Also the package of the Java classes of the Android app, whatever the variant.
appid := 'io.github.VisoraLab.Visora'
desktop-app-id := appid + if variant == 'nightly' { '.Nightly' } else { '' }
bin-name := if variant == 'nightly' { name + '-nightly' } else { name }
# The release, `AA.MM` (year and month), then `.N` for the Nth release within the month, shown by
# `visora --version` with the commit and the profile.
version := '26.12.1'
# The commit, 7 characters. Read from git unless given: the Flatpak has no `.git`.
commit := `git rev-parse --short=7 HEAD`
cargo-target-dir := env('CARGO_TARGET_DIR', 'target')
# The Cargo profile, that of the variant unless given: `small-size` is `dev` with its dependencies
# optimized.
profile := if variant == 'debug' { 'dev' } else if variant =~ '^(release|nightly)$' { 'release' } else { error('the variant is not debug, release or nightly: ' + variant) }
profile-flag := '--profile ' + profile
# Cargo names the folder of each profile after it, except that of `dev`.
bin-src := cargo-target-dir / (if profile == 'dev' { 'debug' } else { profile }) / name
# The server of the library, without any interface, which the app finds beside it under its name.
server-src := bin-src + '-server'
base-dir := absolute_path(clean(rootdir / prefix))
share-dst := base-dir / 'share'
bin-dst := base-dir / 'bin' / bin-name
server-dst := bin-dst + '-server'
desktop-dst := share-dst / 'applications' / desktop-app-id + '.desktop'
# The launcher of the server, with its icon in the tray. Flatpak exports it too: its name starts
# with the id of the app.
server-desktop-dst := share-dst / 'applications' / desktop-app-id + '.Server.desktop'
metainfo-dst := share-dst / 'metainfo' / desktop-app-id + '.metainfo.xml'
icon-dst := share-dst / 'icons/hicolor/scalable/apps' / desktop-app-id + '.svg'
# Tells the system which app opens each type of file, for "Open With": Flatpak does it itself when
# it installs the app.
refresh-mime := if prefix == '/app' { '' } else { 'update-desktop-database ' + share-dst / 'applications' + ' || true' }
license-dst := share-dst / 'licenses' / desktop-app-id / 'LICENSE'
# The launchers and the metainfo of the nightly are those of the release, renamed.
linux-rename := if variant == 'nightly' { 'sed -f assets/linux/nightly.sed' } else { 'cat' }
# Where MSYS2 is installed, whose shell builds FFmpeg for Windows.
msys2 := env('MSYS2_ROOT', 'C:\msys64')
# The processor of the installer of Windows, as Rust names it: x86_64, or aarch64, which only the CI
# builds, from x86_64.
windows-arch := 'x86_64'
# On Windows, where cargo finds FFmpeg: that of `just windows-ffmpeg`, unless given.
[windows]
export FFMPEG_DIR := env('FFMPEG_DIR', justfile_directory() / 'packaging' / 'windows' / 'ffmpeg' / windows-arch)
# Where Windows finds its DLLs, to run Visora, and last the `sh` of MSYS2, for the recipes of Android.
[windows]
export PATH := FFMPEG_DIR + '/bin;' + env('PATH') + ';' + msys2 + '\usr\bin'
# Git Bash sets it, PowerShell does not, and cargo-ndk then writes the paths of the compiler with `/`
# or `\`: cargo would take them for two compilers, and build again after a change of shell.
[windows]
export MSYSTEM := 'UCRT64'
# After a command that may fail, without showing its error.
or-nothing := if os() == 'windows' { '2>$null; exit 0' } else { '2>/dev/null || true' }
# Where Android Studio installs it.
android-sdk := env('ANDROID_HOME', if os() == 'windows' { env('LOCALAPPDATA') / 'Android' / 'Sdk' } else { home_directory() / 'Android' / 'Sdk' })
# Also in `ndkVersion` of packaging/android/*/build.gradle.kts.
android-ndk := env('ANDROID_NDK_HOME', android-sdk / 'ndk' / '30.0.16248370')
# Space-separated: arm64-v8a, armeabi-v7a, x86_64.
android-abi := 'arm64-v8a'
# The `minSdk` of packaging/android/*/build.gradle.kts.
android-min-api := '29'
# The build type of packaging/android/app/build.gradle.kts.
android-build-type := capitalize(variant)
android-app-id := appid + if variant == 'debug' { '.Debug' } else if variant == 'nightly' { '.Nightly' } else { '' }
android-app-log-tags := '-s visora android-activity RustStdoutStderr'
# The `versionCode` of the APK, AAMMNN: 26.12 is 261200, 26.12.1 is 261201, so that each release,
# the next month's included, is greater than the one before (at most 99 within a month).
android-release-version-code := if version =~ '^\d{2}\.\d{2}(\.\d{1,2})?$' { replace(replace_regex(replace_regex(version, '^(\d+\.\d+)$', '${1}.0'), '\.(\d)$', '.0${1}'), '.', '') } else { error('the version is not AA.MM or AA.MM.N: ' + version) }
# A nightly is not a release: its own app, whose code is the time of its commit, in minutes, which
# grows with each commit of main. Read by the recipe: the Flatpak, without git, evaluates the variables.
# Also given to the app (`VISORA_BUILD`), which compares it with that of update.json to update itself.
android-version-code := if variant == 'nightly' { '"$(($(git show -s --format=%ct HEAD) / 60))"' } else { android-release-version-code }
# Given to cargo only to build for another processor: with it, it has a folder of its own.
windows-target := if windows-arch == 'x86_64' { '' } else { windows-arch + '-pc-windows-msvc' }
windows-bin := if windows-target == '' { bin-src } else { cargo-target-dir / windows-target / file_name(parent_directory(bin-src)) / name }
# The same number for the app on Windows, read by PowerShell.
windows-build := if variant == 'nightly' { '[math]::Floor((git show -s --format=%ct HEAD) / 60)' } else { android-release-version-code }
android-version-name := if variant == 'nightly' { version + '-nightly-' + commit } else { version }
android-app-apk := 'packaging/android/app/build/outputs/apk' / lowercase(android-build-type) / 'app-' + lowercase(android-build-type) + '.apk'
# The port of the server of `just fake-update`, also in `FAKE_MANIFEST` of crates/ui/src/update.rs.
fake-update-port := '8899'

default: build

pull: fix test

[env('VISORA_COMMIT', commit)]
[env('VISORA_VARIANT', variant)]
[env('VISORA_VERSION', version)]
build *args:
    cargo build {{ profile-flag }} {{ args }}

# Stops first the server, which would go on serving with the old program. None may run: its error is
# left out.
run *args: build
    {{ server-src }} stop {{ or-nothing }}
    {{ bin-src }} {{ args }}

# Shares the library without the app, with the same profile if given (`--profile b`).
run-server *args: (build '--package server')
    {{ server-src }} {{ args }}

install:
    install -Dm0755 {{ bin-src }} {{ bin-dst }}
    install -Dm0755 {{ server-src }} {{ server-dst }}
    {{ linux-rename }} assets/linux/{{ appid }}.desktop | install -Dm0644 /dev/stdin {{ desktop-dst }}
    {{ linux-rename }} assets/linux/{{ appid }}.Server.desktop | install -Dm0644 /dev/stdin {{ server-desktop-dst }}
    {{ linux-rename }} assets/linux/{{ appid }}.metainfo.xml | install -Dm0644 /dev/stdin {{ metainfo-dst }}
    install -Dm0644 assets/linux/{{ desktop-app-id }}.svg {{ icon-dst }}
    install -Dm0644 LICENSE {{ license-dst }}
    {{ refresh-mime }}

uninstall:
    rm -f {{ bin-dst }}
    rm -f {{ server-dst }}
    rm -f {{ desktop-dst }}
    rm -f {{ server-desktop-dst }}
    rm -f {{ metainfo-dst }}
    rm -f {{ icon-dst }}
    rm -f {{ license-dst }}
    {{ refresh-mime }}

# As `build`, for none of them to compile again what another did.
[env('VISORA_COMMIT', commit)]
[env('VISORA_VARIANT', variant)]
[env('VISORA_VERSION', version)]
test *args:
    cargo test --workspace {{ profile-flag }} {{ args }}

# Lint the whole workspace, as the CI does.
[env('VISORA_COMMIT', commit)]
[env('VISORA_VARIANT', variant)]
[env('VISORA_VERSION', version)]
clippy *args:
    cargo clippy --workspace --all-targets {{ profile-flag }} {{ args }} -- -D warnings

[env('VISORA_COMMIT', commit)]
[env('VISORA_VARIANT', variant)]
[env('VISORA_VERSION', version)]
fix: fmt fmt-just
    cargo clippy {{ profile-flag }} --workspace --all-targets --fix --allow-dirty --allow-staged

fmt:
    cargo fmt --all

fmt-just:
    just --fmt --unstable

android-triple(abi) := if abi == 'arm64-v8a' { 'aarch64-linux-android' } else if abi == 'armeabi-v7a' { 'armv7-linux-androideabi' } else if abi == 'x86_64' { 'x86_64-linux-android' } else { error('unsupported android abi: ' + abi) }
# The NDK's clang names 32-bit ARM differently from Rust.
android-clang-triple(abi) := if abi == 'armeabi-v7a' { 'armv7a-linux-androideabi' } else { android-triple(abi) }
android-ffmpeg-dir(abi) := justfile_directory() / 'packaging' / 'android' / 'ffmpeg' / abi
# The NDK 30 refuses the target without an API level that cargo-ndk gives to bindgen, which reads `\`
# as an escape.
android-bindgen-args(abi) := '--target=' + android-clang-triple(abi) + android-min-api + ' --sysroot=' + replace(android-ndk, '\', '/') / 'toolchains' / 'llvm' / 'prebuilt' / (if os() == 'windows' { 'windows-x86_64' } else { 'linux-x86_64' }) / 'sysroot'
# What a build of the engine needs: FFmpeg's folder and bindgen's target, for one processor.
android-engine-env(abi) := 'env ' + quote('BINDGEN_EXTRA_CLANG_ARGS_' + android-triple(abi) + '=' + android-bindgen-args(abi)) + ' FFMPEG_DIR=' + quote(android-ffmpeg-dir(abi))

# Build, install and start the Android app, then follow its logs.
[script('sh', '-eux')]
android-app: android-app-install
    since="$(adb shell "date '+%m-%d %H:%M:%S.000'")" && adb shell am start -S -n {{ android-app-id }}/{{ appid }}.MainActivity && adb logcat -T "$since" {{ android-app-log-tags }}

# Follow the logs of the Android app from now, without building or starting it.
[script('sh', '-eux')]
android-logs:
    adb logcat -T "$(adb shell "date '+%m-%d %H:%M:%S.000'")" {{ android-app-log-tags }}

# Build the Android APK, for every processor of `android-abi`.
[env('ANDROID_HOME', android-sdk)]
[script('sh', '-eux')]
android-app-build: _android-app-clean *(_android-app-lib *split(android-abi))
    cd packaging/android && ./gradlew :app:assemble{{ android-build-type }} -PversionName={{ android-version-name }} -PversionCode={{ android-version-code }}

# Gradle would package the libraries of processors no longer built.
[script('sh', '-eux')]
_android-app-clean:
    rm -rf packaging/android/app/src/main/jniLibs

# One processor at a time: FFmpeg is not the same for each.
[env('ANDROID_HOME', android-sdk)]
[env('ANDROID_NDK_HOME', android-ndk)]
[env('VISORA_COMMIT', commit)]
[env('VISORA_VARIANT', variant)]
[env('VISORA_VERSION', version)]
[script('sh', '-eux')]
_android-app-lib abi: (_android-ffmpeg abi)
    VISORA_BUILD={{ android-version-code }} {{ android-engine-env(abi) }} cargo ndk -t {{ abi }} -P {{ android-min-api }} -o packaging/android/app/src/main/jniLibs rustc -p mobile --lib --crate-type cdylib {{ profile-flag }} --features '{{ features }}'

# Build the Android app and install it on the phone connected to adb.
# Pushed compressed, then installed on the phone: `adb install` and Gradle stream the APK as it is,
# three times slower over Wi-Fi. MSYS2 would take the paths of the phone for its own.
[env('MSYS2_ARG_CONV_EXCL', '*')]
[script('sh', '-eux')]
android-app-install: android-app-build
    adb push -z zstd {{ android-app-apk }} /data/local/tmp/visora.apk
    adb shell 'pm install -r -t /data/local/tmp/visora.apk; status=$?; rm -f /data/local/tmp/visora.apk; exit $status'

# Build FFmpeg and dav1d for every processor of `android-abi`, once.
android-ffmpeg: *(_android-ffmpeg *split(android-abi))

[env('ANDROID_NDK_HOME', android-ndk)]
[unix]
_android-ffmpeg abi:
    packaging/android/ffmpeg/build.sh {{ abi }} {{ android-min-api }}

# In the shell of MSYS2, like `windows-ffmpeg`.
[env('ANDROID_NDK_HOME', android-ndk)]
[env('CHERE_INVOKING', '1')]
[env('MSYSTEM', 'UCRT64')]
[windows]
_android-ffmpeg abi:
    & '{{ msys2 }}\usr\bin\bash.exe' -l packaging/android/ffmpeg/build.sh {{ abi }} {{ android-min-api }}; exit $LASTEXITCODE

# Print the key of the CI cache of FFmpeg for one processor: it changes with the NDK, the API and the script.
android-ffmpeg-cache-key abi:
    @echo android-ffmpeg-{{ abi }}-{{ file_name(android-ndk) }}-api{{ android-min-api }}-{{ sha256_file('packaging/android/ffmpeg/build.sh') }}

# Run the unit tests of the engine on the phone connected to adb.
[env('ANDROID_HOME', android-sdk)]
[env('ANDROID_NDK_HOME', android-ndk)]
[script('sh', '-eux')]
android-test abi=trim(`adb shell getprop ro.product.cpu.abi`): (_android-ffmpeg abi)
    {{ android-engine-env(abi) }} cargo ndk -t {{ abi }} -P {{ android-min-api }} test -p engine --lib {{ profile-flag }}

# Lint the code built for Android, for every processor of `android-abi`.
android-clippy: *(_android-clippy *split(android-abi))

[env('ANDROID_HOME', android-sdk)]
[env('ANDROID_NDK_HOME', android-ndk)]
[env('VISORA_COMMIT', commit)]
[env('VISORA_VARIANT', variant)]
[env('VISORA_VERSION', version)]
[script('sh', '-eux')]
_android-clippy abi: (_android-ffmpeg abi)
    VISORA_BUILD={{ android-version-code }} {{ android-engine-env(abi) }} cargo ndk -t {{ abi }} -P {{ android-min-api }} clippy -p engine -p common -p ui -p mobile --all-targets {{ profile-flag }} -- -D warnings

# Build FFmpeg and its libraries for Windows, once, in the shell of MSYS2.
[env('CHERE_INVOKING', '1')]
[env('MSYSTEM', 'UCRT64')]
[windows]
windows-ffmpeg:
    & '{{ msys2 }}\usr\bin\bash.exe' -l packaging/windows/ffmpeg/build.sh {{ windows-arch }}; exit $LASTEXITCODE

# Build the installer of Visora for Windows, for `variant=release` or `variant=nightly`, and the
# processor of `windows-arch`, into packaging/windows/output. The app knows its build from it, to
# update itself.
[env('VISORA_COMMIT', commit)]
[env('VISORA_VARIANT', variant)]
[env('VISORA_VERSION', version)]
[windows]
windows-installer: windows-ffmpeg
    $env:VISORA_BUILD = {{ windows-build }}; cargo build {{ profile-flag }} -p desktop -p server {{ if windows-target == '' { '' } else { '--target ' + windows-target } }} {{ if features == '' { '' } else { '--features desktop/' + features } }}; exit $LASTEXITCODE
    powershell.exe -NoLogo -NoProfile -ExecutionPolicy Bypass -File packaging/windows/build.ps1 -Variant {{ variant }} -Arch {{ windows-arch }} -Version {{ android-version-name }} -App {{ windows-bin }} -Server {{ windows-bin }}-server -FfmpegDir '{{ FFMPEG_DIR }}'; exit $LASTEXITCODE

# Print the key of the CI cache of FFmpeg for Windows: it changes with the script.
windows-ffmpeg-cache-key:
    @echo windows-ffmpeg-{{ windows-arch }}-{{ sha256_file('packaging/windows/ffmpeg/build.sh') }}

# Serve a fake update to the app built with the feature of the same name (`just features=fake-update
# android-app`), to try its popup and its download, until stopped. Its notes are the section of
# `version` in CHANGELOG.md, its file the APK last built, even after the server started, which
# installs over itself. It is sent at `--rate` bytes per second (`--rate 500K`, `--rate 2M`), with its
# last byte changed with `--damaged`, which the app must refuse. `adb reverse` brings the server to
# the phone.
[arg('damaged', long, value='true')]
[arg('rate', long)]
fake-update version='Unreleased' rate='100M' damaged='false':
    #!/usr/bin/env bash
    set -euo pipefail
    if [[ ! -f {{ quote(android-app-apk) }} ]]; then
        echo "error: no APK, build it first: just features=fake-update android-app" >&2
        exit 1
    fi
    folder=debug/fake-update
    rm -rf "$folder"
    mkdir -p "$folder"
    .github/release-notes.sh {{ quote(version) }} > "$folder/notes.md"
    # The APK has every processor of `android-abi`, the manifest a file for each. The server gives
    # their size and digest from the APK when asked: they are only here to write it.
    for abi in {{ android-abi }}; do ln -s "$PWD"/{{ quote(android-app-apk) }} "$folder/visora-$abi.apk"; done
    GITHUB_REPOSITORY=VisoraLab/Visora .github/update-manifest.sh fake 99.99 999999 "$folder/notes.md" "$folder" > /dev/null
    rm "$folder"/*.apk
    jq --arg server "http://127.0.0.1:{{ fake-update-port }}/" '.assets[].url |= $server + (split("/") | last)' "$folder/update.json" > "$folder/update.json.new"
    mv "$folder/update.json.new" "$folder/update.json"
    adb reverse tcp:{{ fake-update-port }} tcp:{{ fake-update-port }}
    cargo run -p updates --example serve -- "$folder" {{ quote(android-app-apk) }} {{ fake-update-port }} {{ quote(rate) }} {{ if damaged == 'true' { '--damaged' } else { '' } }}

# The same for Windows: serve a fake update to the app installed from the installer built with the
# feature (`just variant=nightly features=fake-update windows-installer`, with the same variant here).
# Its file is that installer.
[arg('damaged', long, value='true')]
[arg('rate', long)]
[extension('.ps1')]
[script('powershell.exe', '-NoLogo', '-NoProfile', '-ExecutionPolicy', 'Bypass', '-File')]
[windows]
windows-fake-update rate='5M' damaged='false':
    $ErrorActionPreference = 'Stop'
    $installer = 'packaging/windows/output/visora-{{ if variant == 'nightly' { 'nightly' } else { version } }}-x86_64-setup.exe'
    if (-not (Test-Path $installer)) { throw "no installer, build it first: just variant={{ variant }} features=fake-update windows-installer" }
    $folder = 'debug/fake-update'
    New-Item -ItemType Directory -Force $folder | Out-Null
    # The server gives the size and the digest of the installer when asked.
    $manifest = @{
        version = '99.99'
        build = 999999
        notes = @(@{ section = 'Added'; items = @('Try the update of Visora on Windows.', 'Read what changed before it is downloaded.') })
        assets = @(@{ platform = 'windows'; arch = 'x86_64'; url = 'http://127.0.0.1:{{ fake-update-port }}/visora-setup.exe'; size = 0; sha256 = '0' * 64 })
    }
    # Without the mark that PowerShell 5 writes first, which is not JSON.
    [IO.File]::WriteAllText("$PWD/$folder/update.json", ($manifest | ConvertTo-Json -Depth 5))
    cargo run -p updates --example serve -- $folder $installer {{ fake-update-port }} {{ rate }} {{ if damaged == 'true' { '--damaged' } else { '' } }}
    exit $LASTEXITCODE

# Build the Flatpak and install it for the current user: the nightly with `variant=nightly`, else the release.
flatpak:
    packaging/flatpak/build.sh {{ if variant == 'nightly' { 'nightly' } else { 'release' } }}

# Shrink a screenshot to 1920x1080 at most and compress it without loss, as a PNG, into `output`, or in place without it.
compress_screenshot input output='':
    magick {{ quote(input) }} -resize '1920x1080>' {{ quote(if output == '' { input } else { output }) }}
    oxipng -o max --strip safe --alpha {{ quote(if output == '' { input } else { output }) }}

# Validate the metainfo of the variant: the nightly's is written from the release's.
metainfo-check:
    dir="$(mktemp -d)" && trap 'rm -rf "$dir"' EXIT && {{ linux-rename }} assets/linux/{{ appid }}.metainfo.xml > "$dir/{{ desktop-app-id }}.metainfo.xml" && appstreamcli validate --pedantic --explain --strict "$dir/{{ desktop-app-id }}.metainfo.xml"
