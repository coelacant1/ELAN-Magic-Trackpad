//! The self-test checklist and the plain-text summary of a snapshot.

use std::fmt::{self, Write};
use std::time::Instant;

use super::{MAX_COUNTED_CONTACTS, Model};

const MIN_PRESSURE_SPREAD: u8 = 10;
const MIN_REPORT_RATE_HZ: f64 = 100.0;
const SUMMARY_LOG_LINES: usize = 5;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Check {
    Pass,
    Pending,
    NotAvailable,
}

impl Check {
    fn from(passed: bool) -> Self {
        match passed {
            true => Self::Pass,
            false => Self::Pending,
        }
    }
}

impl Model {
    /// Lists what a test session should show, with how far it got.
    pub fn checklist(&self) -> Vec<(String, Check)> {
        let mut items = self.pad_checks();
        let mac = |passed| match self.mac.supported {
            true => Check::from(passed),
            false => Check::NotAvailable,
        };
        items.extend([
            (
                "macOS receiving frames".into(),
                mac(self.mac.frames_total > 0),
            ),
            ("macOS count = pad count".into(), mac(self.mac.matched > 0)),
            ("cursor moved".into(), mac(self.mac.cursor_moved)),
        ]);
        items
    }

    fn pad_checks(&self) -> Vec<(String, Check)> {
        let pad = &self.pad;
        let mut items = vec![(
            "pad reports arriving".to_string(),
            Check::from(pad.reports_total > 0),
        )];
        for n in 1..=MAX_COUNTED_CONTACTS {
            let plural = if n > 1 { "s" } else { "" };
            let label = format!("{n} finger{plural} at once");
            items.push((label, Check::from(pad.counts_seen[n])));
        }
        items.push(("physical click".into(), Check::from(pad.clicks > 0)));
        let seen = match pad.pressure_range {
            Some((low, high)) => format!("pressure seen ({low}..{high})"),
            None => "pressure seen".into(),
        };
        let spread = pad
            .pressure_range
            .is_some_and(|(low, high)| high >= low.saturating_add(MIN_PRESSURE_SPREAD));
        items.push((seen + " light+firm", Check::from(spread)));
        items.push((
            "palm (non-confident) seen".into(),
            Check::from(pad.palm_seen),
        ));
        let peak = pad.frame_rate.peak_hz;
        items.push((
            format!("report rate >= {MIN_REPORT_RATE_HZ:.0} Hz (peak {peak:.0})"),
            Check::from(peak >= MIN_REPORT_RATE_HZ),
        ));
        items
    }

    pub fn summary(&self, secs: f64) -> String {
        let mut out = String::new();
        // ignore the result because writing to a String can't fail
        let _ = self.write_summary(&mut out, secs, Instant::now());
        out
    }

    fn write_summary(&self, out: &mut String, secs: f64, now: Instant) -> fmt::Result {
        writeln!(out, "padtest snapshot ({secs:.1} s)")?;
        writeln!(out, "serial:            {}", self.serial_status)?;
        self.write_pad(out, now)?;
        writeln!(out, "log lines:         {}", self.log_total)?;
        if self.mac.supported {
            self.write_mac(out)?;
        }
        writeln!(out, "recent log:")?;
        let skip = self.log.len().saturating_sub(SUMMARY_LOG_LINES);
        for line in self.log.iter().skip(skip) {
            writeln!(out, "  {line}")?;
        }
        writeln!(out, "checklist:")?;
        for (label, state) in self.checklist() {
            let mark = match state {
                Check::Pass => "PASS",
                Check::Pending => "----",
                Check::NotAvailable => "n/a ",
            };
            writeln!(out, "  [{mark}] {label}")?;
        }
        Ok(())
    }

    fn write_pad(&self, out: &mut String, now: Instant) -> fmt::Result {
        let pad = &self.pad;
        let ids = pad.reports_by_id.iter();
        let ids: Vec<String> = ids.map(|(id, n)| format!("0x{id:02X}:{n}")).collect();
        let (total, ids) = (pad.reports_total, ids.join(" "));
        writeln!(out, "reports:           {total} [{ids}]")?;
        writeln!(out, "frames:            {}", pad.frames_total)?;
        writeln!(
            out,
            "rates:             reports {:.0} Hz now / {:.0} peak, \
             frames {:.0} Hz now / {:.0} peak",
            pad.report_rate.hz(now),
            pad.report_rate.peak_hz,
            pad.frame_rate.hz(now),
            pad.frame_rate.peak_hz
        )?;
        let ms = |v: Option<f64>| v.map_or("-".to_string(), |v| format!("{v:.1} ms"));
        let (last, average) = (ms(pad.scan_interval_ms), ms(pad.scan_interval_avg_ms));
        writeln!(out, "scan interval:     last {last}, avg {average}")?;
        writeln!(out, "max contacts:      {}", pad.max_contacts)?;
        writeln!(out, "clicks:            {}", pad.clicks)?;
        let pressure = pad.pressure_range;
        let pressure = pressure.map_or("-".into(), |(low, high)| format!("{low}..{high}"));
        writeln!(out, "pressure range:    {pressure}")?;
        let size = pad.max_size;
        let size = size.map_or("-".into(), |(w, h)| format!("{w}x{h} traces"));
        writeln!(out, "max size:          {size}")
    }

    fn write_mac(&self, out: &mut String) -> fmt::Result {
        let mac = &self.mac;
        let describe = |d: &crate::events::MacDevice| {
            let built_in = if d.built_in { " built-in" } else { "" };
            let ours = if d.ours { " (ours)" } else { "" };
            format!("family {}{built_in}{ours}", d.family)
        };
        let devices: Vec<String> = mac.devices.iter().map(describe).collect();
        let devices = match devices.is_empty() {
            true => "none".into(),
            false => devices.join(", "),
        };
        writeln!(out, "macOS devices:     {devices}")?;
        writeln!(
            out,
            "macOS frames:      {} ({:.0} Hz peak), max contacts {}, count matched {}/{}",
            mac.frames_total, mac.rate.peak_hz, mac.max_contacts, mac.matched, mac.compared
        )?;
        let moved = if mac.cursor_moved { " moved" } else { "" };
        let cursor = mac.cursor;
        let cursor = cursor.map_or("-".into(), |(x, y)| format!("({x:.0}, {y:.0}){moved}"));
        writeln!(out, "cursor:            {cursor}")
    }
}
