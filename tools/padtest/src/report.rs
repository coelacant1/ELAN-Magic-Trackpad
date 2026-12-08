//! Pad reports from the firmware's `raw` console dump, decoded by the `touch` crate.
//!
//! `pad-service` logs a report as `raw +<offset>: <hex bytes>` lines of up to 32 bytes. The
//! pad's native mode sends report 0x5C, laid out as the touch report 0x04, so it's decoded as
//! one.

use fixtures::elan_report_descriptor;
use hid_descriptor::{ReportKind, parse};
use touch::{ELAN_VENDOR_ID, Extras, Frame, FrameAssembler};

const NATIVE_REPORT_ID: u8 = 0x5C;
/// Contact width and height are reported in sensor traces.
const TRACE_PITCH_MM: f64 = 3.8;
/// Matches the length at which `pad-service` wraps a dump.
const DUMP_LINE_BYTES: usize = 32;
/// Matches the longest input read of `pad-service`.
const MAX_DUMP_LEN: usize = 512;
const DUMP_MARKER: &str = "raw +";

pub fn traces_to_mm((width, height): (u8, u8)) -> (f64, f64) {
    let mm = |traces: u8| f64::from(traces) * TRACE_PITCH_MM;
    (mm(width), mm(height))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConsoleItem {
    Report(Vec<u8>),
    Log(String),
}

/// Reads `.. raw +0032: 04 6a ..` as offset and bytes.
pub fn parse_hex_dump(line: &str) -> Option<(usize, Vec<u8>)> {
    let (_, rest) = line.split_once(DUMP_MARKER)?;
    let (offset, hex) = rest.split_once(':')?;
    let offset = offset.trim().parse().ok()?;
    let byte = |word| u8::from_str_radix(word, 16).ok();
    let bytes: Vec<u8> = hex.split_whitespace().map(byte).collect::<Option<_>>()?;
    (!bytes.is_empty()).then_some((offset, bytes))
}

/// Joins wrapped dump lines into reports and passes other lines through.
#[derive(Debug, Default)]
pub struct ConsoleParser {
    pending: Option<Vec<u8>>,
}

impl ConsoleParser {
    pub fn push_line(&mut self, line: &str) -> Vec<ConsoleItem> {
        let line = line.trim_end_matches(['\r', '\n']);
        let mut out = Vec::new();
        let dump = parse_hex_dump(line);
        if let Some((offset @ 1.., bytes)) = &dump
            && let Some(mut report) = self.pending.take_if(|p| p.len() == *offset)
        {
            report.extend_from_slice(bytes);
            self.hold_or_emit(report, bytes.len(), &mut out);
            return out;
        }
        // end an unfinished report at any line that does not continue it
        out.extend(self.pending.take().map(ConsoleItem::Report));
        match dump {
            Some((0, bytes)) => {
                let len = bytes.len();
                self.hold_or_emit(bytes, len, &mut out);
            }
            // drop a continuation whose start was lost
            Some(_) => {}
            None if line.trim().is_empty() => {}
            None => out.push(ConsoleItem::Log(line.to_string())),
        }
        out
    }

    /// Waits for more after a full line, up to the longest report.
    fn hold_or_emit(&mut self, report: Vec<u8>, line_len: usize, out: &mut Vec<ConsoleItem>) {
        if line_len < DUMP_LINE_BYTES || report.len() >= MAX_DUMP_LEN {
            out.push(ConsoleItem::Report(report));
        } else {
            self.pending = Some(report);
        }
    }
}

/// Assembles the XPS 9520 pad's touch reports into frames.
pub struct Decoder {
    assembler: FrameAssembler,
    touch_id: u8,
    /// Counts the report ID byte.
    report_len: usize,
}

impl Default for Decoder {
    fn default() -> Self {
        // expect: the descriptor is compiled in, and every test decodes with it
        let layout = parse(&elan_report_descriptor()).expect("ELAN descriptor parses");
        let touch_id = layout.touch_report_id.expect("ELAN pad has a touch report");
        let report_len = 1 + layout.report_len(ReportKind::Input, touch_id);
        let extras = Extras::detect(&layout, ELAN_VENDOR_ID);
        // pass no fallback width because the descriptor states the physical size
        let assembler = FrameAssembler::new(layout, extras, 0.0).expect("ELAN pad is a touchpad");
        Self {
            assembler,
            touch_id,
            report_len,
        }
    }
}

impl Decoder {
    pub fn pad_size_mm(&self) -> (f64, f64) {
        let geometry = self.assembler.geometry();
        (geometry.width_mm.into(), geometry.height_mm.into())
    }

    /// Returns a frame once complete; ignores other and truncated reports.
    pub fn push(&mut self, report: &[u8]) -> Option<Frame> {
        let mut report = report.get(..self.report_len)?.to_vec();
        let id = report.first_mut()?;
        if *id == NATIVE_REPORT_ID {
            *id = self.touch_id;
        }
        self.assembler.push(&report)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ONE: &str =
        "[   12.345 INFO  pad_service] raw +0000: 04 03 6a 07 60 08 a6 f3 01 80 2a 78 ";
    const PAIR_A: &str =
        "[   20.001 INFO  pad_service] raw +0000: 04 03 4d 0b 26 03 4e e6 02 80 26 77 ";
    const PAIR_B: &str =
        "[   20.002 INFO  pad_service] raw +0000: 04 13 ef 05 9c 0a 4e e6 00 80 15 ff ";

    fn bytes(line: &str) -> Vec<u8> {
        parse_hex_dump(line).unwrap().1
    }

    #[test]
    fn parses_only_whole_dump_lines() {
        assert_eq!(parse_hex_dump(ONE).unwrap().0, 0);
        assert_eq!(bytes(ONE)[..3], [0x04, 0x03, 0x6a]);
        for line in [
            "[ 1.0 INFO  pad_service] pad: ready",
            "raw +0000: zz",
            "raw +0000:",
            "raw +x: 04",
            "raw +",
            "diag +0000: 04",
        ] {
            assert_eq!(parse_hex_dump(line), None, "{line}");
        }
    }

    #[test]
    fn decodes_a_dumped_contact_in_millimeters() {
        let mut decoder = Decoder::default();
        let (width, height) = decoder.pad_size_mm();
        assert!((width - 149.6).abs() < 0.1 && (height - 88.6).abs() < 0.1);
        let frame = decoder.push(&bytes(ONE)).unwrap();
        let contact = frame.contacts[0];
        assert!((f64::from(contact.x_mm) - 1898.0 * width / 4654.0).abs() < 1e-3);
        assert!((f64::from(contact.y_mm) - 2144.0 * height / 2730.0).abs() < 1e-3);
        assert_eq!((contact.pressure, contact.size), (Some(0x2a), Some((8, 7))));
        assert_eq!(frame.scan_time_100us, Some(0xf3a6));
        assert_eq!(traces_to_mm((8, 7)), (8.0 * 3.8, 7.0 * 3.8));
    }

    #[test]
    fn assembles_a_hybrid_pair_in_either_mode() {
        for id in [0x04, NATIVE_REPORT_ID] {
            let mut decoder = Decoder::default();
            let (mut a, mut b) = (bytes(PAIR_A), bytes(PAIR_B));
            (a[0], b[0]) = (id, id);
            assert!(decoder.push(&a).is_none());
            let frame = decoder.push(&b).unwrap();
            let ids: Vec<u8> = frame.contacts.iter().map(|c| c.id).collect();
            assert_eq!(ids, [0, 1]);
        }
    }

    #[test]
    fn ignores_other_and_truncated_reports() {
        let mut decoder = Decoder::default();
        assert_eq!(decoder.push(&[]), None);
        assert_eq!(decoder.push(&[0x02; 12]), None);
        assert_eq!(decoder.push(&bytes(ONE)[..11]), None);
    }

    fn dump(offset: usize, range: std::ops::Range<usize>) -> String {
        let hex: String = range.map(|i| format!("{:02x} ", i as u8)).collect();
        format!("[ 2.0 INFO  pad_service] raw +{offset:04}: {hex}")
    }

    #[test]
    fn joins_wrapped_dumps_and_passes_the_log_through() {
        let mut parser = ConsoleParser::default();
        let log = |text: &str| ConsoleItem::Log(text.into());
        assert_eq!(parser.push_line("pad: ready\r"), [log("pad: ready")]);
        assert!(parser.push_line(&dump(0, 0..32)).is_empty());
        let items = parser.push_line(&dump(32, 32..40));
        assert_eq!(items, [ConsoleItem::Report((0..40).collect())]);
        parser.push_line(&dump(0, 0..32));
        let items = parser.push_line("hello");
        assert_eq!(
            items,
            [ConsoleItem::Report((0..32).collect()), log("hello")]
        );
        assert!(parser.push_line(&dump(32, 32..40)).is_empty(), "orphan");
        assert!(parser.push_line("   ").is_empty());
    }

    #[test]
    fn an_endless_dump_is_cut() {
        let mut parser = ConsoleParser::default();
        let mut longest = 0;
        for line in 0..100 {
            for item in parser.push_line(&dump(line * 32, line * 32..(line + 1) * 32)) {
                let ConsoleItem::Report(report) = item else {
                    panic!("a dump is not a log line");
                };
                longest = longest.max(report.len());
            }
        }
        assert_eq!(longest, MAX_DUMP_LEN);
    }
}
