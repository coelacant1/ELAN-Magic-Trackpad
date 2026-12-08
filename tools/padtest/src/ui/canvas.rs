//! The pictures of the pad's reports and of macOS's contacts.

use std::time::Instant;

use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::{Color, Style, Stylize};
use ratatui::symbols::Marker;
use ratatui::text::{Line, Span};
use ratatui::widgets::canvas::{Canvas, Circle, Context, Rectangle};
use ratatui::widgets::{Block, Paragraph};
use touch::Contact;

use crate::events::MacFinger;
use crate::model::{Model, Track};
use crate::report::traces_to_mm;

const TERMINAL_CELL_HEIGHT_TO_WIDTH: f64 = 2.0;
const DEFAULT_CONTACT_RADIUS_MM: f64 = 5.0;
const MIN_CONTACT_RADIUS_MM: f64 = 1.5;
const MAX_MAC_CONTACT_RADIUS_MM: f64 = 15.0;
const LABEL_OFFSET: f64 = 0.7;

/// Holds a width and a height in millimeters.
type SizeMm = (f64, f64);

/// Shrinks `area` to the pad's shape and centers it.
fn fit_aspect(area: Rect, (width_mm, height_mm): SizeMm) -> Rect {
    let cells_per_row = TERMINAL_CELL_HEIGHT_TO_WIDTH * width_mm / height_mm;
    let width = (f64::from(area.height) * cells_per_row).round() as u16;
    if width <= area.width {
        let x = area.x + (area.width - width) / 2;
        return Rect { x, width, ..area };
    }
    let height = (f64::from(area.width) / cells_per_row).round().max(1.0) as u16;
    let height = height.min(area.height);
    let y = area.y + (area.height - height) / 2;
    Rect { y, height, ..area }
}

/// Draws the outline and `paint`, in millimeters from bottom left.
fn draw_pad(f: &mut Frame, area: Rect, size: SizeMm, border: Color, paint: impl Fn(&mut Context)) {
    let (width, height) = size;
    let canvas = Canvas::default()
        .marker(Marker::Braille)
        .x_bounds([0.0, width])
        .y_bounds([0.0, height])
        .paint(|context| {
            context.draw(&Rectangle {
                x: 0.0,
                y: 0.0,
                width,
                height,
                color: border,
            });
            paint(context);
        });
    f.render_widget(canvas, fit_aspect(area, size));
}

/// Draws a circle with its label up and to the right.
fn draw_contact(context: &mut Context, circle: Circle, text: String) {
    context.draw(&circle);
    let offset = circle.radius * LABEL_OFFSET;
    let label = Span::styled(text, Style::new().fg(circle.color).bold());
    context.print(circle.x + offset, circle.y + offset, label);
}

fn pad_contact(context: &mut Context, contact: &Contact, track: Option<&Track>, height_mm: f64) {
    let pressure = contact.pressure.or(track.and_then(|t| t.pressure));
    let size = contact.size.or(track.and_then(|t| t.size));
    let radius = size
        .map(traces_to_mm)
        .map_or(DEFAULT_CONTACT_RADIUS_MM, |(w, h)| {
            (w.max(h) / 2.0).max(MIN_CONTACT_RADIUS_MM)
        });
    let color = if contact.confident {
        Color::Green
    } else {
        Color::Red
    };
    let label = match pressure {
        Some(p) => format!("{} p{p}", contact.id),
        None => contact.id.to_string(),
    };
    let circle = Circle {
        x: contact.x_mm.into(),
        y: height_mm - f64::from(contact.y_mm),
        radius,
        color,
    };
    draw_contact(context, circle, label);
}

pub fn pad(f: &mut Frame, area: Rect, m: &Model, now: Instant) {
    let live = !m.pad.stale(now);
    let contacts: &[Contact] = if live { &m.pad.frame.contacts } else { &[] };
    let click = live && m.pad.frame.button;
    let mut title = vec![Span::raw(format!(" pad: {} contact(s) ", contacts.len()))];
    if click {
        title.push(" CLICK ".white().on_red().bold());
    }
    let block = Block::bordered().title(Line::from(title));
    let inner = block.inner(area);
    f.render_widget(block, area);
    let border = if click { Color::Red } else { Color::DarkGray };
    let size = m.pad.decoder.pad_size_mm();
    draw_pad(f, inner, size, border, |context| {
        for contact in contacts {
            pad_contact(context, contact, m.pad.tracks.get(&contact.id), size.1);
        }
    });
}

fn mac_finger(context: &mut Context, finger: &MacFinger, (width, height): SizeMm) {
    let x = f64::from(finger.x) * width;
    // keep y unflipped because it grows upwards, unlike the pad's
    let y = f64::from(finger.y) * height;
    let radius = f64::from(finger.major) / 2.0;
    let radius = radius.clamp(MIN_CONTACT_RADIUS_MM, MAX_MAC_CONTACT_RADIUS_MM);
    let color = match finger.touching() {
        true => Color::Cyan,
        false => Color::DarkGray,
    };
    let label = format!("{} s{:.2}", finger.identifier, finger.size);
    let circle = Circle {
        x,
        y,
        radius,
        color,
    };
    draw_contact(context, circle, label);
}

pub fn mac(f: &mut Frame, area: Rect, m: &Model, now: Instant) {
    let fingers: &[MacFinger] = match m.mac.fresh(now) {
        true => &m.mac.fingers,
        false => &[],
    };
    let count = fingers.iter().filter(|f| f.touching()).count();
    let title = match m.mac.supported {
        true => format!(" macOS decodes: {count} contact(s) "),
        false => " macOS view (not available on this platform) ".to_string(),
    };
    let block = Block::bordered().title(title);
    let inner = block.inner(area);
    f.render_widget(block, area);
    if !m.mac.supported {
        return;
    }
    if !m.mac.listening() {
        let message = Paragraph::new(vec![
            Line::from("No Magic Trackpad 2 (family 129) found by MultitouchSupport."),
            Line::from("Is the bridge in macOS mode? Press m to rescan."),
        ])
        .style(Style::new().fg(Color::Yellow));
        f.render_widget(message, inner);
        return;
    }
    let size = m.pad.decoder.pad_size_mm();
    draw_pad(f, inner, size, Color::DarkGray, |context| {
        for finger in fingers {
            mac_finger(context, finger, size);
        }
    });
}
