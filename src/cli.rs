//! The command-line front end.
//!
//! Argument parsing, the usage block and the console rendering of [`Event`]s. The flags, their
//! defaults and the messages are frozen (`Standards.md` §13); the upstream `pbt.c` argument loop is
//! the reference.

use std::sync::atomic::AtomicBool;

use crate::Command;
use crate::core::download::HttpFetcher;
use crate::core::{self, Session};
use crate::error::{Error, Result};
use crate::event::{Event, Outcome, Stage};
use crate::options::{Arch, Channel, EnvMode, Options};

/// The usage block, printed for `?` and for any unknown argument. Upstream exits with code 1.
pub const USAGE: &str = "\
usage: ezbuildtools.exe [list] [accept_license] [preview_mode] [msvc=MSVC version] [sdk=SDK version] [target=x64/x86/arm/arm64[+...]] [host=x64/x86/arm64] [env=none/user/global] [path=\"C:\\BuildTools\"]

Run without any argument to open the graphical installer.

*list: show all available Build Tools versions
*accept_license: auto-accept the license [default: ask]
*preview_mode: install from the Preview channel, instead of the Release channel [default: Release channel]
*msvc: which MSVC toolchain version to install [default: whatever is latest]
*sdk: which Windows SDK version to install [default: whatever is latest]
*target: target architecture, or several joined with '+' (x64+x86) [default: x64]
*host: host architecture [default: x64]
*env: if supplied, then the installed path will be added to PATH environment variable, for the current user or for all users [default: none]
*path: installation path [default: C:\\BuildTools]
";

/// Parses the arguments that follow the executable name.
///
/// No argument at all opens the graphical installer; any argument selects the command line, where
/// `list` wins over installing. The `gui` flag upstream needed is gone, because the window is now
/// what a bare invocation gets.
pub fn parse(args: &[String]) -> Result<Command> {
    // A bare run is the graphical installer, with the frozen defaults. Nothing is scanned and
    // nothing is validated: the form collects the request instead of the command line.
    if args.is_empty() {
        return Ok(Command::Gui(Options::default()));
    }

    let mut options = Options::default();
    let mut list = false;

    for arg in args {
        match arg.as_str() {
            // Upstream's internal marker, set on the child the GUI re-launches elevated. It is not
            // in the usage block because no user is meant to type it.
            crate::core::process::RELAUNCH_MARKER => options.subprocess = true,
            "list" => list = true,
            "accept_license" => options.accept_license = true,
            "preview_mode" => options.channel = Channel::Preview,
            _ => {
                if let Some(value) = arg.strip_prefix("msvc=") {
                    options.msvc = value.to_string();
                } else if let Some(value) = arg.strip_prefix("sdk=") {
                    options.sdk = value.to_string();
                } else if let Some(value) = arg.strip_prefix("target=") {
                    options.targets = Arch::parse_targets(value).ok_or_else(|| {
                        Error::Selection(crate::error::messages::invalid_target(value))
                    })?;
                } else if let Some(value) = arg.strip_prefix("host=") {
                    options.host = Arch::parse_host(value).ok_or_else(|| {
                        Error::Selection(crate::error::messages::invalid_host(value))
                    })?;
                } else if let Some(value) = arg.strip_prefix("env=") {
                    options.env = parse_env_mode(value);
                } else if let Some(value) = arg.strip_prefix("path=") {
                    options.path = value.trim_matches('"').into();
                } else {
                    return Err(Error::Usage(USAGE));
                }
            }
        }
    }

    options.validate()?;
    Ok(if list {
        Command::List
    } else {
        Command::Install(options)
    })
}

/// `env=` accepts `user` and `global`; anything else means "do not touch the environment", which is
/// what upstream does with an unrecognised value.
fn parse_env_mode(value: &str) -> EnvMode {
    match value {
        "user" => EnvMode::User,
        "global" => EnvMode::Global,
        _ => EnvMode::None,
    }
}

/// Prints every available version for both channels.
pub fn list() -> Result<()> {
    let mut session = Session::new(Options::default());
    let fetcher = HttpFetcher::new();
    let mut emit = print_event;
    let cancel = AtomicBool::new(false);
    core::list_versions(&mut session, &fetcher, &mut emit, &cancel)
}

/// Runs the installer without a window.
///
/// The order is upstream's: manifests, version resolution and the destination check first, then the
/// resolved request is echoed, then the license is asked for, then the packages are downloaded.
pub fn install(options: Options) -> Result<()> {
    // One installer per session, as upstream's `appid_instance_guard`. The guard is held for the
    // whole run and released when it drops; a second instance waits rather than corrupting the
    // first one's workspace.
    let _guard = match core::process::InstanceGuard::acquire(core::process::INSTANCE_WAIT)? {
        Some(guard) => guard,
        None => {
            return Err(Error::Install(
                "another EzBuildTools install is already running".to_string(),
            ));
        }
    };

    let mut session = Session::new(options);
    let fetcher = HttpFetcher::new();
    let cancel = AtomicBool::new(false);
    let mut emit = print_event;

    if session.options.subprocess {
        // The parent already downloaded the manifests, checked the destination and accepted the
        // license; the child only re-reads the documents and installs, as upstream does.
        let catalog = core::catalog::parse_catalog(&session.temp)?;
        session.catalog = Some(catalog);
        let entry = session.channel_entry()?.clone();
        session
            .options
            .resolve_versions(&entry.manifest.msvc_versions, &entry.manifest.sdk_versions)?;
    } else {
        core::prepare(&mut session, &fetcher, &mut emit, &cancel)?;
        print_request(&session.options);
        core::check_destination(&session.options.path, &session.options)?;

        if !session.options.accept_license {
            let license_url = session.channel_entry()?.urls.license_url.clone();
            if !prompt_license(&license_url)? {
                return Err(Error::LicenseNotAccepted);
            }
        }
    }

    let outcome = core::install(&session, &fetcher, &mut emit, &cancel)?;
    print_outcome(&outcome);
    Ok(())
}

/// Echoes the resolved request, as upstream prints it before installing anything.
fn print_request(options: &Options) {
    println!("Preview channel: {}", options.channel == Channel::Preview);
    println!("MSVC version: {}", options.msvc);
    println!("SDK version: {}", options.sdk);
    println!("Target arch: {}", options.targets_display());
    println!("Host arch: {}", options.host.as_str());
    println!("Install path: {}", options.path_display());
}

/// Asks the license question on the console; anything but `n`/`no` accepts, matching upstream.
fn prompt_license(url: &str) -> Result<bool> {
    println!("Do you accept the license agreement? [y]/n {url}");
    let mut answer = String::new();
    std::io::stdin()
        .read_line(&mut answer)
        .map_err(|error| Error::io("cannot read the license answer", error))?;
    let answer = answer.trim().to_ascii_lowercase();
    Ok(answer.is_empty() || answer == "y" || answer == "yes")
}

/// Renders one event as console output.
fn print_event(event: Event) {
    match event {
        Event::Stage(stage) => println!("{}", stage.label()),
        Event::File { name, .. } => println!("  {name}"),
        Event::Bytes { .. } => {}
        Event::Log(line) => println!("{line}"),
        Event::Finished(_) => {}
        Event::Failed(report) => eprintln!("error: {}", report.message),
    }
}

/// The last line of a successful run.
///
/// Upstream *replaces* the success line with the log-out / reboot advice rather than adding a second
/// one, so a scripted capture sees exactly one closing message.
pub fn outcome_message(outcome: &Outcome) -> String {
    match outcome.relogin_required {
        Some(relogin) => relogin.advice().to_string(),
        None => "EzBuildTools was installed successfully.".to_string(),
    }
}

/// Prints the success message, or the advice that replaces it.
fn print_outcome(outcome: &Outcome) {
    println!("{}", outcome_message(outcome));
}

/// Whether a stage is worth printing on its own line (used by callers that render stages themselves).
pub fn is_major_stage(stage: Stage) -> bool {
    !matches!(stage, Stage::Done)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(list: &[&str]) -> Vec<String> {
        list.iter().map(|arg| arg.to_string()).collect()
    }

    #[test]
    fn no_arguments_open_the_gui() {
        assert_eq!(parse(&[]).unwrap(), Command::Gui(Options::default()));
    }

    #[test]
    fn any_argument_means_the_command_line() {
        // A bare invocation is the only thing that opens the window; every other argument selects
        // the console pipeline, even when it only sets a form value.
        for arguments in [
            vec!["path=D:\\BuildTools"],
            vec!["target=arm64"],
            vec!["preview_mode"],
            vec!["accept_license"],
        ] {
            let parsed = parse(&args(&arguments)).unwrap();
            assert!(
                matches!(parsed, Command::Install(_)),
                "{arguments:?} should install from the command line"
            );
        }
    }

    #[test]
    fn list_wins_over_installing() {
        assert!(matches!(parse(&args(&["list"])).unwrap(), Command::List));
        assert!(matches!(
            parse(&args(&["list", "path=D:\\BuildTools"])).unwrap(),
            Command::List
        ));
    }

    #[test]
    fn gui_is_no_longer_a_flag() {
        // The window is what a bare invocation gets, so the old flag is an unknown argument.
        assert!(matches!(
            parse(&args(&["gui"])).unwrap_err(),
            Error::Usage(_)
        ));
        assert!(matches!(
            parse(&args(&["gui", "list"])).unwrap_err(),
            Error::Usage(_)
        ));
    }

    #[test]
    fn every_flag_is_understood() {
        let parsed = parse(&args(&[
            "accept_license",
            "preview_mode",
            "msvc=14.44.35207",
            "sdk=10.0.26100.0",
            "target=arm64",
            "host=x86",
            "env=user",
            "path=D:\\BuildTools",
        ]))
        .unwrap();
        let Command::Install(options) = parsed else {
            panic!("expected an install command");
        };
        assert!(options.accept_license);
        assert_eq!(options.channel, Channel::Preview);
        assert_eq!(options.msvc, "14.44.35207");
        assert_eq!(options.sdk, "10.0.26100.0");
        assert_eq!(options.targets, vec![Arch::Arm64]);
        assert_eq!(options.host, Arch::X86);
        assert_eq!(options.env, EnvMode::User);
        assert_eq!(options.path, std::path::PathBuf::from(r"D:\BuildTools"));
    }

    #[test]
    fn a_plus_separated_target_list_parses() {
        let Command::Install(options) = parse(&args(&["target=x64+x86"])).unwrap() else {
            panic!("expected an install command");
        };
        assert_eq!(options.targets, vec![Arch::X64, Arch::X86]);
        assert_eq!(options.primary_target(), Arch::X64);

        for bad in ["target=x64+", "target=x64+mips", "target=+"] {
            let error = parse(&args(&[bad])).unwrap_err();
            assert!(
                matches!(error, Error::Selection(_)),
                "{bad} must be refused"
            );
        }
        assert_eq!(
            parse(&args(&["target=x64+mips"])).unwrap_err().to_string(),
            "Invalid target architecture: x64+mips"
        );
    }

    #[test]
    fn the_usage_block_documents_the_combination() {
        assert!(USAGE.contains("x64/x86/arm/arm64[+...]"), "{USAGE}");
        assert!(USAGE.contains("x64+x86"));
    }

    #[test]
    fn quoted_paths_lose_their_quotes() {
        let Command::Install(options) = parse(&args(&[r#"path="C:\Build Tools""#])).unwrap() else {
            panic!("expected an install command");
        };
        assert_eq!(options.path, std::path::PathBuf::from(r"C:\Build Tools"));
    }

    #[test]
    fn unknown_arguments_print_the_usage_block() {
        let error = parse(&args(&["?"])).unwrap_err();
        assert!(matches!(error, Error::Usage(_)));
        assert_eq!(error.to_string(), USAGE);
        assert!(matches!(
            parse(&args(&["nonsense"])).unwrap_err(),
            Error::Usage(_)
        ));
    }

    #[test]
    fn bad_architectures_keep_the_frozen_messages() {
        let error = parse(&args(&["target=mips"])).unwrap_err();
        assert_eq!(error.to_string(), "Invalid target architecture: mips");
        let error = parse(&args(&["host=arm"])).unwrap_err();
        assert_eq!(error.to_string(), "Invalid host architecture: arm");
    }

    #[test]
    fn unknown_env_values_mean_none() {
        let Command::Install(options) = parse(&args(&["env=bogus"])).unwrap() else {
            panic!("expected an install command");
        };
        assert_eq!(options.env, EnvMode::None);
        assert_eq!(parse_env_mode("global"), EnvMode::Global);
    }

    #[test]
    fn the_advice_replaces_the_success_line() {
        let base = Outcome {
            install_path: std::path::PathBuf::from(r"C:\BuildTools"),
            msvc_version: "14.44.35207".to_string(),
            sdk_version: "10.0.26100.0".to_string(),
            targets: vec![Arch::X64],
            relogin_required: None,
        };
        assert_eq!(
            outcome_message(&base),
            "EzBuildTools was installed successfully."
        );
        assert_eq!(
            outcome_message(&Outcome {
                relogin_required: Some(crate::event::Relogin::Logout),
                ..base.clone()
            }),
            "Please log out and back in to finish installation."
        );
        assert_eq!(
            outcome_message(&Outcome {
                relogin_required: Some(crate::event::Relogin::Reboot),
                ..base
            }),
            "Please reboot the machine to finish installation."
        );
    }

    #[test]
    fn the_relaunch_marker_is_understood_but_not_advertised() {
        let Command::Install(options) = parse(&args(&[
            crate::core::process::RELAUNCH_MARKER,
            "accept_license",
            r"path=D:\BuildTools",
        ]))
        .unwrap() else {
            panic!("expected an install command");
        };
        assert!(options.subprocess);
        assert!(options.accept_license);
        assert_eq!(options.path, std::path::PathBuf::from(r"D:\BuildTools"));
        assert!(
            !USAGE.contains('!'),
            "the marker stays out of the usage block, as upstream"
        );
    }

    #[test]
    fn the_environment_mode_names_the_advice() {
        assert_eq!(EnvMode::None.relogin(), None);
        assert_eq!(EnvMode::User.relogin(), Some(crate::event::Relogin::Logout));
        assert_eq!(
            EnvMode::Global.relogin(),
            Some(crate::event::Relogin::Reboot)
        );
    }

    #[test]
    fn the_usage_block_lists_every_frozen_flag() {
        for flag in [
            "list",
            "accept_license",
            "preview_mode",
            "msvc=",
            "sdk=",
            "target=",
            "host=",
            "env=",
            "path=",
        ] {
            assert!(USAGE.contains(flag), "usage block is missing {flag}");
        }
        // The removed flag stays out, and a bare invocation is documented instead.
        assert!(!USAGE.contains("*gui:"));
        assert!(USAGE.contains("graphical installer"));
    }
}
