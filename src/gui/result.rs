//! The result view: what the run produced, or why it stopped.
//!
//! The success text and the log-out / reboot advice match the upstream message box; a failure keeps
//! the upstream wording on its first line and the technical detail on a second, selectable one
//! (`Standards.md` §5). "Open folder" is upstream's Explorer call, "Close" ends the program.

use cpui::{Style, Ui};

use crate::event::Outcome;
use crate::gui::app::GuiApp;

/// Renders the finished or failed state.
pub fn show(ui: &mut Ui<'_>, app: &mut GuiApp) {
    ui.container(Style::column().p(20).gap(12).fill())
        .children(|ui| {
            if let Some(report) = app.failure.clone() {
                failure(ui, &report);
            } else if let Some(outcome) = app.outcome.clone() {
                success(ui, &outcome);
            } else {
                ui.heading("Stopped");
            }

            if !app.log.is_empty() {
                ui.separator();
                ui.text("Log").font_bold();
            }
            let count = app.log.len();
            let list = ui.list(count).row_height(18).h_fill().show(|ui, row| {
                if let Some(line) = app.log.get(row) {
                    ui.text(line.clone()).text_sm().selectable();
                }
            });
            if count > 0 {
                ui.scroll_to_row(&list, count - 1);
            }

            // The folder is cloned before the closure so the buttons can borrow `app` mutably.
            if let Some(error) = &app.form_error {
                let danger = ui.theme().danger;
                ui.text(error.clone()).text_color(danger);
            }

            let open_folder = app
                .outcome
                .as_ref()
                .filter(|_| app.failure.is_none())
                .map(|outcome| outcome.install_path.clone());
            ui.row().w_fill().gap(8).justify_end().children(|ui| {
                if let Some(folder) = &open_folder
                    && ui.button("Open folder").clicked()
                    && let Err(error) = crate::core::process::open_folder(folder)
                {
                    app.form_error = Some(error.to_string());
                }
                if ui.button("Close").primary().clicked() {
                    ui.quit();
                }
            });
        });
}

/// The success message, the versions, the targets, and the advice when environment variables were
/// written.
fn success(ui: &mut Ui<'_>, outcome: &Outcome) {
    ui.heading("EzBuildTools was installed successfully.");
    ui.text(format_args!(
        "MSVC {msvc} · Windows SDK {sdk}",
        msvc = outcome.msvc_version,
        sdk = outcome.sdk_version
    ))
    .muted();
    if !outcome.targets.is_empty() {
        let targets: Vec<&str> = outcome.targets.iter().map(|arch| arch.as_str()).collect();
        ui.text(format_args!("Targets: {}", targets.join(", ")))
            .muted();
    }
    ui.text(format_args!(
        "Installed to {}",
        outcome.install_path.display()
    ))
    .selectable();
    if let Some(relogin) = outcome.relogin_required {
        let warning = ui.theme().warning;
        ui.text(relogin.advice()).text_color(warning);
    }
}

/// The failure: the frozen headline, the technical detail, and any advice.
fn failure(ui: &mut Ui<'_>, report: &crate::error::ErrorReport) {
    let (danger, warning) = {
        let theme = ui.theme();
        (theme.danger, theme.warning)
    };
    ui.heading("The installation did not finish.");
    ui.text(report.message.clone()).text_color(danger);
    if let Some(stage) = report.stage {
        ui.text(format_args!("Stage: {}", stage.label())).muted();
    }
    if let Some(detail) = &report.detail {
        ui.text(detail.clone()).muted().selectable();
    }
    if let Some(hint) = &report.hint {
        ui.text(hint.clone()).text_color(warning);
    }
}

#[cfg(test)]
mod tests {
    use crate::event::Relogin;

    #[test]
    fn advice_keeps_the_upstream_wording() {
        assert_eq!(
            Relogin::Logout.advice(),
            "Please log out and back in to finish installation."
        );
        assert_eq!(
            Relogin::Reboot.advice(),
            "Please reboot the machine to finish installation."
        );
    }
}
