//! The media player. Takes the file or the folder to open as an optional
//! argument.

// No console window behind the player on Windows.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    visora::run();
}
