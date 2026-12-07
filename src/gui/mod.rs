//! The graphical front end.
//!
//! A CPUI application is a type that implements [`cpui::App`]: its fields hold the state and its
//! `ui` method describes the whole interface for the current frame. [`app::GuiApp`] is that type;
//! [`form`], [`progress`] and [`result`] render one phase each, and this module is only the entry
//! point: window options, the icon, the console detach that upstream performs in GUI mode, and the
//! fixed-window style fix.

pub mod app;
pub mod form;
pub mod progress;
pub mod result;

use cpui::{Bitmap, Options as WindowOptions};

use crate::error::{Error, Result};
use crate::gui::app::GuiApp;
use crate::options::Options;

/// The window icon, decoded from the PNG shipped in `assets/`.
const WINDOW_ICON: &[u8] = include_bytes!("../../assets/window.png");

/// The window title; the Win32 style fix looks the window up by it.
pub const WINDOW_TITLE: &str = "EzBuildTools";

/// The content size: tall enough for the form with no hint lines (about 608 logical pixels), so the
/// scrolling body does not show a scrollbar in the common case.
pub const WINDOW_SIZE: (f32, f32) = (760.0, 640.0);

/// The smallest content size the layout is designed for.
pub const MIN_WINDOW_SIZE: (f32, f32) = (600.0, 420.0);

/// The window options: a fixed-size window, so the layout never has to survive a user resize.
pub fn window_options() -> WindowOptions {
    let mut window = WindowOptions::new(WINDOW_TITLE)
        .size(WINDOW_SIZE.0, WINDOW_SIZE.1)
        .min_size(MIN_WINDOW_SIZE.0, MIN_WINDOW_SIZE.1)
        .resizable(false);
    // A missing or corrupt icon is not worth failing over: the window opens with the default one.
    if let Ok(icon) = Bitmap::from_png(WINDOW_ICON) {
        window = window.icon(icon);
    }
    window
}

/// Opens the graphical installer and returns when the window closes.
pub fn run(options: Options) -> Result<()> {
    // Upstream keeps the console subsystem and detaches it here, so `list` and the CLI still have
    // stdout while the GUI shows no console window.
    crate::core::process::detach_console();

    // CPUI 0.1.4 has no switch for the maximize box: `resizable(false)` only drops the resize
    // border, and Windows still maximizes on a title-bar double-click. The window is fixed up as
    // soon as it exists; the thread is short-lived and gives up quietly, because a window with a
    // maximize button is still usable and must never block or fail the app.
    std::thread::spawn(|| crate::core::process::fix_window_styles(WINDOW_TITLE));

    cpui::run(window_options(), GuiApp::new(options)).map_err(|error| Error::Gui(error.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_window_icon_decodes_and_is_the_documented_size() {
        let icon = Bitmap::from_png(WINDOW_ICON).expect("assets/window.png decodes");
        assert_eq!(icon.size(), (256, 256));
    }

    #[test]
    fn the_window_is_fixed_size_and_not_resizable() {
        let window = window_options();
        assert_eq!(window.title, WINDOW_TITLE);
        assert_eq!(window.size, WINDOW_SIZE);
        assert_eq!(window.min_size, Some(MIN_WINDOW_SIZE));
        assert!(!window.resizable, "the user must not resize the window");
    }
}
