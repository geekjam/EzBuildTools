//! The form view: everything the user chooses before the install starts.
//!
//! Mirrors the upstream dialog controls — `dialog_refill` populates the version dropdowns newest
//! first, `dialog_path_update` owns the destination field and its elevation hint, and the license
//! checkbox gates the install button. CPUI's rules apply throughout: one widget per statement, all
//! state in [`GuiApp`], no I/O in `ui()` (`Standards.md` §4).

use cpui::{FileDialog, FileDialogOutcome, Ui};

use crate::core::paths;
use crate::gui::app::GuiApp;
use crate::options::{Arch, Channel, EnvMode};

/// The elevation hint, matching the frozen message minus its advice clause.
const ELEVATION_HINT: &str =
    "No access to the destination folder, try running this program as administrator.";

/// The destination probe's outcome, computed by [`refresh_destination`] and kept on the app.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DestinationState {
    /// Nothing has been probed yet.
    Unknown,
    /// The folder is empty, missing, or creatable without elevation.
    Ready,
    /// The folder exists and holds something.
    NotEmpty,
    /// Writing there needs administrator rights.
    NeedsAdmin,
    /// The folder is missing and cannot be created.
    CannotCreate,
}

/// The key of the folder picker, so its outcome can be read back.
const FOLDER_DIALOG: &str = "destination";

/// Renders the form and reacts to it.
pub fn show(ui: &mut Ui<'_>, app: &mut GuiApp) {
    ui.container(cpui::Style::column().p(20).gap(14).fill())
        .children(|ui| {
            ui.heading("EzBuildTools");
            ui.text("A portable MSVC toolchain and Windows SDK, without Visual Studio.")
                .muted();

            channel_row(ui, app);
            version_row(ui, app);
            architecture_row(ui, app);
            destination_row(ui, app);
            environment_row(ui, app);
            license_row(ui, app);
            actions_row(ui, app);
        });
}

/// Release / Preview, as a segmented control.
fn channel_row(ui: &mut Ui<'_>, app: &mut GuiApp) {
    ui.field("Channel").children(|ui| {
        let before = app.channel;
        ui.segmented(&mut app.channel).children(|group| {
            group.item(Channel::Release, "Release");
            group.item(Channel::Preview, "Preview");
        });
        if app.channel != before {
            app.channel_changed();
        }
    });
}

/// The MSVC and SDK version dropdowns, side by side.
fn version_row(ui: &mut Ui<'_>, app: &mut GuiApp) {
    ui.row().w_fill().gap(12).children(|ui| {
        ui.field("MSVC").children(|ui| {
            ui.select(&mut app.msvc, app.msvc_choices.as_slice())
                .w_fill();
        });
        ui.field("Windows SDK").children(|ui| {
            ui.select(&mut app.sdk, app.sdk_choices.as_slice()).w_fill();
        });
    });
}

/// Host and target architecture.
fn architecture_row(ui: &mut Ui<'_>, app: &mut GuiApp) {
    let hosts = [
        (Arch::X64, "x64"),
        (Arch::X86, "x86"),
        (Arch::Arm64, "arm64"),
    ];
    let targets = [
        (Arch::X64, "x64"),
        (Arch::X86, "x86"),
        (Arch::Arm, "arm"),
        (Arch::Arm64, "arm64"),
    ];
    ui.row().w_fill().gap(12).children(|ui| {
        ui.field("Host").children(|ui| {
            ui.select(&mut app.host, &hosts).w_fill();
        });
        ui.field("Target").children(|ui| {
            ui.select(&mut app.target, &targets).w_fill();
        });
    });
}

/// The destination text field, its browse button and the elevation hint.
fn destination_row(ui: &mut Ui<'_>, app: &mut GuiApp) {
    ui.field("Destination")
        .description("Must be missing or empty.")
        .children(|ui| {
            ui.row().w_fill().gap(8).children(|ui| {
                if ui.text_input(&mut app.path).w_fill().changed() {
                    app.form_error = None;
                    app.request_destination_probe();
                }
                if ui.button("Browse…").clicked() {
                    ui.show_file_dialog(FOLDER_DIALOG, FileDialog::open_folder());
                }
            });
        });

    if let Some(FileDialogOutcome::Chosen([chosen])) = ui.file_dialog_outcome(FOLDER_DIALOG) {
        app.path = chosen.display().to_string();
        app.form_error = None;
        app.request_destination_probe();
    }

    let (warning, danger) = {
        let theme = ui.theme();
        (theme.warning, theme.danger)
    };
    if app.elevation_hint {
        ui.text(ELEVATION_HINT).text_color(warning);
    }
    if let Some(error) = &app.form_error {
        ui.text(error.clone()).text_color(danger);
    }
}

/// The environment-variable mode, matching the `env=` flag.
fn environment_row(ui: &mut Ui<'_>, app: &mut GuiApp) {
    ui.field("Environment")
        .description("`global` needs administrator rights.")
        .children(|ui| {
            let modes = [
                (EnvMode::None, "None"),
                (EnvMode::User, "Current user"),
                (EnvMode::Global, "All users"),
            ];
            ui.select(&mut app.env, &modes).w_fill();
        });
}

/// The license checkbox and the link that opens the agreement.
fn license_row(ui: &mut Ui<'_>, app: &mut GuiApp) {
    ui.checkbox(&mut app.license_accepted, "I accept the license agreement");
    if !app.license_url.is_empty() {
        let clicked = ui
            .rich_text(|t| {
                t.text("Read the agreement: ");
                t.link(app.license_url.clone(), app.license_url.clone());
            })
            .clicked_key();
        if let Some(url) = clicked {
            // Opening a browser is the shell's job and returns at once, so it is safe here; a
            // failure is reported in the form rather than as a dialog nobody asked for.
            if let Err(error) = crate::core::process::open_url(&url) {
                app.form_error = Some(error.to_string());
            }
        }
    }
}

/// Install and Quit.
fn actions_row(ui: &mut Ui<'_>, app: &mut GuiApp) {
    ui.row().w_fill().gap(8).justify_end().children(|ui| {
        if ui.button("Quit").clicked() {
            ui.quit();
        }
        if ui
            .button("Install")
            .primary()
            .disabled(!app.can_install())
            .clicked()
        {
            app.form_error = None;
            let waker = ui.waker();
            let elevate = app.elevation_hint;
            app.begin_install(waker, elevate);
        }
    });
}

/// Probes `path` for the form: usable, full, or needing elevation.
pub fn probe(path: &str) -> DestinationState {
    let path = std::path::Path::new(path.trim().trim_matches('"'));
    if path.as_os_str().is_empty() {
        return DestinationState::CannotCreate;
    }
    match paths::probe_destination(path) {
        Ok(()) => DestinationState::Ready,
        Err(crate::error::Error::Layout(crate::error::LayoutError::NotEmpty)) => {
            DestinationState::NotEmpty
        }
        Err(crate::error::Error::Layout(crate::error::LayoutError::NeedsAdmin)) => {
            DestinationState::NeedsAdmin
        }
        Err(_) => DestinationState::CannotCreate,
    }
}

/// Re-probes the destination on a worker thread and records the outcome on `app`.
///
/// `probe_destination` touches the filesystem, which `App::ui` must not do (`Standards.md` §3, §4),
/// so the form only asks for a probe and the answer arrives as a message.
pub fn refresh_destination(app: &mut GuiApp) {
    app.request_destination_probe();
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::error::LayoutError;
    use crate::options::Options;

    fn scratch(name: &str) -> std::path::PathBuf {
        let path = std::env::temp_dir().join(format!(
            "ezbuildtools-form-test-{}-{name}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&path);
        path
    }

    #[test]
    fn a_missing_destination_is_ready_and_leaves_no_folder() {
        let path = scratch("missing");
        assert_eq!(probe(&path.display().to_string()), DestinationState::Ready);
        assert!(!path.exists());
    }

    #[test]
    fn a_used_destination_is_reported_as_not_empty() {
        let path = scratch("used");
        std::fs::create_dir_all(&path).unwrap();
        std::fs::write(path.join("stale.txt"), "x").unwrap();
        assert_eq!(
            probe(&path.display().to_string()),
            DestinationState::NotEmpty
        );
        let _ = std::fs::remove_dir_all(&path);
    }

    #[test]
    fn a_destination_under_a_file_cannot_be_created() {
        let file = scratch("file");
        std::fs::write(&file, "x").unwrap();
        let child = file.join("child");
        assert_eq!(
            probe(&child.display().to_string()),
            DestinationState::CannotCreate
        );
        let _ = std::fs::remove_file(&file);
    }

    #[test]
    fn an_empty_path_is_reported_without_touching_the_disk() {
        assert_eq!(probe("   "), DestinationState::CannotCreate);
    }

    #[test]
    fn a_quoted_path_is_probed_without_its_quotes() {
        let path = scratch("quoted");
        assert_eq!(
            probe(&format!("\"{}\"", path.display())),
            DestinationState::Ready
        );
    }

    #[test]
    fn the_hint_text_is_the_frozen_message() {
        assert_eq!(ELEVATION_HINT, LayoutError::NeedsAdmin.to_string());
    }

    #[test]
    fn refresh_destination_hands_the_probe_to_a_thread() {
        let mut app = GuiApp::new(Options::default());
        refresh_destination(&mut app);
        assert!(app.probe.is_some(), "the probe runs off the UI thread");
        // Let the thread finish so the test leaves nothing running.
        if let Some(probe) = app.probe.take() {
            let _ = probe.recv_timeout(std::time::Duration::from_secs(5));
        }
    }
}
