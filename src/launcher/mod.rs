//! Launcher UI and shortcut opening.

pub(crate) mod app_icons;
#[cfg(windows)]
mod cursor_popup;
pub mod input;
#[cfg(windows)]
mod layered_frame;
pub mod menu;
pub mod overflow;
pub mod paint;
#[cfg(windows)]
mod shortcuts;
pub mod topmost_guard;
pub mod variant_fan;
pub mod window;
