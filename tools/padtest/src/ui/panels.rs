//! The contact table, statistics, checklist and firmware log.

use std::time::Instant;

use ratatui::Frame;
use ratatui::layout::{Constraint, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Paragraph, Row, Table};
use touch::Contact;

use crate::events::{MacDevice, MacFinger};
use crate::model::{Check, Model, Track};

/// Names the columns; macOS rows put the angle under `conf`.
const CONTACT_COLUMNS: [(&str, u16); 8] = [
    ("src", 4),
    ("id", 3),
    ("x mm", 6),
    ("y mm", 6),
    ("press", 6),
    ("w x h", 7),
    ("conf", 7),
    ("state", 5),
];

/// Shows a measured value, or the last one in parentheses.
fn measured<T>(now: Option<T>, last: Option<T>, show: impl Fn(T) -> String) -> String {
    match (now, last) {
        (Some(value), _) => show(value),
        (None, Some(value)) => format!("({})", show(value)),
        (None, None) => "-".into(),
    }
}

fn pad_row(c: &Contact, track: Option<&Track>) -> Row<'static> {
    let pressure = track.and_then(|t| t.pressure);
    let pressure = measured(c.pressure, pressure, |p| p.to_string());
    let size = track.and_then(|t| t.size);
    let size = measured(c.size, size, |(w, h)| format!("{w}x{h}"));
    let (confidence, color) = match c.confident {
        true => ("yes", Color::Green),
        false => ("PALM", Color::Red),
    };
    Row::new([
        "pad".to_string(),
        c.id.to_string(),
        format!("{:.1}", c.x_mm),
        format!("{:.1}", c.y_mm),
        pressure,
        size,
        confidence.to_string(),
        String::new(),
    ])
    .style(Style::new().fg(color))
}

fn mac_row(f: &MacFinger, (width, height): (f64, f64)) -> Row<'static> {
    Row::new([
        "mac".to_string(),
        f.identifier.to_string(),
        format!("{:.1}", f64::from(f.x) * width),
        format!("{:.1}", (1.0 - f64::from(f.y)) * height),
        format!("s{:.2}", f.size),
        format!("{:.0}x{:.0}", f.major, f.minor),
        format!("{:.0} deg", f.angle.to_degrees()),
        f.state_name().to_string(),
    ])
    .style(Style::new().fg(Color::Cyan))
}

pub fn contacts(f: &mut Frame, area: Rect, m: &Model, now: Instant) {
    let header = Row::new(CONTACT_COLUMNS.map(|(name, _)| name));
    let widths = CONTACT_COLUMNS.map(|(_, width)| Constraint::Length(width));
    let mut rows = Vec::new();
    if !m.pad.stale(now) {
        let contacts = m.pad.frame.contacts.iter();
        rows.extend(contacts.map(|c| pad_row(c, m.pad.tracks.get(&c.id))));
    }
    if m.mac.fresh(now) {
        let size = m.pad.decoder.pad_size_mm();
        rows.extend(m.mac.fingers.iter().map(|finger| mac_row(finger, size)));
    }
    let title = " contacts (pressure/size in () = last measured) ";
    let table = Table::new(rows, widths)
        .header(header.style(Style::new().add_modifier(Modifier::BOLD)))
        .block(Block::bordered().title(title));
    f.render_widget(table, area);
}

fn pad_lines(m: &Model, now: Instant) -> Vec<Line<'static>> {
    let pad = &m.pad;
    let ms = |v: Option<f64>| v.map_or("-".to_string(), |v| format!("{v:.1} ms"));
    let ids = pad.reports_by_id.iter();
    let ids: Vec<String> = ids.map(|(id, n)| format!("{id:02X}:{n}")).collect();
    let ids = if ids.is_empty() {
        "-".into()
    } else {
        ids.join(" ")
    };
    let pressure = pad.pressure_range;
    let pressure = pressure.map_or("-".into(), |(low, high)| format!("{low}..{high}"));
    let size = pad.max_size;
    let size = size.map_or("-".into(), |(w, h)| format!("{w}x{h}"));
    let rate = |name: &str, meter: &crate::model::RateMeter| {
        let (hz, peak) = (meter.hz(now), meter.peak_hz);
        format!("{name:<12}{hz:>5.0} Hz (peak {peak:.0})")
    };
    let (last, average) = (ms(pad.scan_interval_ms), ms(pad.scan_interval_avg_ms));
    let (reports, frames) = (pad.reports_total, pad.frames_total);
    let (fingers, clicks) = (pad.max_contacts, pad.clicks);
    [
        rate("reports", &pad.report_rate),
        rate("frames", &pad.frame_rate),
        format!("scan intvl  {last} (avg {average})"),
        format!("totals      {reports} rep / {frames} frm"),
        format!("report ids  {ids}"),
        format!("max fingers {fingers}   clicks {clicks}"),
        format!("pressure    {pressure}   max size {size}"),
    ]
    .map(Line::from)
    .into()
}

fn device_line(d: &MacDevice) -> Line<'static> {
    let built_in = if d.built_in { " built-in" } else { "" };
    let surface = d.surface_mm;
    let surface = surface.map_or(String::new(), |(w, h)| format!(" {w:.0}x{h:.0}mm"));
    let (ours, color) = match d.ours {
        true => (" <- ours", Color::Green),
        false => ("", Color::DarkGray),
    };
    let text = format!(" fam {}{built_in}{surface}{ours}", d.family);
    Line::from(text).style(Style::new().fg(color))
}

fn mac_lines(m: &Model, now: Instant) -> Vec<Line<'static>> {
    let mac = &m.mac;
    let pad_count = m.pad.touch_count(now);
    let mac_count = if mac.fresh(now) { mac.touch_count() } else { 0 };
    let color = match pad_count == mac_count {
        true => Color::Green,
        false => Color::Yellow,
    };
    let rate = format!(
        "macOS       {:>5.0} Hz (peak {:.0}) #{}",
        mac.rate.hz(now),
        mac.rate.peak_hz,
        mac.last_frame_no
    );
    let counts = format!("pad {pad_count} / macOS {mac_count}");
    let compared = Line::from(vec![
        "contacts    ".into(),
        Span::styled(counts, Style::new().fg(color)),
        format!("  match {}/{}", mac.matched, mac.compared).into(),
    ]);
    let cursor = mac.cursor;
    let cursor = cursor.map_or("-".into(), |(x, y)| format!("{x:.0}, {y:.0}"));
    let mut lines = vec![
        Line::from(rate),
        compared,
        Line::from(format!("cursor      {cursor}")),
        Line::from("MT devices:").style(Style::new().fg(Color::DarkGray)),
    ];
    lines.extend(mac.devices.iter().map(device_line));
    lines
}

pub fn stats(f: &mut Frame, area: Rect, m: &Model, now: Instant) {
    let mut lines = pad_lines(m, now);
    if m.mac.supported {
        lines.extend(mac_lines(m, now));
    }
    let block = Block::bordered().title(" stats ");
    f.render_widget(Paragraph::new(lines).block(block), area);
}

pub fn checklist(f: &mut Frame, area: Rect, m: &Model) {
    let line = |(label, state)| {
        let (mark, style) = match state {
            Check::Pass => (
                "[x] ",
                Style::new().fg(Color::Green).add_modifier(Modifier::BOLD),
            ),
            Check::Pending => ("[ ] ", Style::new().fg(Color::Gray)),
            Check::NotAvailable => ("[-] ", Style::new().fg(Color::DarkGray)),
        };
        Line::from(vec![Span::styled(mark, style), Span::styled(label, style)])
    };
    let lines: Vec<Line> = m.checklist().into_iter().map(line).collect();
    let block = Block::bordered().title(" self-test (r resets) ");
    f.render_widget(Paragraph::new(lines).block(block), area);
}

pub fn log(f: &mut Frame, area: Rect, m: &Model) {
    let height = usize::from(area.height.saturating_sub(2));
    let line = |text: &'_ String| {
        let style = match () {
            () if text.contains("ERROR") => Style::new().fg(Color::Red),
            () if text.contains("WARN") => Style::new().fg(Color::Yellow),
            () => Style::new(),
        };
        Line::from(text.clone()).style(style)
    };
    let skip = m.log.len().saturating_sub(height);
    let lines: Vec<Line> = m.log.iter().skip(skip).map(line).collect();
    let title = format!(" firmware log ({} lines) ", m.log_total);
    let block = Block::bordered().title(title);
    f.render_widget(Paragraph::new(lines).block(block), area);
}
