use super::*;

fn line(text: &str) -> Event {
    Event::Line(format!("[ 1.0 INFO  pad_service] {text}"))
}

/// Feeds a clicking two-finger frame whose second contact is a palm.
fn two_fingers(model: &mut Model, now: Instant) {
    model.handle(line("raw +0000: 04 03 4d 0b 26 03 4e e6 02 81 26 77"), now);
    model.handle(line("raw +0000: 04 12 ef 05 9c 0a 4e e6 00 81 15 ff"), now);
}

fn mac_frame(fingers: usize) -> Event {
    let finger = MacFinger {
        state: 4,
        ..MacFinger::default()
    };
    Event::MacFrame(MacFrame {
        frame: 7,
        family: OUR_FAMILY,
        device_id: 1,
        ts: 0.0,
        fingers: vec![finger; fingers],
    })
}

fn state_of(model: &Model, label: &str) -> Check {
    let list = model.checklist();
    list.iter().find(|(name, _)| name == label).unwrap().1
}

#[test]
fn checklist_follows_reports() {
    let mut model = Model::new(false);
    let now = Instant::now();
    two_fingers(&mut model, now);
    model.handle(line("pad: hello"), now);
    let pad = &model.pad;
    assert_eq!((pad.reports_total, pad.frames_total), (2, 1));
    assert_eq!((pad.max_contacts, pad.clicks), (2, 1));
    assert_eq!(pad.pressure_range, Some((0x26, 0x26)));
    assert_eq!(pad.tracks[&0].pressure, Some(0x26));
    assert_eq!(pad.tracks[&1].pressure, None);
    assert_eq!(model.log.len(), 1);
    let summary = model.summary(1.0);
    assert!(summary.contains("[PASS] pad reports arriving"));
    assert!(summary.contains("[----] 1 finger at once"));
    assert!(summary.contains("[PASS] palm (non-confident) seen"));
    assert!(summary.contains("[n/a ] macOS receiving frames"));
}

#[test]
fn compares_macos_with_fresh_pad_frames_only() {
    let mut model = Model::new(true);
    let now = Instant::now();
    two_fingers(&mut model, now);
    model.handle(mac_frame(2), now);
    // one confident finger also counts because macOS may drop the palm
    model.handle(mac_frame(1), now);
    model.handle(mac_frame(3), now);
    model.handle(mac_frame(2), now + STALE_AFTER * 2);
    assert_eq!((model.mac.matched, model.mac.compared), (2, 3));
    assert_eq!(model.mac.max_contacts, 3);
    assert_eq!(state_of(&model, "macOS count = pad count"), Check::Pass);
}

#[test]
fn pause_ignores_input_and_reset_keeps_the_log() {
    let mut model = Model::new(true);
    let now = Instant::now();
    model.handle(line("pad: hello"), now);
    model.paused = true;
    two_fingers(&mut model, now);
    assert_eq!(model.pad.reports_total, 0);
    model.paused = false;
    two_fingers(&mut model, now);
    model.cursor_sample((0.0, 0.0));
    model.cursor_sample((10.0, 0.0));
    model.reset();
    assert_eq!((model.pad.reports_total, model.log.len()), (0, 1));
    assert_eq!(state_of(&model, "cursor moved"), Check::Pending);
}

#[test]
fn long_runs_stay_bounded() {
    let mut model = Model::new(false);
    let now = Instant::now();
    for _ in 0..MAX_RATE_SAMPLES + LOG_LINES {
        model.handle(line("pad: hello"), now);
        two_fingers(&mut model, now);
    }
    assert_eq!(model.log.len(), LOG_LINES);
    assert!(model.pad.report_rate.times.len() <= MAX_RATE_SAMPLES);
}
