//! The GUI state machine and the worker handshake.
//!
//! `GuiApp` owns everything the window shows and everything the worker produces: the phase
//! (`Loading` → `Form` → `Running` → `Done` / `Failed`), the form values, the log ring buffer, the
//! worker's `Receiver` and its `JoinHandle`, the `Waker` that redraws the window, and the cancel
//! flag. `ui()` drains the channel at the top of the frame and then delegates to one view module per
//! phase, so no view has to know where its data came from.
//!
//! Upstream splits the same state across `download_service_thread`, the `dialog_proc` control
//! handling and a re-launched subprocess; here it is one struct, because CPUI keeps state in the app
//! rather than in window procedures (`Standards.md` §4).

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use cpui::{App, Ui, Waker};

use crate::core::catalog::Catalog;
use crate::core::download::HttpFetcher;
use crate::core::{self, Session};
use crate::error::ErrorReport;
use crate::event::{Event, Outcome, Stage};
use crate::gui::form::{self, DestinationState};
use crate::gui::{progress, result};
use crate::options::{Arch, Channel, EnvMode, Options};

/// How many log lines the progress view keeps (`Standards.md` §9).
pub const LOG_LINES: usize = 500;

/// The target dropdown: a preset list, so more than one architecture can be asked for at once.
///
/// The value is the request spelling (`x64+x86`), which is what the dropdown stores and what
/// [`crate::options::Arch::parse_targets`] reads back.
pub const TARGET_CHOICES: [(&str, &str); 5] = [
    ("x64", "x64"),
    ("x86", "x86"),
    ("arm", "arm"),
    ("arm64", "arm64"),
    ("x64+x86", "x64 + x86"),
];

/// The shortest gap between two redraw requests from the worker: about 30 per second, which is the
/// ceiling `Standards.md` §4.5 sets. A frame drains everything queued, so coalescing loses nothing.
const WAKE_INTERVAL: Duration = Duration::from_millis(33);

/// Where the run is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    /// The manifests are being fetched for the dropdowns.
    Loading,
    /// The form is editable; nothing has been installed yet.
    Form,
    /// The worker is downloading or installing.
    Running,
    /// The run finished successfully.
    Done,
    /// The run failed, or the user cancelled it.
    Failed,
}

/// What the worker thread sends back. The engine's own [`Event`] carries the pipeline progress; the
/// GUI adds the two messages only it needs, so `event.rs` stays UI-agnostic (`Standards.md` §3).
#[derive(Debug)]
pub enum Message {
    /// Progress from the engine.
    Event(Event),
    /// The manifests, once parsed: this is what fills the dropdowns.
    Catalog(Box<Catalog>),
    /// The destination probe's outcome, produced off the UI thread.
    Probe(DestinationState),
}

/// Everything the window shows, and the channels to the threads that work.
pub struct GuiApp {
    /// The current phase.
    pub phase: Phase,
    /// What the user asked for on the command line, before the form was edited.
    pub options: Options,
    /// The form's channel choice.
    pub channel: Channel,
    /// MSVC version choices, newest first, as value/label pairs for the dropdown.
    pub msvc_choices: Vec<(String, String)>,
    /// The chosen MSVC version.
    pub msvc: String,
    /// SDK version choices, newest first, as value/label pairs for the dropdown.
    pub sdk_choices: Vec<(String, String)>,
    /// The chosen SDK version.
    pub sdk: String,
    /// The chosen target architecture. The dropdown shows a preset list that can hold more than one
    /// target (`x64+x86`), so the value is kept as the request spelling and parsed into
    /// [`Options::targets`](crate::options::Options::targets) when the form is submitted.
    pub target: String,
    /// The chosen host architecture.
    pub host: Arch,
    /// The destination folder, edited as text.
    pub path: String,
    /// Whether to write environment variables as well.
    pub env: EnvMode,
    /// Whether the license checkbox is ticked.
    pub license_accepted: bool,
    /// The license URL of the selected channel, shown next to the checkbox.
    pub license_url: String,
    /// Whether the destination needs administrator rights.
    pub elevation_hint: bool,
    /// Whether the destination is an existing install this run will extend.
    pub incremental_hint: bool,
    /// The last destination probe's outcome; the form refuses the ones that cannot be installed.
    pub destination: DestinationState,
    /// Why the form cannot be submitted, when it cannot; also the result view's shell error.
    pub form_error: Option<String>,
    /// The manifests, once they have been read.
    pub catalog: Option<Catalog>,
    /// The stage the worker reported last.
    pub stage: Option<Stage>,
    /// The file the worker reported last.
    pub current_file: Option<String>,
    /// Progress within the current file, `None` when the size is unknown.
    pub file_progress: Option<(u64, u64)>,
    /// The last [`LOG_LINES`] log lines, oldest first.
    pub log: Vec<String>,
    /// The worker's messages; `None` before a run and after it has been joined.
    pub events: Option<Receiver<Message>>,
    /// The worker itself, joined when the run ends or the window closes.
    pub worker: Option<JoinHandle<()>>,
    /// A destination probe in flight; its result arrives on the next frame.
    pub probe: Option<Receiver<DestinationState>>,
    /// Redraws the window when the worker has something to say.
    pub waker: Option<Waker>,
    /// Set by the Cancel button and read by the worker between files.
    pub cancel: Arc<AtomicBool>,
    /// What a successful run produced.
    pub outcome: Option<Outcome>,
    /// Why the run failed.
    pub failure: Option<ErrorReport>,
    /// Whether the cancel button has been pressed, so it can grey itself out.
    pub cancel_requested: bool,
    /// Where the run started, for the elapsed-time label.
    pub started: Option<Instant>,
}

impl GuiApp {
    /// Builds the app in the loading phase, with the command-line options as the form's defaults.
    pub fn new(options: Options) -> Self {
        Self {
            phase: Phase::Loading,
            channel: options.channel,
            msvc_choices: Vec::new(),
            msvc: options.msvc.clone(),
            sdk_choices: Vec::new(),
            sdk: options.sdk.clone(),
            target: options.targets_display(),
            host: options.host,
            path: options.path_display(),
            env: options.env,
            license_accepted: options.accept_license,
            license_url: String::new(),
            elevation_hint: false,
            incremental_hint: false,
            destination: DestinationState::Unknown,
            form_error: None,
            catalog: None,
            stage: None,
            current_file: None,
            file_progress: None,
            log: Vec::with_capacity(LOG_LINES),
            events: None,
            worker: None,
            probe: None,
            waker: None,
            cancel: Arc::new(AtomicBool::new(false)),
            outcome: None,
            failure: None,
            cancel_requested: false,
            started: None,
            options,
        }
    }

    /// Builds the app ready for the form, as the offscreen tests and a preloaded catalog need.
    pub fn with_catalog(options: Options, catalog: Catalog) -> Self {
        let mut app = Self::new(options);
        app.fill_from_catalog(&catalog);
        app.phase = Phase::Form;
        app
    }

    /// The options the form currently describes.
    pub fn requested_options(&self) -> Options {
        Options {
            channel: self.channel,
            msvc: self.msvc.clone(),
            sdk: self.sdk.clone(),
            targets: Arch::parse_targets(&self.target).unwrap_or_else(|| vec![Arch::X64]),
            host: self.host,
            path: PathBuf::from(self.path.trim().trim_matches('"')),
            env: self.env,
            accept_license: self.license_accepted,
            subprocess: false,
        }
    }

    /// Whether the form may be submitted: a usable destination, versions and the license.
    pub fn can_install(&self) -> bool {
        self.license_accepted
            && !self.path.trim().trim_matches('"').is_empty()
            && !self.msvc_choices.is_empty()
            && !self.sdk_choices.is_empty()
            && !self.msvc.is_empty()
            && !self.sdk.is_empty()
            && !matches!(
                self.destination,
                DestinationState::NotEmpty | DestinationState::CannotCreate
            )
    }

    /// Starts the manifest download that fills the dropdowns.
    pub fn begin_loading(&mut self, waker: Waker) {
        self.waker = Some(waker.clone());
        let (sender, receiver) = mpsc::channel();
        self.events = Some(receiver);
        let options = self.requested_options();
        self.worker = Some(std::thread::spawn(move || {
            let mut session = Session::new(options);
            let fetcher = HttpFetcher::new();
            let events = sender.clone();
            let emit_waker = waker.clone();
            let mut emit = move |event: Event| {
                let _ = events.send(Message::Event(event));
                emit_waker.wake();
            };
            match core::load_catalog(&mut session, &fetcher, &mut emit) {
                Ok(()) => {
                    if let Some(catalog) = session.catalog.clone() {
                        let _ = sender.send(Message::Catalog(Box::new(catalog)));
                    }
                    waker.wake();
                }
                Err(error) => {
                    let _ = sender.send(Message::Event(Event::Failed(error.report(None))));
                    waker.wake();
                }
            }
        }));
    }

    /// Starts the install run on a worker thread.
    ///
    /// With `elevate`, the worker hands the run to a `runas` child instead of installing in place,
    /// which is upstream's dialog hand-off: the window cannot write to a protected destination, and
    /// the child has its own console for the parts the window cannot show.
    pub fn begin_install(&mut self, waker: Waker, elevate: bool) {
        // The machine-wide environment needs administrator rights even when the destination does
        // not, so the same `runas` hand-off covers it.
        let elevate =
            elevate || (self.env == EnvMode::Global && !crate::core::process::is_elevated());
        self.phase = Phase::Running;
        self.log.clear();
        self.stage = None;
        self.current_file = None;
        self.file_progress = None;
        self.outcome = None;
        self.failure = None;
        self.form_error = None;
        self.cancel_requested = false;
        self.cancel = Arc::new(AtomicBool::new(false));
        self.started = Some(Instant::now());
        self.waker = Some(waker.clone());

        let (sender, receiver) = mpsc::channel();
        self.events = Some(receiver);
        let options = self.requested_options();
        let cancel = Arc::clone(&self.cancel);
        self.worker = Some(std::thread::spawn(move || {
            let mut last_wake = Instant::now() - WAKE_INTERVAL;
            if elevate {
                run_elevated(options, &sender, &waker);
                return;
            }
            let mut session = Session::new(options);
            let fetcher = HttpFetcher::new();
            let mut emit = |event: Event| {
                let final_event = matches!(event, Event::Finished(_) | Event::Failed(_));
                let _ = sender.send(Message::Event(event));
                let now = Instant::now();
                // The final event always wakes, so the result is never left waiting for the timer.
                if final_event || now.duration_since(last_wake) >= WAKE_INTERVAL {
                    last_wake = now;
                    waker.wake();
                }
            };
            // The checkbox already answered the license question, so the prompt accepts.
            let mut license = |_url: &str| Ok(true);
            match core::run_pipeline(&mut session, &fetcher, &mut license, &mut emit, &cancel) {
                Ok(outcome) => emit(Event::Finished(outcome)),
                Err(error) => emit(Event::Failed(error.report(None))),
            }
        }));
    }

    /// Asks the worker to stop; the flag is checked between files and between stages.
    pub fn request_cancel(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
        self.cancel_requested = true;
    }

    /// Probes the current destination on a short-lived thread, so `ui()` never touches the disk.
    ///
    /// The probe needs the versions and the host as well: whether a non-empty folder is an install
    /// that can be extended depends on them (`Standards.md` §13).
    pub fn request_destination_probe(&mut self) {
        let path = self.path.clone();
        let msvc = self.msvc.clone();
        let sdk = self.sdk.clone();
        let host = self.host;
        let targets = Arch::parse_targets(&self.target).unwrap_or_else(|| vec![Arch::X64]);
        let waker = self.waker.clone();
        let (sender, receiver) = mpsc::channel();
        self.probe = Some(receiver);
        std::thread::spawn(move || {
            let state = form::probe(&path, &msvc, &sdk, host, &targets);
            let _ = sender.send(state);
            if let Some(waker) = waker {
                waker.wake();
            }
        });
    }

    /// Moves every queued message into the app state. Never blocks.
    fn drain_events(&mut self) {
        let disconnected;
        loop {
            let message = match self.events.as_ref().map(Receiver::try_recv) {
                Some(Ok(message)) => message,
                Some(Err(TryRecvError::Empty)) | None => {
                    // The worker may have exited between the receive and this check; when it has,
                    // everything it sent is already queued, so drain once more and join it.
                    disconnected = self.worker.as_ref().is_some_and(JoinHandle::is_finished);
                    break;
                }
                Some(Err(TryRecvError::Disconnected)) => {
                    disconnected = true;
                    break;
                }
            };
            self.apply(message);
        }
        if disconnected {
            if let Some(receiver) = self.events.take() {
                for message in receiver.try_iter() {
                    self.apply(message);
                }
            }
            if let Some(worker) = self.worker.take() {
                let _ = worker.join();
            }
        }
        while let Some(probe) = &self.probe {
            match probe.try_recv() {
                Ok(state) => {
                    self.probe = None;
                    self.apply(Message::Probe(state));
                }
                Err(_) => break,
            }
        }
    }

    /// Applies one message. Pure state movement: no I/O, no blocking (`Standards.md` §4).
    fn apply(&mut self, message: Message) {
        match message {
            Message::Event(event) => self.apply_event(event),
            Message::Catalog(catalog) => {
                self.fill_from_catalog(&catalog);
                self.push_log("Manifests loaded.".to_string());
                self.phase = Phase::Form;
                self.request_destination_probe();
            }
            Message::Probe(state) => self.apply_destination(state),
        }
    }

    /// Applies one engine event.
    pub fn apply_event(&mut self, event: Event) {
        match event {
            Event::Stage(stage) => {
                self.stage = Some(stage);
                self.push_log(stage.label().to_string());
            }
            Event::File { name, .. } => {
                self.current_file = Some(name.clone());
                self.file_progress = None;
                self.push_log(name);
            }
            Event::Bytes { done, total } => {
                self.file_progress = total.filter(|total| *total > 0).map(|total| (done, total));
            }
            Event::Log(line) => self.push_log(line),
            Event::Finished(outcome) => {
                self.outcome = Some(outcome);
                self.failure = None;
                self.phase = Phase::Done;
                self.current_file = None;
                self.file_progress = None;
            }
            Event::Failed(report) => {
                self.failure = Some(report);
                self.phase = Phase::Failed;
                self.current_file = None;
                self.file_progress = None;
            }
        }
    }

    /// The destination probe's outcome to the elevation hint, the incremental hint, the install gate
    /// and the error.
    pub fn apply_destination(&mut self, state: DestinationState) {
        self.destination = state;
        self.elevation_hint = state == DestinationState::NeedsAdmin;
        self.incremental_hint = state == DestinationState::Incremental;
        self.form_error = match state {
            DestinationState::NotEmpty => Some("Destination folder is not empty.".to_string()),
            DestinationState::CannotCreate => {
                Some("Destination folder cannot be made.".to_string())
            }
            DestinationState::Ready
            | DestinationState::NeedsAdmin
            | DestinationState::Incremental
            | DestinationState::Unknown => None,
        };
    }

    /// Copies the version lists and the license URL out of the catalog, newest first.
    fn fill_from_catalog(&mut self, catalog: &Catalog) {
        let entry = catalog.entry(self.channel);
        self.msvc_choices = pairs(&entry.manifest.msvc_versions);
        self.sdk_choices = pairs(&entry.manifest.sdk_versions);
        self.license_url = entry.urls.license_url.clone();
        if !self
            .msvc_choices
            .iter()
            .any(|(version, _)| *version == self.msvc)
        {
            self.msvc = self
                .msvc_choices
                .first()
                .map(|(version, _)| version.clone())
                .unwrap_or_default();
        }
        if !self
            .sdk_choices
            .iter()
            .any(|(version, _)| *version == self.sdk)
        {
            self.sdk = self
                .sdk_choices
                .first()
                .map(|(version, _)| version.clone())
                .unwrap_or_default();
        }
        self.catalog = Some(catalog.clone());
    }

    /// Re-reads the version lists after the channel changed.
    pub fn channel_changed(&mut self) {
        if let Some(catalog) = self.catalog.clone() {
            self.fill_from_catalog(&catalog);
        }
    }

    /// Appends a log line, dropping the oldest once the ring buffer is full.
    fn push_log(&mut self, line: String) {
        if self.log.len() == LOG_LINES {
            self.log.remove(0);
        }
        self.log.push(line);
    }

    /// The seconds the run has been going, for the elapsed-time label.
    pub fn elapsed_seconds(&self) -> Option<u64> {
        self.started.map(|start| start.elapsed().as_secs())
    }
}

/// Runs the install through an elevated child and reports the same shape of result.
///
/// The child is this executable with upstream's `!` marker and the resolved arguments; it re-reads
/// the manifests the window already downloaded (`catalog::parse_catalog`), performs the install and
/// exits with 0 on success. The window waits for it, exactly like the upstream dialog.
fn run_elevated(options: Options, sender: &mpsc::Sender<Message>, waker: &Waker) {
    // Two events at most, so each one wakes the window; the 30-per-second ceiling only matters for
    // the download loop.
    let emit = |event: Event| {
        let _ = sender.send(Message::Event(event));
        waker.wake();
    };
    emit(Event::Log(
        "Restarting with administrator rights...".to_string(),
    ));
    let arguments = elevated_arguments(&options);
    match crate::core::process::relaunch_elevated(&arguments) {
        Ok(0) => {
            // The child resolved the real folder names in the destination; read them back so the
            // result view shows the versions that were actually installed.
            let versions = crate::core::install::scripts::resolve_versions(&options.path).ok();
            emit(Event::Finished(Outcome {
                install_path: options.path.clone(),
                msvc_version: versions
                    .as_ref()
                    .map(|it| it.msvc.clone())
                    .unwrap_or_default(),
                sdk_version: versions
                    .as_ref()
                    .map(|it| it.sdk.clone())
                    .unwrap_or_default(),
                targets: options.targets.clone(),
                relogin_required: options.env.relogin(),
            }));
        }
        Ok(code) => emit(Event::Failed(ErrorReport::new(
            None,
            format!("the elevated installer exited with code {code}"),
        ))),
        Err(error) => emit(Event::Failed(error.report(None))),
    }
}

/// The argument list the elevated child needs to reproduce this run.
///
/// The marker comes first, as upstream builds it; the child skips the manifest download, the
/// destination check and the license prompt because this process already did all three.
pub fn elevated_arguments(options: &Options) -> Vec<String> {
    let mut arguments = vec![
        crate::core::process::RELAUNCH_MARKER.to_string(),
        "accept_license".to_string(),
    ];
    if options.channel == Channel::Preview {
        arguments.push("preview_mode".to_string());
    }
    arguments.push(format!("msvc={}", options.msvc));
    arguments.push(format!("sdk={}", options.sdk));
    arguments.push(format!("target={}", options.targets_display()));
    arguments.push(format!("host={}", options.host.as_str()));
    arguments.push(format!("env={}", options.env.as_str()));
    arguments.push(format!("path={}", options.path_display()));
    arguments
}

/// Version lists as the dropdown wants them, newest first (`dialog_refill` reverses upstream's
/// oldest-first manifest order).
fn pairs(versions: &[String]) -> Vec<(String, String)> {
    versions
        .iter()
        .rev()
        .map(|version| (version.clone(), version.clone()))
        .collect()
}

impl App for GuiApp {
    fn ui(&mut self, ui: &mut Ui<'_>) {
        // Draining first is what makes a frame reflect everything the worker has produced
        // (`Standards.md` §4.4); `try_recv` never blocks.
        self.drain_events();

        if self.phase == Phase::Loading && self.events.is_none() {
            let waker = ui.waker();
            self.begin_loading(waker);
        }
        // The probe thread needs a waker too, and it is only known once a frame has run.
        if self.waker.is_none() {
            self.waker = Some(ui.waker());
        }

        match self.phase {
            Phase::Loading => progress::loading(ui),
            Phase::Form => form::show(ui, self),
            Phase::Running => progress::show(ui, self),
            Phase::Done | Phase::Failed => result::show(ui, self),
        }

        // Only the elapsed-time label is genuinely time-based (`Standards.md` §4.5).
        if self.phase == Phase::Running {
            ui.request_repaint_after(Duration::from_secs(1));
        }
    }

    fn close_requested(&mut self, _window: cpui::Window) -> bool {
        // A running install keeps its temp folder until it notices the flag, so ask it to stop.
        if self.phase == Phase::Running {
            self.request_cancel();
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn app() -> GuiApp {
        GuiApp::new(Options::default())
    }

    #[test]
    fn a_new_app_starts_in_the_loading_phase() {
        let app = app();
        assert_eq!(app.phase, Phase::Loading);
        assert!(app.events.is_none());
        assert!(app.log.is_empty());
    }

    #[test]
    fn the_log_keeps_the_last_five_hundred_lines() {
        let mut app = app();
        for index in 0..LOG_LINES + 20 {
            app.push_log(format!("line {index}"));
        }
        assert_eq!(app.log.len(), LOG_LINES);
        assert_eq!(app.log.first().map(String::as_str), Some("line 20"));
    }

    #[test]
    fn events_move_into_the_state_without_touching_the_disk() {
        let mut app = app();
        let (sender, receiver) = mpsc::channel();
        app.events = Some(receiver);
        sender
            .send(Message::Event(Event::Stage(Stage::DownloadingPackages)))
            .unwrap();
        sender
            .send(Message::Event(Event::File {
                name: "a.vsix".to_string(),
                index: 1,
                total: 3,
            }))
            .unwrap();
        sender
            .send(Message::Event(Event::Bytes {
                done: 5,
                total: Some(10),
            }))
            .unwrap();
        app.drain_events();
        assert_eq!(app.stage, Some(Stage::DownloadingPackages));
        assert_eq!(app.current_file.as_deref(), Some("a.vsix"));
        assert_eq!(app.file_progress, Some((5, 10)));
    }

    #[test]
    fn a_failed_event_ends_the_run_and_keeps_the_message() {
        let mut app = app();
        app.phase = Phase::Running;
        let (sender, receiver) = mpsc::channel();
        app.events = Some(receiver);
        sender
            .send(Message::Event(Event::Failed(ErrorReport::new(
                Some(Stage::InstallingSdk),
                "msiexec failed",
            ))))
            .unwrap();
        app.drain_events();
        assert_eq!(app.phase, Phase::Failed);
        assert_eq!(
            app.failure.as_ref().map(|report| report.message.as_str()),
            Some("msiexec failed")
        );
    }

    #[test]
    fn install_is_gated_on_the_license_and_the_destination() {
        let mut app = app();
        app.msvc_choices = vec![("14.44.17.14".to_string(), "14.44.17.14".to_string())];
        app.sdk_choices = vec![("26100".to_string(), "26100".to_string())];
        app.msvc = "14.44.17.14".to_string();
        app.sdk = "26100".to_string();
        assert!(!app.can_install(), "the license is not accepted yet");
        app.license_accepted = true;
        assert!(app.can_install());
        app.path = "   ".to_string();
        assert!(
            !app.can_install(),
            "an empty destination is not installable"
        );
    }

    #[test]
    fn the_requested_options_follow_the_form() {
        let mut app = app();
        app.path = r#" "D:\BuildTools" "#.to_string();
        app.target = "arm64".to_string();
        app.env = EnvMode::User;
        app.msvc = "14.44.17.14".to_string();
        app.sdk = "26100".to_string();
        let options = app.requested_options();
        assert_eq!(options.path, PathBuf::from(r"D:\BuildTools"));
        assert_eq!(options.targets, vec![Arch::Arm64]);
        assert_eq!(options.env, EnvMode::User);
    }

    #[test]
    fn the_target_dropdown_round_trips_the_combination() {
        let mut app = app();
        assert_eq!(app.target, "x64");
        app.target = "x64+x86".to_string();
        assert_eq!(app.requested_options().targets, vec![Arch::X64, Arch::X86]);
        assert!(
            TARGET_CHOICES
                .iter()
                .any(|(value, label)| *value == "x64+x86" && *label == "x64 + x86"),
            "the dropdown offers the combination"
        );
    }

    #[test]
    fn cancelling_sets_the_flag_once() {
        let mut app = app();
        assert!(!app.cancel.load(Ordering::Relaxed));
        app.request_cancel();
        assert!(app.cancel.load(Ordering::Relaxed));
        assert!(app.cancel_requested);
    }

    #[test]
    fn a_disconnected_channel_joins_the_worker_and_stops_draining() {
        let mut app = app();
        let (sender, receiver) = mpsc::channel();
        app.events = Some(receiver);
        app.worker = Some(std::thread::spawn(move || {
            let _ = sender.send(Message::Event(Event::Log("last".to_string())));
        }));
        // Wait for the worker to exit, the way a frame does after the wake it asked for.
        let deadline = Instant::now() + Duration::from_secs(5);
        while !app.worker.as_ref().is_some_and(JoinHandle::is_finished) {
            assert!(Instant::now() < deadline, "the worker did not finish");
            std::thread::sleep(Duration::from_millis(1));
        }
        app.drain_events();
        assert_eq!(app.log, vec!["last".to_string()]);
        assert!(app.events.is_none());
        assert!(app.worker.is_none(), "the finished worker is joined");
    }

    #[test]
    fn a_dropped_sender_is_treated_as_the_end_of_the_run() {
        let mut app = app();
        let (sender, receiver) = mpsc::channel();
        sender
            .send(Message::Event(Event::Log("last".to_string())))
            .unwrap();
        drop(sender);
        app.events = Some(receiver);
        app.drain_events();
        assert_eq!(app.log, vec!["last".to_string()]);
        assert!(app.events.is_none());
    }

    #[test]
    fn a_catalog_message_fills_the_form_newest_first() {
        let mut app = app();
        let (sender, receiver) = mpsc::channel();
        app.events = Some(receiver);
        let catalog = crate::core::catalog::Catalog {
            release: crate::core::catalog::ChannelEntry {
                urls: Default::default(),
                manifest: crate::core::manifest::BuildToolsManifest {
                    msvc_versions: vec!["14.40.0".to_string(), "14.44.0".to_string()],
                    sdk_versions: vec!["10.0.22621.0".to_string()],
                    ..Default::default()
                },
            },
            ..Default::default()
        };
        sender.send(Message::Catalog(Box::new(catalog))).unwrap();
        app.drain_events();
        assert_eq!(app.phase, Phase::Form);
        let versions: Vec<&str> = app
            .msvc_choices
            .iter()
            .map(|(version, _)| version.as_str())
            .collect();
        assert_eq!(versions, vec!["14.44.0", "14.40.0"]);
        assert_eq!(app.sdk_choices.len(), 1);
        assert_eq!(app.sdk_choices[0].0, "10.0.22621.0");
        assert_eq!(app.msvc, "14.44.0");
    }

    #[test]
    fn the_elevated_arguments_reproduce_the_form() {
        let options = Options {
            channel: Channel::Preview,
            msvc: "14.44.17.14".to_string(),
            sdk: "26100".to_string(),
            targets: vec![Arch::Arm64],
            host: Arch::X86,
            path: PathBuf::from(r"C:\Build Tools"),
            env: EnvMode::User,
            ..Options::default()
        };
        let arguments = elevated_arguments(&options);
        assert_eq!(arguments[0], crate::core::process::RELAUNCH_MARKER);
        for expected in [
            "accept_license",
            "preview_mode",
            "msvc=14.44.17.14",
            "sdk=26100",
            "target=arm64",
            "host=x86",
            "env=user",
        ] {
            assert!(arguments.contains(&expected.to_string()), "{expected}");
        }
        // A multi-target request survives the elevation hand-off.
        let combined = Options {
            targets: vec![Arch::X64, Arch::X86],
            ..options.clone()
        };
        assert!(
            elevated_arguments(&combined).contains(&"target=x64+x86".to_string()),
            "the elevated child must be asked for both targets"
        );
        assert_eq!(
            arguments.last().map(String::as_str),
            Some(r#"path=C:\Build Tools"#)
        );
        assert!(!arguments.contains(&"gui".to_string()));
    }

    #[test]
    fn an_incremental_probe_clears_the_error_and_shows_the_hint() {
        let mut app = app();
        app.msvc_choices = vec![("14.44.17.14".to_string(), "14.44.17.14".to_string())];
        app.sdk_choices = vec![("26100".to_string(), "26100".to_string())];
        app.msvc = "14.44.17.14".to_string();
        app.sdk = "26100".to_string();
        app.license_accepted = true;
        app.apply_destination(DestinationState::Incremental);
        assert!(app.incremental_hint);
        assert!(!app.elevation_hint);
        assert!(app.form_error.is_none());
        assert!(
            app.can_install(),
            "an extendable destination is installable"
        );
        app.apply_destination(DestinationState::Ready);
        assert!(!app.incremental_hint);
    }

    #[test]
    fn a_probe_outcome_sets_the_elevation_hint_and_the_form_error() {
        let mut app = app();
        app.apply_destination(DestinationState::NeedsAdmin);
        assert!(app.elevation_hint);
        app.apply_destination(DestinationState::NotEmpty);
        assert!(!app.elevation_hint);
        assert_eq!(
            app.form_error.as_deref(),
            Some("Destination folder is not empty.")
        );
        app.apply_destination(DestinationState::Ready);
        assert!(app.form_error.is_none());
    }
}
