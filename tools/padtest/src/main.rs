//! Test tool for the touchpad bridge, over its serial console.

mod cli;
mod console;
mod list;
mod serial;

use std::process::ExitCode;

use cli::Command;

const EXIT_USAGE: u8 = 2;
const EXIT_NEVER_CONNECTED: u8 = 3;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match cli::parse(&args) {
        Ok(Command::Help) => {
            println!("{}", cli::USAGE);
            ExitCode::SUCCESS
        }
        Ok(Command::List) => list::run(),
        Ok(Command::Console(options)) => console::run(options),
        Err(error) => {
            eprintln!("{error}\n\n{}", cli::USAGE);
            ExitCode::from(EXIT_USAGE)
        }
    }
}
