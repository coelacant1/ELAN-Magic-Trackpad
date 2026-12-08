//! What a Magic Trackpad 2 declares over Bluetooth.
//!
//! macOS's Bluetooth HID layer cuts every report to the length the descriptor declares, unlike
//! USB. The USB descriptor declares report 0x02 as an 8-byte mouse report, which is shorter
//! than a multitouch report. It also declares no feature report at all, so the driver's setup
//! queries came back as bare report IDs. So the padding after the mouse grows to the longest
//! report. A vendor collection also declares each feature at its reply length.

use pad_service::MAX_FEATURE;
use personality_magic_trackpad::{
    ACTUATOR_REPORT_DESCRIPTOR, DEVICE_MANAGEMENT_REPORT_DESCRIPTOR, Features, MAX_REPORT_LEN,
    MULTITOUCH_REPORT_DESCRIPTOR, Surface,
};

use crate::table::{HidService, MAX_INPUT_LEN};

const TOUCH_REPORT: u8 = 0x02;
const BATTERY_REPORT: u8 = 0x90;
const BATTERY_LEN: usize = 2;
const ACTUATOR_OUTPUT_REPORT: u8 = 0x53;
/// Covers any write of macOS's actuator driver, which is ignored.
const ACTUATOR_FEATURE_LEN: usize = 63;
/// Lists what macOS's driver uses, and 0xF1, which Linux's hid-magicmouse writes.
const FEATURE_IDS: [u8; 12] = [
    0x00, 0x01, 0x02, 0xDB, 0xD1, 0xD3, 0xD0, 0xA1, 0xD9, 0x7F, 0xC8, 0xF1,
];
/// Gives lengths that no reply provides (length query, Linux's enable).
const FIXED_LENS: [(u8, u8); 2] = [(0x01, 4), (0xF1, 2)];

pub(crate) const DEVICE_MANAGEMENT: HidService<'static> = HidService {
    map: DEVICE_MANAGEMENT_REPORT_DESCRIPTOR,
    inputs: &[(BATTERY_REPORT, BATTERY_LEN)],
    features: &[],
    output: None,
};

pub(crate) const MULTITOUCH_INPUTS: [(u8, usize); 1] = [(TOUCH_REPORT, MAX_INPUT_LEN)];

pub(crate) const ACTUATOR: HidService<'static> = HidService {
    map: ACTUATOR_REPORT_DESCRIPTOR,
    inputs: &[],
    features: &[(0x22, ACTUATOR_FEATURE_LEN), (0x23, ACTUATOR_FEATURE_LEN)],
    output: Some(ACTUATOR_OUTPUT_REPORT),
};

pub(crate) type FeatureLens = heapless::Vec<(u8, u8), { FEATURE_IDS.len() }>;

/// Lists (report ID, payload length) of each multitouch feature.
pub(crate) fn features() -> FeatureLens {
    // no length here depends on the surface
    let replies = Features::new(Surface {
        width: 0,
        height: 0,
    });
    let mut buf = [0u8; MAX_FEATURE];
    let features = FEATURE_IDS.iter().map(|&id| {
        let fixed = FIXED_LENS.iter().find(|(fixed_id, _)| *fixed_id == id);
        fixed.copied().unwrap_or_else(|| {
            let payload_len = replies.get(id, &mut buf).map_or(0, |len| len - 1);
            (id, payload_len as u8)
        })
    });
    features.collect()
}

/// Builds the multitouch report map into `map`.
pub(crate) fn report_map<const N: usize>(
    map: &'static mut heapless::Vec<u8, N>,
    features: &[(u8, u8)],
) -> Result<&'static [u8], &'static str> {
    // report count 4, size 8, constant: padding after X and Y
    const PADDING: [u8; 6] = [0x95, 0x04, 0x75, 0x08, 0x81, 0x01];
    // report ID, buttons, X, Y
    const BEFORE_PADDING: usize = 4;
    // vendor page FF00, usage 0x0C, application collection, of bytes
    const FEATURE_COLLECTION: [u8; 14] = [
        0x06, 0x00, 0xFF, 0x09, 0x0C, 0xA1, 0x01, 0x15, 0x00, 0x26, 0xFF, 0x00, 0x75, 0x08,
    ];
    const END_COLLECTION: u8 = 0xC0;
    // ID 0 means no ID, so a descriptor cannot declare it
    const UNDECLARABLE: u8 = 0x00;

    let too_large = |_| "multitouch report map too large";
    map.extend_from_slice(MULTITOUCH_REPORT_DESCRIPTOR)
        .map_err(too_large)?;
    let at = map
        .windows(PADDING.len())
        .position(|window| window == PADDING)
        .ok_or("multitouch padding not found")?;
    map[at + 1] =
        u8::try_from(MAX_REPORT_LEN - BEFORE_PADDING).map_err(|_| "multitouch report too long")?;
    map.extend_from_slice(&FEATURE_COLLECTION)
        .map_err(too_large)?;
    for &(id, len) in features.iter().filter(|(id, _)| *id != UNDECLARABLE) {
        // report ID, report count, usage 0x0C, feature (data, variable, absolute)
        map.extend_from_slice(&[0x85, id, 0x95, len, 0x09, 0x0C, 0xB1, 0x02])
            .map_err(too_large)?;
    }
    map.extend_from_slice(&[END_COLLECTION])
        .map_err(too_large)?;
    Ok(map)
}
