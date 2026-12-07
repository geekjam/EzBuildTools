//! The graphical front end.
//!
//! A CPUI application is a type that implements [`cpui::App`]: its fields hold the state and its
//! `ui` method describes the whole interface for the current frame. [`app::GuiApp`] is that type;
//! [`form`], [`progress`] and [`result`] render one phase each, and this module is only the entry
//! point: window options, the icon, and the console detach that upstream performs in GUI mode.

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

/// Opens the graphical installer and returns when the window closes.
pub fn run(options: Options) -> Result<()> {
    // Upstream keeps the console subsystem and detaches it here, so `list` and the CLI still have
    // stdout while the GUI shows no console window.
    crate::core::process::detach_console();

    let mut window = WindowOptions::new("EzBuildTools")
        .size(760, 560)
        .min_size(600, 420);
    // A missing or corrupt icon is not worth failing over: the window opens with the default one.
    if let Ok(icon) = Bitmap::from_png(WINDOW_ICON) {
        window = window.icon(icon);
    }

    cpui::run(window, GuiApp::new(options)).map_err(|error| Error::Gui(error.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_window_icon_decodes_and_is_the_documented_size() {
        let icon = Bitmap::from_png(WINDOW_ICON).expect("assets/window.png decodes");
        assert_eq!(icon.size(), (256, 256));
    }
}
