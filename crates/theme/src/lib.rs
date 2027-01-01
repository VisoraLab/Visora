//! Colours of the dark theme of our design system.
//!
//! `0xRRGGBB`, or `0xRRGGBBAA` for what lets the video show through.

/// The play button, the volume and the current position.
pub const BRAND: u32 = 0xF26B1D;
/// The play button under the mouse.
pub const BRAND_STRONG: u32 = 0xFF8A3D;
/// Where the gradient of the volume starts, up to `BRAND`.
pub const ACCENT: u32 = 0xFFC24B;
/// The part of the timeline already played.
pub const BRAND_DIM: u32 = 0xF26B1D40;
/// Icons on top of `BRAND`.
pub const ON_BRAND: u32 = 0x17120E;
/// The library, and the empty part of the sliders.
pub const SURFACE_100: u32 = 0x121010;
/// Around the video, where the picture does not reach: black, for the edges of the
/// screen to disappear.
pub const VIDEO_BACKDROP: u32 = 0x000000;
/// The window around the video.
pub const SURFACE_200: u32 = 0x1E1A17;
/// What is over the video: `SURFACE_200`, slightly transparent.
pub const PANEL: u32 = 0x1E1A17D9;
/// Over the video, behind the controls of the phone: `SURFACE_100`, half
/// transparent.
pub const SCRIM: u32 = 0x12101099;
/// The same behind the buttons alone, whose icons need less of it to be seen than text.
pub const BUTTON_SCRIM: u32 = 0x12101059;
/// Beside a drawer on the phone, over what it leaves seen: barely darker.
pub const SHADE: u32 = 0x00000026;
/// What is under the mouse.
pub const SURFACE_300: u32 = 0x2A2420;
pub const INK: u32 = 0xF5EFE9;
/// Secondary text.
pub const MUTED: u32 = 0xA39A92;
/// Separators.
pub const BORDER: u32 = 0x3A332E;
/// The language of a subtitle found online.
pub const GREEN: u32 = 0x7BE07B;
/// Behind `GREEN`.
pub const GREEN_DIM: u32 = 0x7BE07B26;
/// What a key just changed, written over the video.
pub const NOTICE: u32 = 0xFFFFFF;
pub const SUBTITLE: u32 = 0xFFFFFF;
pub const SUBTITLE_OUTLINE: u32 = 0x000000;
/// What the colours offered for the subtitles are called.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SubtitleColor {
    White,
    LightGray,
    Yellow,
    Orange,
    Green,
    Cyan,
    DarkGray,
    Black,
}

/// Those offered for the subtitles.
pub const SUBTITLE_CHOICES: [(SubtitleColor, u32); 8] = [
    (SubtitleColor::White, SUBTITLE),
    (SubtitleColor::LightGray, 0xB8B8B8),
    (SubtitleColor::Yellow, 0xFFE14D),
    (SubtitleColor::Orange, ACCENT),
    (SubtitleColor::Green, GREEN),
    (SubtitleColor::Cyan, 0x6FE3F0),
    (SubtitleColor::DarkGray, 0x303030),
    (SubtitleColor::Black, SUBTITLE_OUTLINE),
];
/// Errors only.
pub const DANGER: u32 = 0xFF6B5B;

/// Radius of the corners of the large areas: the video, the library and the
/// lists.
#[cfg(feature = "gpui")]
pub const CORNER: gpui::Pixels = gpui::px(8.0);
