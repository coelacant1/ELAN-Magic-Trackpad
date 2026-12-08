//! Diagnostic commands for exploring the pad, typed on the USB serial console.
//!
//! Reads are passive, but `w` (raw write) and `s` (set feature) can change the pad's state. A
//! power cycle restores it.
//!
//! The pad is an ELAN HID over I2C device (04F3:311C, address 0x2C). A register read is a
//! write of `reg_lo reg_hi`, a repeated start, then 2 bytes. Feature 0x0D reaches the same
//! registers. To write one, write `0D reg_lo reg_hi val_lo val_hi`. To read one, write
//! `0D 05 03 reg_lo reg_hi`, after which GET_FEATURE 0x0D returns `reg_lo reg_hi val_lo val_hi`.
//!
//! | Register | XPS 9520 value | Meaning |
//! |---|---|---|
//! | 0x0100 | 2 | pattern (newer protocol) |
//! | 0x0102 / 0x0103 | 0x0A / 0x13 | firmware version / IC type |
//! | 0x0105 | 0x1727 | 39 x 23 sensor traces |
//! | 0x0106 / 0x0107 | 4654 / 2730 | max X / Y |
//! | 0x0108 | 5 | resolution, (5 + 3) x 100 dpi |
//! | 0x010A | 1 | pressure supported, no +25 offset |
//! | 0x0300 | 0 | 1 = native absolute mode (a HID reset undoes it) |
//!
//! Registers 0x0200-0x02FF are internal memory, constant across snapshots.
//!
//! These registers change at idle and are what `watch` logs by default:
//!
//! | Register | Meaning |
//! |---|---|
//! | 0x030A | about -550..-650 under a palm, -80..+200 under fingers |
//! | 0x030C | status timer unrelated to touch |
//! | 0x032D | drops from about 1050 to 800 under a palm |
//! | 0x0331 | total touch signal: 0 idle, about 2900-3600 touched, valid only on some scans |
//!
//! Never write 0x0310, 0x0311 or 0x0314-0x0316 (firmware update, reset, calibrate). Also never
//! write feature 0x0B (firmware pages) or 0x0307 bit 0, which powers the sensor down.
//!
//! In native mode the pad sends report 0x5C, laid out as the touch report 0x04:
//! `id status X(le) Y(le) scan(le) count button pressure size`.

mod console;
mod watch;

use core::str::SplitWhitespace;

pub(crate) use console::{Console, SCRATCH_LEN};

const MAX_DATA: usize = 32;
const MAX_WATCH_REGISTERS: usize = 8;
const WATCHED_BY_DEFAULT: [u16; 5] = [0x030A, 0x030C, 0x030D, 0x032D, 0x0331];

const DEFAULT_REGISTER_LEN: u16 = 2;
/// Asks for the largest feature report.
const DEFAULT_FEATURE_LEN: u16 = 0;
const DEFAULT_INPUT_LEN: u16 = 64;
const DEFAULT_SWEEP: (u16, u16) = (0x0100, 0x05FF);
const DEFAULT_TUNNEL_SWEEP: (u16, u16) = (0x0100, 0x011F);
const DEFAULT_WATCH_S: u32 = 15;
const MAX_WATCH_S: u32 = 120;
const NATIVE_ABSOLUTE_MODE: u16 = 1;

type Data = heapless::Vec<u8, MAX_DATA>;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DiagCommand {
    ReadRegister {
        reg: u16,
        len: u16,
    },
    GetFeature {
        id: u8,
        len: u16,
    },
    GetInput {
        id: u8,
        len: u16,
    },
    /// Carries the payload without the report ID.
    SetFeature {
        id: u8,
        data: Data,
    },
    WriteRaw {
        data: Data,
    },
    Scan,
    RawDump(bool),
    Reinit,
    /// Writes `value` to register 0x0300, directly or through feature 0x0D.
    Native {
        value: u16,
        tunnel: bool,
    },
    NativeOff,
    Sweep {
        start: u16,
        end: u16,
    },
    /// Reads every feature and input report ID, including undeclared ones.
    ReportSweep,
    TunnelRead {
        start: u16,
        end: u16,
    },
    /// Logs `regs` every 50 ms while reports keep arriving.
    Watch {
        secs: u16,
        regs: heapless::Vec<u16, MAX_WATCH_REGISTERS>,
    },
    Power {
        on: bool,
    },
    Latency {
        high: bool,
    },
}

pub const HELP: &str = "diag: r <reg> [len] | g <id> [len] | i <id> [len] | s <id> <hex..> \
    | w <hex..> | scan | raw on|off | reinit | native on|tunnel [val] | native off \
    | sweep [a] [b] | fsweep | t <reg> | tsweep [a] [b] | watch <secs> [reg..] \
    | power on|off | latency normal|high";

/// Reads `0x` hex or decimal.
fn number<T: TryFrom<u32>>(word: &str) -> Option<T> {
    let hex = word.strip_prefix("0x").or_else(|| word.strip_prefix("0X"));
    let value = match hex {
        Some(digits) => u32::from_str_radix(digits, 16).ok()?,
        None => word.parse().ok()?,
    };
    T::try_from(value).ok()
}

struct Args<'a>(SplitWhitespace<'a>);

impl Args<'_> {
    fn number<T: TryFrom<u32>>(&mut self) -> Option<T> {
        number(self.0.next()?)
    }

    fn number_or<T: TryFrom<u32>>(&mut self, default: T) -> Option<T> {
        self.0.next().map_or(Some(default), number)
    }

    fn range(&mut self, default: (u16, u16)) -> Option<(u16, u16)> {
        Some((self.number_or(default.0)?, self.number_or(default.1)?))
    }

    fn choice(&mut self, yes: &str, no: &str) -> Option<bool> {
        match self.0.next()? {
            word if word == yes => Some(true),
            word if word == no => Some(false),
            _ => None,
        }
    }

    fn hex_bytes(self) -> Option<Data> {
        let byte = |word: &str| u8::from_str_radix(word.trim_start_matches("0x"), 16).ok();
        let mut data = Data::new();
        for word in self.0 {
            data.push(byte(word)?).ok()?;
        }
        Some(data)
    }

    fn watch(mut self) -> Option<DiagCommand> {
        let secs = self.number_or(DEFAULT_WATCH_S)?.min(MAX_WATCH_S) as u16;
        let mut regs = heapless::Vec::new();
        for word in self.0 {
            regs.push(number(word)?).ok()?;
        }
        if regs.is_empty() {
            regs = heapless::Vec::from_slice(&WATCHED_BY_DEFAULT).ok()?;
        }
        Some(DiagCommand::Watch { secs, regs })
    }

    fn native(mut self) -> Option<DiagCommand> {
        let tunnel = match self.0.next()? {
            "off" => return Some(DiagCommand::NativeOff),
            "on" => false,
            "tunnel" => true,
            _ => return None,
        };
        let value = self.number_or(NATIVE_ABSOLUTE_MODE)?;
        Some(DiagCommand::Native { value, tunnel })
    }
}

/// Parses one console line and rejects it if an argument is malformed or out of range.
///
/// Numbers are `0x` hex or decimal, and byte lists are hex.
pub fn parse(line: &str) -> Option<DiagCommand> {
    let mut words = line.split_whitespace();
    let name = words.next()?;
    let mut args = Args(words);
    let command = match name {
        "r" => DiagCommand::ReadRegister {
            reg: args.number()?,
            len: args.number_or(DEFAULT_REGISTER_LEN)?,
        },
        "g" => DiagCommand::GetFeature {
            id: args.number()?,
            len: args.number_or(DEFAULT_FEATURE_LEN)?,
        },
        "i" => DiagCommand::GetInput {
            id: args.number()?,
            len: args.number_or(DEFAULT_INPUT_LEN)?,
        },
        "s" => DiagCommand::SetFeature {
            id: args.number()?,
            data: args.hex_bytes()?,
        },
        "w" => DiagCommand::WriteRaw {
            data: args.hex_bytes().filter(|data| !data.is_empty())?,
        },
        "sweep" => {
            let (start, end) = args.range(DEFAULT_SWEEP)?;
            DiagCommand::Sweep { start, end }
        }
        "t" => {
            let reg = args.number()?;
            DiagCommand::TunnelRead {
                start: reg,
                end: reg,
            }
        }
        "tsweep" => {
            let (start, end) = args.range(DEFAULT_TUNNEL_SWEEP)?;
            DiagCommand::TunnelRead { start, end }
        }
        "watch" => args.watch()?,
        "native" => args.native()?,
        _ => parse_switch(name, args)?,
    };
    Some(command)
}

fn parse_switch(name: &str, mut args: Args) -> Option<DiagCommand> {
    let command = match name {
        "scan" => DiagCommand::Scan,
        "fsweep" => DiagCommand::ReportSweep,
        "reinit" => DiagCommand::Reinit,
        "raw" => DiagCommand::RawDump(args.choice("on", "off")?),
        "power" => DiagCommand::Power {
            on: args.choice("on", "off")?,
        },
        "latency" => DiagCommand::Latency {
            high: args.choice("high", "normal")?,
        },
        _ => return None,
    };
    Some(command)
}
