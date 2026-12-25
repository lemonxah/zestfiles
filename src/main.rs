use std::process::ExitCode;
use zestfiles::cli::{self, Run};

fn main() -> ExitCode {
    let current = std::env::current_dir().unwrap_or_else(|_| "/".into());
    let arguments = std::env::args_os()
        .skip(1)
        .map(|argument| cli::text(argument, &current));
    match cli::parse(arguments, &current) {
        Run::Print(text) => {
            print!("{text}");
            ExitCode::SUCCESS
        }
        Run::Fail(text) => {
            eprintln!("zestfiles: {text}\nRun zestfiles --help for the options.");
            ExitCode::from(2)
        }
        Run::Service => match zestfiles::service::run() {
            Ok(()) => ExitCode::SUCCESS,
            Err(error) => {
                eprintln!("zestfiles: {error}");
                ExitCode::FAILURE
            }
        },
        Run::TakeTab => match zestfiles::shell::take_tab() {
            Ok(()) => ExitCode::SUCCESS,
            Err(error) => {
                eprintln!("zestfiles: {error}");
                ExitCode::FAILURE
            }
        },
        Run::Window(start) => match zestfiles::shell::run(start) {
            Ok(()) => ExitCode::SUCCESS,
            Err(error) => {
                eprintln!("zestfiles: {error}");
                ExitCode::FAILURE
            }
        },
    }
}
