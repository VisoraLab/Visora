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
