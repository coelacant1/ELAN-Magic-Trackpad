//! Lays out and draws the terminal UI.

mod canvas;
mod panels;
#[cfg(test)]
mod tests;

use std::time::Instant;

use ratatui::Frame;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Color, Style, Stylize};
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;

use crate::model::Model;
use crate::recorder::MARKER_KEY_LABELS;

pub fn draw(f: &mut Frame, m: &Model) {
    let now = Instant::now();
    let [status, recording, canvases, middle, log, keys, markers] = Layout::vertical([
        Constraint::Length(1),
        Constraint::Length(1),
        Constraint::Min(12),
        Constraint::Length(17),
        Constraint::Length(8),
        Constraint::Length(1),
        Constraint::Length(1),
    ])
    .areas(f.area());
    status_line(f, status, m);
    rec_line(f, recording, m);

    let halves = [Constraint::Percentage(50), Constraint::Percentage(50)];
    let [pad, mac] = Layout::horizontal(halves).areas(canvases);
    canvas::pad(f, pad, m, now);
    canvas::mac(f, mac, m, now);

    let [contacts, stats, checklist] = Layout::horizontal([
        Constraint::Percentage(40),
        Constraint::Percentage(30),
        Constraint::Percentage(30),
    ])
    .areas(middle);
    panels::contacts(f, contacts, m, now);
    panels::stats(f, stats, m, now);
    panels::checklist(f, checklist, m);

    panels::log(f, log, m);
    key_line(f, keys);
    marker_line(f, markers);
}

fn status_line(f: &mut Frame, area: Rect, m: &Model) {
    let serial_color = match m.port {
        Some(_) => Color::Green,
        None => Color::Yellow,
    };
    let mut spans = vec![
        " padtest ".black().on_cyan().bold(),
        " serial: ".into(),
        Span::styled(m.serial_status.clone(), Style::new().fg(serial_color)),
    ];
    if m.mac.supported {
        let (text, color) = match m.mac.listening() {
            true => ("listening to MT2 (family 129)", Color::Green),
            false => ("no family-129 device (press m to rescan)", Color::Yellow),
        };
        spans.push("  macOS: ".into());
        spans.push(Span::styled(text, Style::new().fg(color)));
    }
    if m.paused {
        spans.push("  ".into());
        spans.push(" PAUSED ".black().on_yellow().bold());
    }
    f.render_widget(Paragraph::new(Line::from(spans)), area);
}

fn rec_line(f: &mut Frame, area: Rect, m: &Model) {
    let line = match (&m.rec_status, &m.rec_last_file) {
        (Some(recording), _) => Line::from(Span::styled(
            format!(" * {recording}   (l to stop) "),
            Style::new().fg(Color::White).bg(Color::Red).bold(),
        )),
        (None, Some(last)) => Line::from(vec![
            " not recording ".black().on_gray(),
            format!("  last file: {last}   (l or a marker key to start a new one)").into(),
        ]),
        (None, None) => Line::from(vec![
            " not recording ".black().on_gray(),
            "  press l, or any marker key 1-9 / 0 / space, to start".into(),
        ]),
    };
    f.render_widget(Paragraph::new(line), area);
}

fn key_line(f: &mut Frame, area: Rect) {
    let keys = [
        (" q", " quit  "),
        ("r", " reset  "),
        ("p", " pause  "),
        ("m", " rescan macOS  "),
        ("l", " record session  "),
        ("0/space", " numbered marker"),
    ];
    let spans: Vec<Span> = keys
        .into_iter()
        .flat_map(|(key, action)| [key.bold(), action.into()])
        .collect();
    let line = Line::from(spans).style(Style::new().fg(Color::DarkGray));
    f.render_widget(Paragraph::new(line), area);
}

fn marker_line(f: &mut Frame, area: Rect) {
    let mut legend = vec![" markers: ".bold()];
    for (number, label) in (1..).zip(MARKER_KEY_LABELS) {
        legend.push(format!("{number}").bold());
        legend.push(format!(" {label}  ").into());
    }
    let line = Line::from(legend).style(Style::new().fg(Color::DarkGray));
    f.render_widget(Paragraph::new(line), area);
}
