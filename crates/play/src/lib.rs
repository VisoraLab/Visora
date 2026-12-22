//! The dev player on Android, which loads `libplay.so` and calls its
//! `android_main` instead of running a program. On the desktop, everything is
//! in the `play` binary.

#[cfg(target_os = "android")]
mod android;
