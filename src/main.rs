//! Process entry point.
//!
//! The executable keeps the console subsystem, like the upstream tool: the command-line mode needs
//! stdout, and the graphical mode detaches the console itself. Errors are reduced to an exit code
//! here, so no layer below needs to know about process exit.

#[cfg(not(windows))]
compile_error!("ezbuildtools only supports Windows");

use std::process::ExitCode;

use ezbuildtools::error::Error;

fn main() -> ExitCode {
    match ezbuildtools::run() {
        Ok(()) => ExitCode::SUCCESS,
        // The usage block is the message: upstream prints it verbatim and exits with 1.
        Err(Error::Usage(text)) => {
            println!("{text}");
            ExitCode::FAILURE
        }
        Err(error) => {
            eprintln!("error: {error}");
            ExitCode::FAILURE
        }
    }
}
