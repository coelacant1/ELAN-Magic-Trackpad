//! The command line, parsed completely before any port or device is opened.

use std::time::Duration;

use crate::selftest::Transport;

pub const USAGE: &str = "\
padtest - end-to-end test of the touchpad bridge

usage: padtest [--port <serial port>] [--snapshot <secs>] [--record] [--list]
       padtest console [--port <serial port>] [--listen <secs>] [<command>...]
       padtest selftest [--port <serial port>] [--repeat <n>] [usb] [bluetooth]

  --port <name>      bridge console port (default: the bridge's USB serial port)
  --snapshot <secs>  run headless for <secs> seconds and print a plain-text summary
  --list             list serial ports and multitouch devices, then exit
  --record           start recording a session log immediately (see `l`)

console: send firmware console commands and print the replies, e.g.
  padtest console scan
  padtest console 'watch 20' 'sleep 21'      ('sleep N' waits N seconds while printing)
  commands: r <reg> [len] | g <id> [len] | i <id> [len] | s <id> <hex..> | w <hex..> | scan |
            raw on|off | reinit | native on|tunnel [val] | native off | sweep [a] [b] | fsweep |
            t <reg> | tsweep [a] [b] | watch <secs> [reg..] | power on|off |
            latency normal|high | inject <fingers> [hold|swipe] [ms]

selftest: switches the bridge to each transport (default: usb, then bluetooth) and injects
  synthetic touches with the firmware's `inject` command. It checks what macOS decodes for 1-5
  fingers held and a one-finger swipe. Over Bluetooth it also checks that a dropped link
  reconnects. Keep your hands off the pad while it runs. For bluetooth, you need the Bluetooth
  firmware and a bonded Mac. The cursor is held still, and if the terminal has Accessibility
  permission, clicks, scrolls and gestures are blocked too. --repeat runs the whole sequence
  n times (at most 100).

TUI keys: q / Ctrl-C quit, r reset stats + checklist, p pause, m rescan macOS devices,
          l start/stop recording to padtest-logs/session-*.jsonl,
          1-9 drop a labeled marker (legend on screen), 0 / space numbered marker";

const DEFAULT_LISTEN: Duration = Duration::from_secs(3);
/// Bounds every duration given on the command line to one day.
const MAX_SECONDS: f64 = 86_400.0;
const MAX_REPEAT: u32 = 100;
const SLEEP_PREFIX: &str = "sleep ";

#[derive(Debug, PartialEq)]
pub enum Command {
    Help,
    List,
    Session(Session),
    Console(ConsoleOptions),
    Selftest(SelftestOptions),
}

#[derive(Debug, Default, PartialEq)]
pub struct Session {
    pub port: Option<String>,
    /// Runs headless for this long instead of showing the UI.
    pub snapshot: Option<Duration>,
    pub record: bool,
}

#[derive(Debug, PartialEq)]
pub enum Step {
    Send(String),
    Wait(Duration),
}

#[derive(Debug, PartialEq)]
pub struct ConsoleOptions {
    pub port: Option<String>,
    pub listen: Duration,
    pub steps: Vec<Step>,
}

#[derive(Debug, PartialEq)]
pub struct SelftestOptions {
    pub port: Option<String>,
    pub repeat: u32,
    pub transports: Vec<Transport>,
}

pub fn parse(args: &[String]) -> Result<Command, String> {
    match args.first().map(String::as_str) {
        Some("console") => console(&args[1..]),
        Some("selftest") => selftest(&args[1..]),
        _ => session(args),
    }
}

fn seconds(text: &str) -> Option<Duration> {
    let value: f64 = text.parse().ok()?;
    (0.0..=MAX_SECONDS)
        .contains(&value)
        .then(|| Duration::from_secs_f64(value))
}

fn port_value<'a>(rest: &mut impl Iterator<Item = &'a String>) -> Result<String, String> {
    rest.next()
        .cloned()
        .ok_or_else(|| "--port needs a value".into())
}

fn session(args: &[String]) -> Result<Command, String> {
    let mut session = Session::default();
    let mut list = false;
    let mut rest = args.iter();
    while let Some(arg) = rest.next() {
        match arg.as_str() {
            "--port" | "-p" => session.port = Some(port_value(&mut rest)?),
            "--snapshot" | "-s" => {
                let value = rest.next().ok_or("--snapshot needs a number of seconds")?;
                let duration = seconds(value).filter(|d| !d.is_zero());
                let bad = || format!("bad --snapshot value: {value} (0 < secs <= {MAX_SECONDS})");
                session.snapshot = Some(duration.ok_or_else(bad)?);
            }
            "--list" | "-l" => list = true,
            "--record" => session.record = true,
            "-h" | "--help" => return Ok(Command::Help),
            other => return Err(format!("unknown argument: {other}")),
        }
    }
    Ok(match list {
        true => Command::List,
        false => Command::Session(session),
    })
}

/// Reads `sleep N` as a pause, and other text as a command.
fn step(command: &str) -> Result<Step, String> {
    let pause = command.strip_prefix(SLEEP_PREFIX).map(str::trim);
    match pause {
        Some(text) if text.parse::<f64>().is_ok() => seconds(text)
            .map(Step::Wait)
            .ok_or_else(|| format!("bad pause: {command} (0 <= secs <= {MAX_SECONDS})")),
        _ => Ok(Step::Send(command.to_string())),
    }
}

fn console(args: &[String]) -> Result<Command, String> {
    let mut options = ConsoleOptions {
        port: None,
        listen: DEFAULT_LISTEN,
        steps: Vec::new(),
    };
    let mut rest = args.iter();
    while let Some(arg) = rest.next() {
        match arg.as_str() {
            "--port" | "-p" => options.port = Some(port_value(&mut rest)?),
            "--listen" => {
                let duration = rest.next().and_then(|value| seconds(value));
                options.listen = duration.ok_or("--listen needs a number of seconds")?;
            }
            "-h" | "--help" => return Ok(Command::Help),
            option if option.starts_with('-') => {
                return Err(format!("console: unknown option {option}"));
            }
            command => options.steps.push(step(command)?),
        }
    }
    Ok(Command::Console(options))
}

fn selftest(args: &[String]) -> Result<Command, String> {
    let mut options = SelftestOptions {
        port: None,
        repeat: 1,
        transports: Vec::new(),
    };
    let mut rest = args.iter();
    while let Some(arg) = rest.next() {
        match arg.as_str() {
            "--port" | "-p" => options.port = Some(port_value(&mut rest)?),
            "--repeat" => {
                let count = rest.next().and_then(|value| value.parse().ok());
                let count = count.filter(|n| (1..=MAX_REPEAT).contains(n));
                options.repeat = count.ok_or("--repeat needs a count from 1 to 100")?;
            }
            "usb" => options.transports.push(Transport::Usb),
            "bluetooth" => options.transports.push(Transport::Bluetooth),
            "-h" | "--help" => return Ok(Command::Help),
            other => return Err(format!("selftest: unknown argument {other}")),
        }
    }
    if options.transports.is_empty() {
        options.transports = vec![Transport::Usb, Transport::Bluetooth];
    }
    Ok(Command::Selftest(options))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parsed(line: &str) -> Result<Command, String> {
        let args: Vec<String> = line.split_whitespace().map(String::from).collect();
        parse(&args)
    }

    #[test]
    fn rejects_durations_that_cannot_be_waited() {
        for value in ["0", "-1", "nan", "inf", "1e30", "x"] {
            assert!(parsed(&format!("--snapshot {value}")).is_err(), "{value}");
        }
        assert!(parsed("console --listen 1e30").is_err());
        for command in ["sleep -1", "sleep inf", "sleep 1e30"] {
            assert!(step(command).is_err(), "{command}");
        }
        assert_eq!(step("sleep 2"), Ok(Step::Wait(Duration::from_secs(2))));
        assert_eq!(step("sleep x"), Ok(Step::Send("sleep x".into())));
    }

    #[test]
    fn options_never_reach_the_firmware_or_the_port_search() {
        assert_eq!(parsed("console --help"), Ok(Command::Help));
        assert_eq!(parsed("selftest --help"), Ok(Command::Help));
        assert!(parsed("console --lisen 3").is_err());
        for line in ["--port", "console --port", "selftest --port"] {
            assert!(parsed(line).is_err(), "{line}");
        }
    }

    #[test]
    fn selftest_defaults_to_both_transports() {
        let Ok(Command::Selftest(options)) = parsed("selftest --repeat 2") else {
            panic!("not a selftest");
        };
        assert_eq!(options.repeat, 2);
        assert_eq!(options.transports, [Transport::Usb, Transport::Bluetooth]);
        assert!(parsed("selftest --repeat 0").is_err());
        assert!(parsed("selftest --repeat 101").is_err());
    }
}
