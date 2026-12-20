#![forbid(unsafe_code)]
#![allow(clippy::result_large_err)]

mod cli;

use cli::run_command;

fn main() {
    if let Err(error) = run_command() {
        eprintln!("linkboy: {error}");
        std::process::exit(1);
    }
}
