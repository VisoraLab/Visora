<div align="center">
  <img src="assets/linux/io.github.VisoraLab.Visora.svg" width="96" alt="">
  <h1>Visora</h1>
  <p>A media player written in Rust. Like VLC, it decodes with FFmpeg; its interface is built with <a href="https://github.com/zed-industries/zed">GPUI</a>, the framework of Zed.</p>
</div>

![Visora playing a video](assets/screenshots/player.png)

## Install

Visora aims to run on Linux, Windows, macOS and Android. For now, it is only packaged as a Flatpak, for x86_64 and aarch64 Linux:

```sh
flatpak install --user https://visoralab.github.io/Visora-Flatpak/visora.flatpakref
```

Updates then come through `flatpak update`. Each [release](https://github.com/VisoraLab/Visora/releases) also has a `.flatpak` bundle per architecture, which adds the same repository once installed.

## Features

- **Playback**: hardware decoding with VAAPI, falling back to the CPU; frames stay on the GPU until they are drawn. Speed changes without pitch shift, and playback in reverse.
- **Subtitles**: embedded tracks and external files, any text encoding. Search and download from [OpenSubtitles](https://www.opensubtitles.com), with an optional account. Delay, size and style.
- **Audio**: track choice, delay, stereo modes, a 10-band equalizer with presets, night mode, volume up to 200 %.
- **Picture**: rotation, zoom, aspect ratio, cropping, brightness, contrast, saturation and hue.
- **Library**: browse your video folders with thumbnails, as a grid or a list. Resume where you stopped.
- **Queue**: the next episodes of a series are queued on their own. Bookmarks and chapters.
- **Picture-in-picture**, sleep timer, audio visualizer, playback statistics.

Default tracks follow your system languages: the original audio, with subtitles in your language when you don't speak it.

## Build from source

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

## Reporting a problem

Open an [issue](https://github.com/VisoraLab/Visora/issues/new/choose). For playback problems, the output of this command helps a lot:

```sh
RUST_LOG=info flatpak run io.github.VisoraLab.Visora path/to/video.mkv
```

## Credits

- [I Redesigned VLC After 25 Years](https://www.youtube.com/watch?v=ERFeOgqk324), by [Juxtopposed](https://www.youtube.com/@juxtopposed): the design, the icons and the UX of Visora come from this redesign. Visora is close to a clone of it, with some adaptations.
- [Sonora](https://github.com/sonorahq/sonora), a music client also built with GPUI, for the way the project is developed.

## License

[GPL-3.0-or-later](LICENSE)
