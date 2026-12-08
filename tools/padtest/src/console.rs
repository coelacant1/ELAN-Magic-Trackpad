//! `padtest console`: sends commands to the firmware and prints what it logs.

use std::io::{self, Write};
use std::process::ExitCode;
use std::time::{Duration, Instant};

use serialport::SerialPort;

use crate::cli::{ConsoleOptions, Step};
use crate::serial::{self, READ_BUFFER_LEN};

const COMMAND_SETTLE: Duration = Duration::from_millis(300);
const PRE_DRAIN: Duration = Duration::from_millis(300);

/// Copies what the port sends to `out` for `duration`.
fn pump(port: &mut impl io::Read, duration: Duration, out: &mut dyn Write) -> io::Result<()> {
    let deadline = Instant::now() + duration;
    let mut buf = [0; READ_BUFFER_LEN];
    while Instant::now() < deadline {
        let len = serial::read_some(port, &mut buf)?;
        if len > 0 {
            out.write_all(&buf[..len])?;
            out.flush()?;
        }
    }
    Ok(())
}

fn send(port: &mut Box<dyn SerialPort>, command: &str) -> io::Result<()> {
    port.write_all(format!("{command}\r\n").as_bytes())
}

pub fn run(options: ConsoleOptions) -> ExitCode {
    let Some(name) = options.port.or_else(serial::detect_port) else {
        eprintln!("padtest console: bridge serial port not found");
        return ExitCode::from(crate::EXIT_NEVER_CONNECTED);
    };
    let mut port = match serial::open(&name) {
        Ok(port) => port,
        Err(e) => {
            eprintln!("padtest console: {name}: {e}");
            return ExitCode::from(crate::EXIT_NEVER_CONNECTED);
        }
    };
    let mut out = io::stdout().lock();
    let mut unsent = options.steps.len();
    let mut session = || -> io::Result<()> {
        // drop the backlog, unless the log itself is what was asked for
        match options.steps.is_empty() {
            true => pump(&mut port, PRE_DRAIN, &mut out)?,
            false => pump(&mut port, PRE_DRAIN, &mut io::sink())?,
        }
        for step in &options.steps {
            match step {
                Step::Wait(pause) => {
                    unsent -= 1;
                    pump(&mut port, *pause, &mut out)?;
                }
                Step::Send(command) => {
                    send(&mut port, command)?;
                    unsent -= 1;
                    pump(&mut port, COMMAND_SETTLE, &mut out)?;
                }
            }
        }
        pump(&mut port, options.listen, &mut out)
    };
    let Err(error) = session() else {
        return ExitCode::SUCCESS;
    };
    eprintln!("padtest console: {name}: {error}");
    // succeed after a restart cut only the listening (`usb`, `bootloader`)
    match unsent {
        0 => ExitCode::SUCCESS,
        _ => ExitCode::FAILURE,
    }
}
