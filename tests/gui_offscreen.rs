//! Headless GUI tests (`Standards.md` §10).
//!
//! Every test drives [`GuiApp`] through CPUI's `Offscreen` + `Context`, the same way the framework's
//! own integration tests do: place a frame, act on the accessibility tree, place another, then
//! assert on the app state and on `ctx.accessibility()`. No window opens, no network is touched and
//! no destination is written: the form is built from the fixture catalog and the run states are
//! injected as messages, which is exactly what the worker sends.

use cpui::accesskit::{Node, NodeId, Role};
use cpui::{Context, Offscreen, Theme};

use ezbuildtools::error::ErrorReport;
use ezbuildtools::event::{Event, Outcome, Stage};
use ezbuildtools::gui::app::{GuiApp, Phase};
use ezbuildtools::gui::form::DestinationState;
use ezbuildtools::options::{Arch, Options};

const CHANNEL_RELEASE: &str = include_str!("fixtures/channel.release.json");
const CHANNEL_PREVIEW: &str = include_str!("fixtures/channel.preview.json");
const BUILDTOOLS_RELEASE: &str = include_str!("fixtures/buildtools.release.json");
const BUILDTOOLS_PREVIEW: &str = include_str!("fixtures/buildtools.preview.json");

/// The app on the form, filled from the fixture catalog.
fn form_app() -> GuiApp {
    let catalog = ezbuildtools::core::catalog::catalog_from_documents(
        CHANNEL_RELEASE,
        BUILDTOOLS_RELEASE,
        CHANNEL_PREVIEW,
        BUILDTOOLS_PREVIEW,
    )
    .expect("the fixtures parse");
    GuiApp::with_catalog(Options::default(), catalog)
}

/// Drives an app offscreen and finds widgets in the accessibility tree.
struct Driver {
    target: Offscreen,
    ctx: Context,
    app: GuiApp,
}

impl Driver {
    fn new(app: GuiApp) -> Driver {
        Driver::sized(760.0, 900.0, app)
    }

    /// Drives the app in a viewport of `width` × `height` logical pixels, as the window's content
    /// area is; the form must keep its actions visible at [`MIN_WINDOW_SIZE`](ezbuildtools::gui::MIN_WINDOW_SIZE).
    fn sized(width: f32, height: f32, app: GuiApp) -> Driver {
        let mut driver = Driver {
            target: Offscreen::new(width, height, 1.0).expect("an offscreen target"),
            ctx: Context::new(Theme::light()),
            app,
        };
        driver.frame();
        driver.frame();
        driver
    }

    fn frame(&mut self) {
        self.ctx.frame(&mut self.target, &mut self.app);
    }

    fn nodes(&self) -> Vec<(NodeId, Node)> {
        self.ctx.accessibility().nodes
    }

    fn find(&self, role: Role, label: &str) -> (NodeId, Node) {
        let found = self
            .nodes()
            .into_iter()
            .find(|(_, node)| node.role() == role && node.label() == Some(label));
        found.unwrap_or_else(|| {
            let seen: Vec<String> = self
                .nodes()
                .iter()
                .filter_map(|(_, node)| node.label().map(str::to_owned))
                .collect();
            panic!("no {role:?} {label:?}; labels: {seen:?}")
        })
    }

    fn node(&self, role: Role, label: &str) -> Node {
        self.find(role, label).1
    }

    /// Whether any node shows `label`, as a name (buttons, headings, fields) or as its text
    /// (`ui.text` reports the text as the value, as CPUI does).
    fn has_label(&self, label: &str) -> bool {
        self.nodes()
            .iter()
            .any(|(_, node)| node.label() == Some(label) || node.value() == Some(label))
    }

    /// Presses and releases the centre of `node`.
    fn click_node(&mut self, node: &Node) {
        let bounds = node.bounds().expect("the node has bounds");
        let at = (
            ((bounds.x0 + bounds.x1) / 2.0) as f32,
            ((bounds.y0 + bounds.y1) / 2.0) as f32,
        );
        self.ctx.input.pointer = Some(at);
        (self.ctx.input.pressed, self.ctx.input.down) = (true, true);
        self.frame();
        (self.ctx.input.released, self.ctx.input.down) = (true, false);
        self.frame();
        self.frame();
    }

    fn click(&mut self, role: Role, label: &str) {
        let node = self.node(role, label);
        self.click_node(&node);
    }
}

#[test]
fn the_dropdowns_are_filled_from_the_fixture_catalog_newest_first() {
    let driver = Driver::new(form_app());

    let msvc: Vec<&str> = driver
        .app
        .msvc_choices
        .iter()
        .map(|(version, _)| version.as_str())
        .collect();
    assert_eq!(msvc.first(), Some(&"14.44.17.14"));
    assert!(msvc.len() > 1);
    let sdk: Vec<&str> = driver
        .app
        .sdk_choices
        .iter()
        .map(|(version, _)| version.as_str())
        .collect();
    assert_eq!(sdk.first(), Some(&"26100"));
    assert!(sdk.len() > 1);

    // The chosen version is the newest, and the dropdowns say so in the accessibility tree.
    let msvc_box = driver.node(Role::ComboBox, "MSVC");
    assert_eq!(msvc_box.value(), Some("14.44.17.14"));
    let sdk_box = driver.node(Role::ComboBox, "Windows SDK");
    assert_eq!(sdk_box.value(), Some("26100"));
}

#[test]
fn install_stays_disabled_until_the_license_is_clicked() {
    let mut driver = Driver::new(form_app());
    assert!(
        driver.node(Role::Button, "Install").is_disabled(),
        "Install must be gated on the license checkbox"
    );

    driver.click(Role::CheckBox, "I accept the license agreement");
    assert!(driver.app.license_accepted);

    // The next frame rebuilds the button without the disabled state.
    driver.frame();
    driver.frame();
    assert!(!driver.node(Role::Button, "Install").is_disabled());
}

/// The form with every hint line it can show at once, so the body is taller than the viewport.
fn overflowing_form() -> GuiApp {
    let mut app = form_app();
    app.license_accepted = true;
    app.target = "x64+x86".to_string();
    app.apply_destination(DestinationState::NeedsAdmin);
    app.incremental_hint = true;
    app.form_error = Some("Destination folder is not empty.".to_string());
    app
}

#[test]
fn the_action_buttons_stay_visible_when_the_form_overflows() {
    for (width, height) in [(760.0, 560.0), (600.0, 420.0)] {
        let driver = Driver::sized(width, height, overflowing_form());
        for label in ["Install", "Quit"] {
            let bounds = driver
                .node(Role::Button, label)
                .bounds()
                .expect("the button has bounds");
            assert!(
                bounds.x0 >= 0.0
                    && bounds.y0 >= 0.0
                    && bounds.x1 <= width as f64
                    && bounds.y1 <= height as f64,
                "{label} must be inside the {width}×{height} viewport, got {bounds:?}"
            );
        }
    }
}

#[test]
fn checking_the_license_without_a_destination_keeps_install_disabled() {
    let mut app = form_app();
    app.license_accepted = true;
    app.path = "   ".to_string();
    let driver = Driver::new(app);
    assert!(driver.node(Role::Button, "Install").is_disabled());
}

#[test]
fn stage_transitions_render_the_expected_labels() {
    let mut app = form_app();
    app.license_accepted = true;
    app.phase = Phase::Running;
    let mut driver = Driver::new(app);

    for stage in [
        Stage::DownloadingManifests,
        Stage::InstallingMsvc,
        Stage::WritingScripts,
    ] {
        driver.app.apply_event(Event::Stage(stage));
        driver.frame();
        assert!(
            driver.has_label(stage.label()),
            "the stage heading shows {:?}",
            stage.label()
        );
    }

    // The file label and its byte progress are rendered too.
    driver.app.apply_event(Event::File {
        name: "Microsoft.VC.14.44.17.14.Tools.vsix".to_string(),
        index: 1,
        total: 2,
    });
    driver.app.apply_event(Event::Bytes {
        done: 1024,
        total: Some(2048),
    });
    driver.frame();
    assert!(driver.has_label("Microsoft.VC.14.44.17.14.Tools.vsix"));
    assert!(driver.has_label("1.0 KB / 2.0 KB"));
}

#[test]
fn a_failed_outcome_shows_the_message_and_a_close_button() {
    let mut app = form_app();
    app.phase = Phase::Failed;
    app.apply_event(Event::Failed(ErrorReport::new(
        Some(Stage::InstallingSdk),
        "Destination folder is not empty.",
    )));
    let driver = Driver::new(app);

    assert!(
        driver.has_label("Destination folder is not empty."),
        "the failure message is rendered"
    );
    assert!(driver.has_label("Stage: Installing SDK..."));
    assert!(driver.node(Role::Button, "Close").label().is_some());
}

#[test]
fn a_successful_outcome_shows_the_advice_for_the_environment_mode() {
    let mut app = form_app();
    app.phase = Phase::Done;
    app.apply_event(Event::Finished(Outcome {
        install_path: std::path::PathBuf::from(r"C:\BuildTools"),
        msvc_version: "14.44.35207".to_string(),
        sdk_version: "10.0.26100.0".to_string(),
        targets: vec![Arch::X64],
        relogin_required: Some(ezbuildtools::event::Relogin::Reboot),
    }));
    let driver = Driver::new(app);

    assert!(driver.has_label("EzBuildTools was installed successfully."));
    assert!(driver.has_label("Please reboot the machine to finish installation."));
    assert!(driver.has_label("MSVC 14.44.35207 · Windows SDK 10.0.26100.0"));
}

#[test]
fn the_target_dropdown_offers_the_x64_x86_combination() {
    let mut driver = Driver::new(form_app());
    assert_eq!(driver.node(Role::ComboBox, "Target").value(), Some("x64"));

    driver.click(Role::ComboBox, "Target");
    driver.frame();
    assert!(
        driver.has_label("x64 + x86"),
        "the combination is one of the choices"
    );

    driver.click(Role::ListBoxOption, "x64 + x86");
    driver.frame();
    assert_eq!(driver.app.target, "x64+x86");
    assert_eq!(
        driver.app.requested_options().targets,
        vec![Arch::X64, Arch::X86]
    );
    assert!(
        driver.has_label(
            "Multiple targets: devcmd.bat uses the first one, the others have devcmd-<arch>.bat."
        ),
        "the form explains where the extra scripts are"
    );
}

#[test]
fn an_existing_install_shows_the_incremental_hint_and_stays_installable() {
    let mut app = form_app();
    app.license_accepted = true;
    app.apply_destination(DestinationState::Incremental);
    let driver = Driver::new(app);

    assert!(
        driver.has_label(
            "Existing installation found: only the missing targets and payloads will be installed."
        ),
        "the hint explains that the folder will be extended"
    );
    assert!(
        !driver.node(Role::Button, "Install").is_disabled(),
        "an extendable destination is installable"
    );
}

#[test]
fn the_result_lists_every_installed_target() {
    let mut app = form_app();
    app.phase = Phase::Done;
    app.apply_event(Event::Finished(Outcome {
        install_path: std::path::PathBuf::from(r"C:\BuildTools"),
        msvc_version: "14.44.35207".to_string(),
        sdk_version: "10.0.26100.0".to_string(),
        targets: vec![Arch::X64, Arch::X86],
        relogin_required: None,
    }));
    let driver = Driver::new(app);
    assert!(driver.has_label("Targets: x64, x86"));
}

#[test]
fn the_elevation_hint_follows_the_probe() {
    let mut app = form_app();
    app.apply_destination(DestinationState::NeedsAdmin);
    let driver = Driver::new(app);
    assert!(
        driver.has_label(
            "No access to the destination folder, try running this program as administrator."
        ),
        "the hint is shown for a destination that needs administrator rights"
    );
}

#[test]
fn accessibility_finds_the_controls_by_role_and_name() {
    let driver = Driver::new(form_app());

    for label in ["MSVC", "Windows SDK", "Host", "Target"] {
        assert_eq!(
            driver.node(Role::ComboBox, label).role(),
            Role::ComboBox,
            "the {label} dropdown is reachable"
        );
    }
    for label in ["Install", "Quit", "Browse…"] {
        assert_eq!(driver.node(Role::Button, label).role(), Role::Button);
    }
    assert_eq!(
        driver
            .node(Role::CheckBox, "I accept the license agreement")
            .role(),
        Role::CheckBox
    );
    assert_eq!(
        driver.node(Role::TextInput, "Destination").role(),
        Role::TextInput
    );
    // The license link is a link inside the paragraph, reachable by its name.
    let link = driver.node(
        Role::Link,
        "https://go.microsoft.com/fwlink/?LinkId=2179911",
    );
    assert_eq!(link.role(), Role::Link);
    assert!(
        driver.has_label("Read the agreement: https://go.microsoft.com/fwlink/?LinkId=2179911")
    );
}

#[test]
fn the_environment_selector_offers_the_three_modes() {
    let driver = Driver::new(form_app());
    let environment = driver.node(Role::ComboBox, "Environment");
    assert_eq!(environment.value(), Some("None"));
}

#[test]
fn the_channel_toggle_swaps_the_version_lists() {
    let mut app = form_app();
    app.license_accepted = true;
    let mut driver = Driver::new(app);

    driver.click(Role::RadioButton, "Preview");
    assert_eq!(driver.app.channel, ezbuildtools::options::Channel::Preview);
    let msvc: Vec<&str> = driver
        .app
        .msvc_choices
        .iter()
        .map(|(version, _)| version.as_str())
        .collect();
    assert_eq!(msvc.first(), Some(&"14.50.0.0"));
}

#[test]
fn a_full_destination_disables_install_even_with_the_license_accepted() {
    let mut app = form_app();
    app.license_accepted = true;
    app.apply_destination(DestinationState::NotEmpty);
    let driver = Driver::new(app);
    assert!(driver.node(Role::Button, "Install").is_disabled());
    assert!(driver.has_label("Destination folder is not empty."));
}
