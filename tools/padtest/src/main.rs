//! End-to-end check of the touchpad bridge.
//!
//! Reads the pad's reports from the bridge's serial console and assembles them into frames.
//! On macOS it also reads what the multitouch stack decodes and whether the cursor moves.

mod cli;
mod console;
mod events;
mod macos;
mod model;
mod recorder;
mod report;
mod selftest;
mod serial;
mod shield;
mod snapshot;
mod tui;
mod ui;

use std::process::ExitCode;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use cli::{Command, Session};
use events::Event;
use model::Model;

const EXIT_USAGE: u8 = 2;
const EXIT_NEVER_CONNECTED: u8 = 3;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match cli::parse(&args) {
        Ok(Command::Help) => {
            println!("{}", cli::USAGE);
            ExitCode::SUCCESS
        }
        Ok(Command::List) => snapshot::list(),
        Ok(Command::Console(options)) => console::run(options),
        Ok(Command::Selftest(options)) => selftest::run(options),
        Ok(Command::Session(session)) => watch(session),
        Err(error) => {
            eprintln!("{error}\n\n{}", cli::USAGE);
            ExitCode::from(EXIT_USAGE)
        }
    }
}

/// Follows the bridge in the terminal UI, or headless for a snapshot.
fn watch(session: Session) -> ExitCode {
    let quit = Arc::new(AtomicBool::new(false));
    let handler_quit = quit.clone();
    if let Err(error) = ctrlc::set_handler(move || handler_quit.store(true, Ordering::SeqCst)) {
        eprintln!("padtest: cannot catch Ctrl-C: {error}");
        return ExitCode::FAILURE;
    }
    let (tx, rx) = events::queue();
    // queue the devices first, so a recording logs them
    let devices = Event::MacDevices(macos::scan(&tx));
    // drop the list if the queue is already full (a rescan follows)
    let _ = tx.try_send(devices);
    // dropping the console sends `raw off`, on a panic too
    let console = serial::spawn(session.port.clone(), tx.clone());
    let mut model = Model::new(macos::SUPPORTED);
    let link = events::Link { tx, rx };
    match session.snapshot {
        Some(duration) => snapshot::run(&mut model, &link, duration, &quit, console),
        None => match tui::run(&mut model, &link, &quit, session.record) {
            Ok(()) => ExitCode::SUCCESS,
            Err(error) => {
                eprintln!("padtest: {error}");
                ExitCode::FAILURE
            }
        },
    }
}
