#!/bin/bash
# Builds dav1d and FFmpeg for Android, as static libraries, into ffmpeg/<abi>/: the FFMPEG_DIR of
# the engine. Same versions and options as the Flatpak (packaging/flatpak), only to decode, plus
# MediaCodec, the decoders of the phone, and without devices (the camera of the phone, which
# would need libcamera2ndk). Does nothing if they are already built.
# Needs ANDROID_NDK_HOME, meson, ninja, pkg-config, curl, make and gcc (FFmpeg runs a program of its
# own while it builds), and nasm for x86_64. On Windows, run by `just` in the UCRT64 shell of MSYS2,
# with the packages in `PACKAGES`. Usage: build.sh <abi> <api>
set -euo pipefail

ABI="$1"
API="$2"
HERE="$(dirname "$(readlink -f "$0")")"
PREFIX="$HERE/$ABI"
WORK="$HERE/build/$ABI"
SOURCES="$HERE/sources"
PACKAGES="make diffutils mingw-w64-ucrt-x86_64-gcc mingw-w64-ucrt-x86_64-meson mingw-w64-ucrt-x86_64-ninja mingw-w64-ucrt-x86_64-nasm mingw-w64-ucrt-x86_64-pkgconf"

# Keep in step with packaging/flatpak/io.github.VisoraLab.Visora.yaml.
DAV1D_VERSION=1.5.5
DAV1D_SHA256=ca96b1d0ba3f01f55de7231d775892b64994ba061aaeeaaa4f662a390b3abf9e
FFMPEG_VERSION=9.1
FFMPEG_SHA256=1a4d394ae63d190a526cd052eb4415c156b5c5e2df37efab41a7de0b8fde2433

case "$ABI" in
  # TRIPLE: the target of the NDK's clang. ARCH: FFmpeg's architecture and meson's `cpu_family`.
  # CPU: meson's `cpu`. CPU_FLAGS: more options of FFmpeg's configure.
  arm64-v8a) TRIPLE=aarch64-linux-android ARCH=aarch64 CPU=aarch64 CPU_FLAGS=() ;;
  # 32-bit ARM. Android requires NEON there, which FFmpeg enables for armv7-a.
  armeabi-v7a) TRIPLE=armv7a-linux-androideabi ARCH=arm CPU=armv7 CPU_FLAGS=(--cpu=armv7-a) ;;
  # The emulator. The assembly of FFmpeg and dav1d is written for nasm on x86.
  x86_64) TRIPLE=x86_64-linux-android ARCH=x86_64 CPU=x86_64 CPU_FLAGS=() ;;
  *) echo "unsupported abi: $ABI" >&2; exit 1 ;;
esac

if [[ -f "$PREFIX/lib/libavcodec.a" ]]; then
  echo "==> FFmpeg is already built in $PREFIX"
  exit 0
fi

if [[ "$ARCH" == x86_64 ]] && ! command -v nasm >/dev/null; then
  echo "cannot build for $ABI without nasm" >&2
  exit 1
fi

TOOLCHAIN="$ANDROID_NDK_HOME/toolchains/llvm/prebuilt/linux-x86_64/bin"
CC="$TOOLCHAIN/$TRIPLE$API-clang"
CXX="$TOOLCHAIN/$TRIPLE$API-clang++"
# The compilers as meson wants them: on Windows, the `.cmd` of the NDK, since its other scripts are
# for a Unix shell.
MESON_PREFIX="$PREFIX"
MESON_DESTDIR=
MESON_CC="$CC"
MESON_CXX="$CXX"
if [[ -n "${MSYSTEM:-}" ]]; then
  for tool in make cmp gcc meson ninja nasm pkg-config; do
    if ! command -v "$tool" >/dev/null; then
      echo "cannot build without $tool, in the UCRT64 shell of MSYS2: pacman -S --needed $PACKAGES" >&2
      exit 1
    fi
  done
  TOOLCHAIN="$(cygpath -m "$ANDROID_NDK_HOME")/toolchains/llvm/prebuilt/windows-x86_64/bin"
  CC="$TOOLCHAIN/$TRIPLE$API-clang"
  CXX="$TOOLCHAIN/$TRIPLE$API-clang++"
  # For Android, meson refuses a prefix with a drive: it installs to `/`, moved by DESTDIR, which
  # MSYS2 must not take for its own root. pkg-config finds the real prefix from the `.pc`.
  MESON_PREFIX=/
  export MSYS2_ARG_CONV_EXCL=--prefix=
  MESON_DESTDIR="$(cygpath -m "$PREFIX")"
  MESON_CC="$CC.cmd"
  MESON_CXX="$CXX.cmd"
fi
# Only the libraries built here: none of the computer's.
export PKG_CONFIG_LIBDIR="$PREFIX/lib/pkgconfig"
unset PKG_CONFIG_PATH

# Downloads `url` into sources/, once, and checks it.
fetch() {
  local url="$1" sha256="$2" file
  file="$SOURCES/$(basename "$url")"
  mkdir -p "$SOURCES"
  if [[ ! -f "$file" ]]; then
    curl -fL --retry 3 -o "$file.part" "$url"
    mv "$file.part" "$file"
  fi
  echo "$sha256  $file" | sha256sum -c --quiet -
}

# Extracts the archive of `name`-`version` into build/<abi>/, from scratch.
unpack() {
  local name="$1" version="$2"
  rm -rf "$WORK/$name-$version"
  mkdir -p "$WORK"
  tar -xJf "$SOURCES/$name-$version.tar.xz" -C "$WORK"
}

fetch "https://download.videolan.org/videolan/dav1d/$DAV1D_VERSION/dav1d-$DAV1D_VERSION.tar.xz" "$DAV1D_SHA256"
fetch "https://ffmpeg.org/releases/ffmpeg-$FFMPEG_VERSION.tar.xz" "$FFMPEG_SHA256"
rm -rf "$PREFIX"

echo "==> dav1d $DAV1D_VERSION"
unpack dav1d "$DAV1D_VERSION"
cat > "$WORK/cross.ini" <<EOF
[binaries]
c = '$MESON_CC'
cpp = '$MESON_CXX'
ar = '$TOOLCHAIN/llvm-ar'
strip = '$TOOLCHAIN/llvm-strip'

[host_machine]
system = 'android'
cpu_family = '$ARCH'
cpu = '$CPU'
endian = 'little'
EOF
meson setup "$WORK/dav1d" "$WORK/dav1d-$DAV1D_VERSION" --cross-file "$WORK/cross.ini" \
  --prefix="$MESON_PREFIX" --libdir lib --buildtype release --default-library static \
  -Denable_tools=false -Denable_tests=false
DESTDIR="$MESON_DESTDIR" ninja -C "$WORK/dav1d" install

echo "==> FFmpeg $FFMPEG_VERSION"
unpack ffmpeg "$FFMPEG_VERSION"
# In its own folder: `configure` then only gives relative paths to the compiler, which `make` needs
# on Windows.
cd "$WORK/ffmpeg-$FFMPEG_VERSION"
./configure \
  --prefix="$PREFIX" \
  --target-os=android \
  --arch="$ARCH" \
  "${CPU_FLAGS[@]}" \
  --enable-cross-compile \
  --cc="$CC" \
  --cxx="$CXX" \
  --ar="$TOOLCHAIN/llvm-ar" \
  --nm="$TOOLCHAIN/llvm-nm" \
  --ranlib="$TOOLCHAIN/llvm-ranlib" \
  --strip="$TOOLCHAIN/llvm-strip" \
  --pkg-config=pkg-config \
  --pkg-config-flags=--static \
  --enable-pic \
  --enable-static \
  --disable-shared \
  --disable-doc \
  --disable-debug \
  --disable-programs \
  --disable-encoders \
  --disable-muxers \
  --disable-indevs \
  --disable-outdevs \
  --enable-libdav1d \
  --enable-jni \
  --enable-mediacodec
make -j"$(nproc)"
make install
# Windows does not remove the folder a shell is in.
cd "$HERE"
rm -rf "$WORK"
echo "==> FFmpeg is built in $PREFIX"
