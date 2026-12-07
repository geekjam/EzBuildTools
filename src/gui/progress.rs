//! The progress view: what the worker is doing, and the way to stop it.
//!
//! Upstream paints a status icon and prints to the console. The window instead shows the stage
//! label, the file being worked on, a progress bar and the tail of the log, plus a Cancel button
//! that sets the atomic flag the worker checks between files (`Standards.md` §7, §9).

use cpui::{Style, Ui};

use crate::gui::app::GuiApp;

/// The loading phase: the manifests are being fetched, nothing else is known yet.
pub fn loading(ui: &mut Ui<'_>) {
    ui.container(Style::column().p(20).gap(12).fill().center())
        .children(|ui| {
            ui.row().gap(10).children(|ui| {
                ui.spinner();
                ui.text("Downloading the manifest files…");
            });
            ui.text("The version lists are read from the official Visual Studio channel.")
                .muted();
        });
}

/// The running phase.
pub fn show(ui: &mut Ui<'_>, app: &mut GuiApp) {
    ui.container(Style::column().p(20).gap(12).fill())
        .children(|ui| {
            let stage = app
                .stage
                .map(|stage| stage.label().to_string())
                .unwrap_or_else(|| "Starting…".to_string());
            ui.heading(stage);

            if let Some(file) = &app.current_file {
                ui.text(file.clone()).truncate();
            }

            match app.file_progress {
                Some((done, total)) => {
                    let fraction = if total == 0 {
                        0.0
                    } else {
                        done as f64 / total as f64
                    };
                    ui.progress(fraction);
                    ui.text(format_args!("{} / {}", bytes(done), bytes(total)))
                        .muted();
                }
                None => {
                    // The size of the current file is unknown: show that something is happening
                    // rather than a bar stuck at zero.
                    ui.row().gap(10).children(|ui| {
                        ui.spinner().size(16);
                        ui.text("Working…").muted();
                    });
                }
            }

            if let Some(seconds) = app.elapsed_seconds() {
                ui.text(format_args!("Elapsed: {seconds}s")).muted();
            }

            log_list(ui, app);

            ui.row().w_fill().justify_end().children(|ui| {
                let label = if app.cancel_requested {
                    "Cancelling…"
                } else {
                    "Cancel"
                };
                if ui.button(label).disabled(app.cancel_requested).clicked() {
                    app.request_cancel();
                }
            });
        });
}

/// The log tail, scrollable and selectable, oldest line first.
fn log_list(ui: &mut Ui<'_>, app: &GuiApp) {
    let count = app.log.len();
    let list = ui.list(count).row_height(18).h_fill().show(|ui, row| {
        if let Some(line) = app.log.get(row) {
            ui.text(line.clone()).text_sm().selectable();
        }
    });
    // Keep the newest line in view as the run produces more of them.
    if count > 0 {
        ui.scroll_to_row(&list, count - 1);
    }
}

/// Bytes as a short human-readable size, so a 300 MB payload fits in a label.
fn bytes(value: u64) -> String {
    const UNITS: [&str; 4] = ["B", "KB", "MB", "GB"];
    let mut size = value as f64;
    let mut unit = 0;
    while size >= 1024.0 && unit + 1 < UNITS.len() {
        size /= 1024.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{value} {}", UNITS[0])
    } else {
        format!("{size:.1} {}", UNITS[unit])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes_are_short_enough_for_a_label() {
        assert_eq!(bytes(0), "0 B");
        assert_eq!(bytes(999), "999 B");
        assert_eq!(bytes(1024), "1.0 KB");
        assert_eq!(bytes(1536), "1.5 KB");
        assert_eq!(bytes(300 * 1024 * 1024), "300.0 MB");
        assert_eq!(bytes(5 * 1024 * 1024 * 1024), "5.0 GB");
    }
}
