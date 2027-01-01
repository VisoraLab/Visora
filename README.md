<div align="center">
  <img src="assets/linux/io.github.VisoraLab.Visora.svg" width="96" alt="">
  <h1>Visora</h1>
  <p>A media player written in Rust. Like VLC, it decodes with FFmpeg; its interface is built with <a href="https://github.com/zed-industries/zed">GPUI</a>, the framework of Zed.</p>
</div>

![Visora playing a video](assets/screenshots/player.png)

## Install

Visora runs on Linux, Windows and Android, and aims to run on macOS. On Windows, run `visora-…-x86_64-setup.exe`, or `visora-…-aarch64-setup.exe` on an ARM processor, from the [latest release](https://github.com/VisoraLab/Visora/releases/latest), or [build it from source](BUILD.md#windows). On Linux, it is packaged as a Flatpak, for x86_64 and aarch64:

```sh
flatpak install --user https://visoralab.github.io/Visora-Flatpak/visora.flatpakref
```

Updates then come through `flatpak update`. Each [release](https://github.com/VisoraLab/Visora/releases) also has a `.flatpak` bundle per architecture, which adds the same repository once installed.

### Nightly

The nightly is built from the latest changes, and may break. It installs beside the stable app, as a second app with a yellow icon and its own files:

```sh
flatpak install --user https://visoralab.github.io/Visora-Flatpak/visora-nightly.flatpakref
```

It updates through `flatpak update` too. Its bundles and Android APKs are in the [nightly prerelease](https://github.com/VisoraLab/Visora/releases/tag/nightly).

To build it yourself, see [BUILD.md](BUILD.md).

## Features

- **Playback**: hardware decoding with VAAPI on Linux, where frames stay on the GPU until they are drawn, and with D3D11VA on Windows, falling back to the CPU. Speed changes without pitch shift, and playback in reverse.
- **Subtitles**: embedded tracks and external files, any text encoding. Search and download from [OpenSubtitles](https://www.opensubtitles.com), with an optional account. Delay, size and style.
- **Audio**: track choice, delay, stereo modes, a 10-band equalizer with presets, night mode, volume up to 200 %.
- **Picture**: rotation, zoom, aspect ratio, cropping, brightness, contrast, saturation and hue.
- **Library**: browse your video folders with thumbnails, as a grid or a list. Resume where you stopped.
- **Queue**: the next episodes of a series are queued on their own. Bookmarks and chapters.
- **Picture-in-picture**, sleep timer, audio visualizer, playback statistics.

Default tracks follow your system languages: the original audio, with subtitles in your language when you don't speak it.

## Community

Join the [Discord server](https://discord.gg/EaXGxeW4cr) to ask questions, share ideas or follow the development.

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
