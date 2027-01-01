//! What the desktop and the phone show alike, in GPUI: the controls, the menus,
//! the tracks and the subtitles found online, the cards of the library, the
//! popups of the shared library and of the updates, and the commands that the
//! shell of each carries out.

pub mod app_info;
pub mod command;
pub mod controls;
pub mod dialog;
pub mod equalizer;
pub mod fonts;
pub mod framing;
pub mod icons;
pub mod layout;
pub mod library;
pub mod media_session;
pub mod menu;
pub mod motion;
pub mod names;
pub mod online_subtitles;
pub mod options;
pub mod page;
#[cfg(target_os = "android")]
pub mod phone;
pub mod popup;
pub mod popup_window;
pub mod qr_code;
pub mod scrollbar;
pub mod sharing;
pub mod sleep_timer;
pub mod speed;
pub mod statistics;
pub mod store;
pub mod subtitles;
#[cfg(any(target_os = "linux", target_os = "android", windows))]
pub mod surface;
pub mod tab;
pub mod text_field;
pub mod tooltip;
pub mod track_sources;
pub mod tracks;
pub mod translation;
pub mod update;
