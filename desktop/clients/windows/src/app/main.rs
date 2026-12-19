//! Flick for Windows: the island at the top centre of the screen, Flick's
//! own cursor, the tray icon, Settings and first-run setup. Starts the bundled brain
//! on loopback and stops it on quit.

#![cfg_attr(windows, windows_subsystem = "windows")]

#[cfg(not(windows))]
fn main() {}

#[cfg(windows)]
mod answer;
#[cfg(windows)]
mod app;
#[cfg(windows)]
mod audio;
#[cfg(windows)]
mod capsule;
#[cfg(windows)]
mod comp;
#[cfg(windows)]
mod detect;
mod errors;
#[cfg(windows)]
mod field;
#[cfg(windows)]
mod gfx;
#[cfg(windows)]
mod halftone;
#[cfg(windows)]
mod island;
#[cfg(windows)]
mod link;
mod motion;
#[cfg(windows)]
mod models;
#[cfg(windows)]
mod onboard;
#[cfg(windows)]
mod pointer;
#[cfg(windows)]
mod prefs;
#[cfg(windows)]
mod bindings;
#[cfg(windows)]
mod settings;
#[cfg(windows)]
mod setup;
#[cfg(windows)]
mod speech;
#[cfg(windows)]
mod still;
#[cfg(windows)]
mod style;
#[cfg(windows)]
mod tray;
#[cfg(windows)]
mod release_notice;
#[cfg(windows)]
mod updates;
#[cfg(windows)]
use flick_client_core::vad;
mod view;
#[cfg(windows)]
mod widgets;
#[cfg(windows)]
mod wnd;
#[cfg(windows)]
mod worker;

#[cfg(windows)]
fn main() {
    std::process::exit(app::main());
}
