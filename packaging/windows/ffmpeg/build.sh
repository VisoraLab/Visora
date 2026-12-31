#!/bin/bash
# Builds zlib, dav1d and FFmpeg for Windows (x86_64, MSVC) into ffmpeg/x86_64/: the FFMPEG_DIR of
# the engine. Same versions and options as the Flatpak (packaging/flatpak), only to decode, without
# devices. FFmpeg is DLLs (bin/), which hold zlib and dav1d. Does nothing if they are already built.
# Run by `just windows-ffmpeg`, in the UCRT64 shell of MSYS2. Needs the C++ Build Tools of Visual
# Studio, and the packages of MSYS2 in `PACKAGES`.
set -euo pipefail

HERE="$(dirname "$(readlink -f "$0")")"
PREFIX="$HERE/x86_64"
WORK="$HERE/build/x86_64"
SOURCES="$HERE/sources"
PACKAGES="make diffutils mingw-w64-ucrt-x86_64-meson mingw-w64-ucrt-x86_64-ninja mingw-w64-ucrt-x86_64-nasm mingw-w64-ucrt-x86_64-pkgconf"

# Keep in step with packaging/flatpak/io.github.VisoraLab.Visora.yaml.
DAV1D_VERSION=1.5.5
DAV1D_SHA256=ca96b1d0ba3f01f55de7231d775892b64994ba061aaeeaaa4f662a390b3abf9e
FFMPEG_VERSION=9.1
FFMPEG_SHA256=1a4d394ae63d190a526cd052eb4415c156b5c5e2df37efab41a7de0b8fde2433
# Which Windows does not have, for compressed subtitles in Matroska and covers in PNG.
ZLIB_VERSION=1.4
ZLIB_SHA256=4f11c512053d7bab8d9e9b89bde3575add3e4c50a383b42ef6cb837035fc5a7c

# Written last.
if [[ -f "$PREFIX/lib/avcodec.lib" ]]; then
  echo "==> FFmpeg is already built in $PREFIX"
  exit 0
fi

if [[ "${MSYSTEM:-}" != UCRT64 ]]; then
  echo "cannot build outside of the UCRT64 shell of MSYS2: run just windows-ffmpeg" >&2
  exit 1
fi
for tool in make cmp meson ninja nasm pkg-config; do
  if ! command -v "$tool" >/dev/null; then
    echo "cannot build without $tool, in the UCRT64 shell of MSYS2: pacman -S --needed $PACKAGES" >&2
    exit 1
  fi
done

# Takes the environment of the compiler from `vcvars64.bat`. Its folders come first in PATH: MSYS2
# has a `link` too, which is not a linker.
use_msvc() {
  local vswhere studio script name value
  vswhere="$(cygpath -u "$(printenv 'ProgramFiles(x86)' || echo 'C:\Program Files (x86)')")/Microsoft Visual Studio/Installer/vswhere.exe"
  if [[ -x "$vswhere" ]]; then
    studio="$("$vswhere" -latest -products '*' -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 -property installationPath | tr -d '\r')"
  fi
  if [[ -z "${studio:-}" ]]; then
    echo "cannot find the C++ Build Tools of Visual Studio" >&2
    exit 1
  fi
  script="$WORK/environment.bat"
  mkdir -p "$WORK"
  printf '@chcp 65001 >nul\r\n@call "%s\\VC\\Auxiliary\\Build\\vcvars64.bat" >nul || exit /b 1\r\n@set\r\n' "$studio" > "$script"
  while IFS='=' read -r name value; do
    case "${name^^}" in
      PATH) PATH="$(cygpath -u -p "$value")" ;;
      INCLUDE | LIB | LIBPATH | VSCMD_ARG_TGT_ARCH | VCINSTALLDIR | VCTOOLSINSTALLDIR | WINDOWSSDKDIR | WINDOWSSDKVERSION)
        export "${name^^}=$value" ;;
    esac
  done < <(cmd.exe //d //c "$(cygpath -w "$script")" | tr -d '\r')
  export PATH
  if ! command -v cl >/dev/null; then
    echo "cannot find cl.exe with the environment of $studio" >&2
    exit 1
  fi
}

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

# Extracts the archive of `name`-`version` into build/x86_64/, from scratch.
unpack() {
  local name="$1" version="$2"
  rm -rf "$WORK/$name-$version"
  mkdir -p "$WORK"
  tar -xJf "$SOURCES/$name-$version.tar.xz" -C "$WORK"
}

use_msvc
# Only the libraries built here: none of MSYS2's.
export PKG_CONFIG_LIBDIR="$PREFIX/lib/pkgconfig"
unset PKG_CONFIG_PATH
# The compiler and the linker want the paths of Windows, with `/`.
WINDOWS_PREFIX="$(cygpath -m "$PREFIX")"

fetch "https://github.com/madler/zlib/releases/download/v$ZLIB_VERSION/zlib-$ZLIB_VERSION.tar.xz" "$ZLIB_SHA256"
fetch "https://download.videolan.org/videolan/dav1d/$DAV1D_VERSION/dav1d-$DAV1D_VERSION.tar.xz" "$DAV1D_SHA256"
fetch "https://ffmpeg.org/releases/ffmpeg-$FFMPEG_VERSION.tar.xz" "$FFMPEG_SHA256"
rm -rf "$PREFIX"
mkdir -p "$PREFIX/include" "$PREFIX/lib"

echo "==> zlib $ZLIB_VERSION"
unpack zlib "$ZLIB_VERSION"
cd "$WORK/zlib-$ZLIB_VERSION"
nmake -nologo -f win32/Makefile.msc zlib.lib
cp zlib.h zconf.h "$PREFIX/include/"
cp zlib.lib "$PREFIX/lib/"

echo "==> dav1d $DAV1D_VERSION"
unpack dav1d "$DAV1D_VERSION"
CC=cl CXX=cl meson setup "$WORK/dav1d" "$WORK/dav1d-$DAV1D_VERSION" \
  --prefix "$WINDOWS_PREFIX" --libdir lib --buildtype release --default-library static \
  -Db_vscrt=md -Denable_tools=false -Denable_tests=false
ninja -C "$WORK/dav1d" install
# The name that FFmpeg gives to MSVC's linker for `-ldav1d`.
mv "$PREFIX/lib/libdav1d.a" "$PREFIX/lib/dav1d.lib"

echo "==> FFmpeg $FFMPEG_VERSION"
unpack ffmpeg "$FFMPEG_VERSION"
# In its own folder: `configure` then only gives relative paths to the compiler. `-MD`: the C
# library as DLLs, as in zlib, dav1d and Rust.
cd "$WORK/ffmpeg-$FFMPEG_VERSION"
./configure \
  --prefix="$PREFIX" \
  --toolchain=msvc \
  --target-os=win64 \
  --arch=x86_64 \
  --extra-cflags="-MD -I$WINDOWS_PREFIX/include" \
  --extra-ldflags="-libpath:$WINDOWS_PREFIX/lib" \
  --pkg-config=pkg-config \
  --pkg-config-flags=--static \
  --enable-shared \
  --disable-static \
  --disable-doc \
  --disable-debug \
  --disable-programs \
  --disable-encoders \
  --disable-muxers \
  --disable-indevs \
  --disable-outdevs \
  --enable-zlib \
  --enable-libdav1d
make -j"$(nproc)"
make install
# FFmpeg puts the import libraries beside its DLLs: `ffmpeg-sys-next` looks for them in lib/.
for library in "$PREFIX"/bin/*.lib; do
  [[ "$library" == */avcodec.lib ]] || mv "$library" "$PREFIX/lib/"
done
mv "$PREFIX/bin/avcodec.lib" "$PREFIX/lib/"
cd "$HERE"
rm -rf "$WORK"
echo "==> FFmpeg is built in $PREFIX"
