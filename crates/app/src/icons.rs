//! Icons, as 24x24 SVG shapes. Only their opacity counts: GPUI colours them.

macro_rules! icon {
    ($shape:literal) => {
        concat!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="black" stroke-width="2" stroke-linecap="round" stroke-linejoin="round">"#,
            $shape,
            "</svg>"
        )
        .as_bytes()
    };
}

pub const PLAY: &[u8] = icon!(r#"<path d="M7 4v16l13-8z" fill="black"/>"#);
pub const PAUSE: &[u8] = icon!(
    r#"<rect x="6" y="5" width="3" height="14" fill="black"/><rect x="15" y="5" width="3" height="14" fill="black"/>"#
);
pub const VOLUME: &[u8] = icon!(
    r#"<path d="M4 9v6h4l5 4V5L8 9z" fill="black"/><path d="M16.5 8.5a5 5 0 0 1 0 7M19 6a8.5 8.5 0 0 1 0 12"/>"#
);
pub const MUTED: &[u8] =
    icon!(r#"<path d="M4 9v6h4l5 4V5L8 9z" fill="black"/><path d="M17 9.5l5 5M22 9.5l-5 5"/>"#);
pub const OPEN: &[u8] = icon!(r#"<path d="M3 19V5h6l2 3h10v11z"/>"#);
pub const FULLSCREEN: &[u8] = icon!(r#"<path d="M4 9V4h5M15 4h5v5M20 15v5h-5M9 20H4v-5"/>"#);
pub const WINDOWED: &[u8] = icon!(r#"<path d="M9 4v5H4M20 9h-5V4M15 20v-5h5M4 15h5v5"/>"#);
pub const MINIMIZE: &[u8] = icon!(r#"<path d="M6 17h12"/>"#);
pub const MAXIMIZE: &[u8] = icon!(r#"<path d="M6 6h12v12H6z"/>"#);
pub const CLOSE: &[u8] = icon!(r#"<path d="M6 6l12 12M18 6L6 18"/>"#);
