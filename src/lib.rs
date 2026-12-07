//! EzBuildTools — a portable installer for the MSVC toolchain and the Windows SDK.
//!
//! Rust reimplementation of `Data-Oriented-House/PortableBuildTools`. The installer engine lives in
//! [`core`], the command-line front end in [`cli`], the graphical front end in [`gui`]; both drive
//! the same pipeline and receive progress through [`event::Event`].

#![deny(unsafe_op_in_unsafe_fn, unused_must_use, rust_2018_idioms)]

#[cfg(not(windows))]
compile_error!("ezbuildtools only supports Windows");

pub mod cli;
pub mod core;
pub mod error;
pub mod event;
pub mod gui;
pub mod options;

use crate::error::Error;
use crate::options::Options;

/// What the process was asked to do, decided by [`cli::parse`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Command {
    /// Print every available MSVC and SDK version, then exit.
    List,
    /// Run the installer without a window.
    Install(Options),
    /// Open the graphical installer. This is what a bare `ezbuildtools.exe` does; any argument
    /// selects the command line instead.
    Gui(Options),
}

/// Parses the process arguments and runs the requested mode: no arguments opens the GUI, anything
/// else is a command-line run.
pub fn run() -> Result<(), Error> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match cli::parse(&args)? {
        Command::List => cli::list(),
        Command::Install(options) => cli::install(options),
        Command::Gui(options) => gui::run(options),
    }
}
