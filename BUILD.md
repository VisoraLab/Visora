# Build from source

You need Rust, [just](https://github.com/casey/just), clang and the FFmpeg development files (9.x). On Fedora:

```sh
sudo dnf install ffmpeg-free-devel clang pkg-config fontconfig-devel libxkbcommon-x11-devel
```

`ffmpeg-free` cannot decode H.264 or HEVC: install `ffmpeg-devel` from RPM Fusion to play everything.

```sh
just run path/to/video.mkv       # debug build
just debug=0 build               # release build
just debug=0 install             # into ~/.local
```

Searching subtitles online needs an [OpenSubtitles API key](https://www.opensubtitles.com/consumers), read from `VISORA_OPENSUBTITLES_KEY` at build time or at launch.

To build the Flatpak locally: `just flatpak`.

## Windows

In PowerShell, install Rust, just, LLVM (for clang), MSYS2 and the C++ Build Tools of Visual Studio:

```powershell
winget install --exact --id Rustlang.Rustup
winget install --exact --id Casey.Just
winget install --exact --id LLVM.LLVM
winget install --exact --id MSYS2.MSYS2
winget install --exact --id Microsoft.VisualStudio.2022.BuildTools --override "--passive --wait --add Microsoft.VisualStudio.Workload.VCTools --includeRecommended"
```

Then what FFmpeg needs to build, in MSYS2:

```powershell
C:\msys64\usr\bin\pacman.exe -S --needed make diffutils mingw-w64-ucrt-x86_64-meson mingw-w64-ucrt-x86_64-ninja mingw-w64-ucrt-x86_64-nasm mingw-w64-ucrt-x86_64-pkgconf
```

In a new terminal, at the root of the repository, build FFmpeg (once), then build and run Visora:

```powershell
just windows-ffmpeg
just run path\to\video.mkv
```

`just` tells Cargo and Windows where FFmpeg is. To call `cargo` directly, set `FFMPEG_DIR` to `packaging\windows\ffmpeg\x86_64` (its full path) and add its `bin` to `PATH`.

To build the installer, into `packaging\windows\output`, install [Inno Setup](https://jrsoftware.org/isinfo.php), then run the recipe for the release, or for the nightly with `variant=nightly`:

```powershell
winget install --exact --id JRSoftware.InnoSetup
just variant=release windows-installer
```
