//! The feature reports that the multitouch driver of macOS reads during setup.
//!
//! The values are the ones VoodooInput serves, which macOS 10.10 to 26 accept. Each reply
//! starts with its report ID:
//!
//! | ID | Reply |
//! |---|---|
//! | 0x00 | `00 01` |
//! | 0x01 | Length of another report: `01 <id> 00 <payload length> 00` |
//! | 0x02 | Mode byte, as the host last wrote it (1: multitouch reports on) |
//! | 0xD1 | Family ID 129 |
//! | 0xD3 | Sensor grid: 22 rows by 30 columns |
//! | 0xD0 | 16 fixed bytes |
//! | 0xA1 | Byte 5 is 0xFE as on the real device (VoodooInput sends 0xFC) |
//! | 0xD9 | Surface width and height as `u32` in 0.01 mm, then 8 fixed bytes |
//! | 0x7F | Critical errors: none |
//! | 0xC8 | `C8 08` |
//! | 0xDB | Device record: the reports above joined, each after a 2-byte tag |
//!
//! The host writes `01 <id>` to report 0x01 and then reads that report. The reply gives the
//! length of report `id` without its ID byte. Only the reports of the device record, the
//! device record itself and 0xC8 answer a length query.

const LENGTH_QUERY: u8 = 0x01;
const MODE: u8 = 0x02;
const SURFACE: u8 = 0xD9;
const DEVICE_RECORD: u8 = 0xDB;
const LENGTH_QUERYABLE: [u8; 8] = [DEVICE_RECORD, 0xD1, 0xD3, 0xD0, 0xA1, SURFACE, 0x7F, 0xC8];
const MULTITOUCH_ON: u8 = 0x01;
/// Counts the device record's bytes, the longest reply, with its report ID.
const MAX_REPLY_LEN: usize = 72;
const HUNDREDTHS_PER_MM: f32 = 100.0;

const ZERO: &[u8] = &[0x00, 0x01];
const FAMILY: &[u8] = &[0xD1, 0x81];
const SENSOR_GRID: &[u8] = &[
    0xD3, 0x01, 0x16, 0x1E, 0x03, 0x95, 0x00, 0x14, 0x1E, 0x62, 0x05, 0x00, 0x00,
];
const REPORT_D0: &[u8] = &[
    0xD0, 0x02, 0x01, 0x00, 0x14, 0x01, 0x00, 0x1E, 0x00, 0x02, 0x14, 0x02, 0x01, 0x0E, 0x02, 0x00,
];
const REPORT_A1: &[u8] = &[0xA1, 0x00, 0x00, 0x05, 0x00, 0xFE, 0x01];
const SURFACE_TAIL: [u8; 8] = [0x44, 0xE3, 0x52, 0xFF, 0xBD, 0x1E, 0xE4, 0x26];
const CRITICAL_ERRORS: &[u8] = &[0x7F, 0x00, 0x00, 0x00, 0x00];
const REPORT_C8: &[u8] = &[0xC8, 0x08];
const DEVICE_RECORD_HEAD: &[u8] = &[DEVICE_RECORD, 0x01, 0x02, 0x00];
const SENSOR_GRID_TAG: &[u8] = &[0x0D, 0x00];
const REPORT_D0_TAG: &[u8] = &[0x10, 0x00];
const REPORT_A1_TAG: &[u8] = &[0x07, 0x00];
const SURFACE_TAG: &[u8] = &[0x11, 0x00];

/// The pad's size in 0.01 mm.
#[derive(Clone, Copy, Debug)]
pub struct Surface {
    pub width: u16,
    pub height: u16,
}

impl Surface {
    /// Saturates at 655.35 mm.
    pub(crate) fn from_mm(width_mm: f32, height_mm: f32) -> Self {
        Self {
            width: (width_mm * HUNDREDTHS_PER_MM) as u16,
            height: (height_mm * HUNDREDTHS_PER_MM) as u16,
        }
    }

    fn report(self) -> [u8; 17] {
        let [width_low, width_high] = self.width.to_le_bytes();
        let [height_low, height_high] = self.height.to_le_bytes();
        let head = [
            SURFACE,
            width_low,
            width_high,
            0,
            0,
            height_low,
            height_high,
            0,
            0,
        ];
        let mut report = [0; 17];
        report[..head.len()].copy_from_slice(&head);
        report[head.len()..].copy_from_slice(&SURFACE_TAIL);
        report
    }
}

pub struct Features {
    surface: Surface,
    length_query: Option<u8>,
    mode: u8,
}

impl Features {
    pub fn new(surface: Surface) -> Self {
        Self {
            surface,
            length_query: None,
            mode: MULTITOUCH_ON,
        }
    }

    /// Takes a report the host wrote; `data` starts with the report ID.
    pub(crate) fn set(&mut self, id: u8, data: &[u8]) {
        let value = data.get(1).copied();
        match id {
            LENGTH_QUERY => self.length_query = value,
            MODE => self.mode = value.unwrap_or(self.mode),
            _ => {}
        }
    }

    /// Fills `buf` with a report, report ID first, and returns its length.
    pub fn get(&self, id: u8, buf: &mut [u8]) -> Option<usize> {
        let mut reply = [0; MAX_REPLY_LEN];
        let len = match id {
            LENGTH_QUERY => self.length_reply(&mut reply)?,
            _ => self.reply(id, &mut reply)?,
        };
        buf.get_mut(..len)?.copy_from_slice(&reply[..len]);
        Some(len)
    }

    fn length_reply(&self, reply: &mut [u8; MAX_REPLY_LEN]) -> Option<usize> {
        let id = self
            .length_query
            .filter(|id| LENGTH_QUERYABLE.contains(id))?;
        let payload_len = self.reply(id, &mut [0; MAX_REPLY_LEN])? - 1;
        let answer = [LENGTH_QUERY, id, 0x00, payload_len as u8, 0x00];
        reply[..answer.len()].copy_from_slice(&answer);
        Some(answer.len())
    }

    fn reply(&self, id: u8, reply: &mut [u8; MAX_REPLY_LEN]) -> Option<usize> {
        let surface = self.surface.report();
        let mode = [MODE, self.mode];
        let parts: &[&[u8]] = match id {
            0x00 => &[ZERO],
            MODE => &[&mode],
            0xD1 => &[FAMILY],
            0xD3 => &[SENSOR_GRID],
            0xD0 => &[REPORT_D0],
            0xA1 => &[REPORT_A1],
            SURFACE => &[&surface],
            0x7F => &[CRITICAL_ERRORS],
            0xC8 => &[REPORT_C8],
            DEVICE_RECORD => &[
                DEVICE_RECORD_HEAD,
                FAMILY,
                SENSOR_GRID_TAG,
                SENSOR_GRID,
                REPORT_D0_TAG,
                REPORT_D0,
                REPORT_A1_TAG,
                REPORT_A1,
                SURFACE_TAG,
                &surface,
                CRITICAL_ERRORS,
            ],
            _ => return None,
        };
        let mut len = 0;
        for part in parts {
            reply[len..len + part.len()].copy_from_slice(part);
            len += part.len();
        }
        Some(len)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SURFACE_156_BY_110_MM: Surface = Surface {
        width: 15600,
        height: 11040,
    };

    #[test]
    fn length_query_answers_the_payload_length_of_each_report() {
        let mut features = Features::new(SURFACE_156_BY_110_MM);
        let mut buf = [0; 80];
        let lens = [
            (0xDB, 71),
            (0xD1, 1),
            (0xD3, 12),
            (0xD0, 15),
            (0xA1, 6),
            (0xD9, 16),
            (0x7F, 4),
            (0xC8, 1),
        ];
        for (id, payload_len) in lens {
            features.set(LENGTH_QUERY, &[LENGTH_QUERY, id]);
            assert_eq!(features.get(LENGTH_QUERY, &mut buf), Some(5));
            assert_eq!(buf[..5], [LENGTH_QUERY, id, 0, payload_len, 0]);
            assert_eq!(
                features.get(id, &mut buf),
                Some(usize::from(payload_len) + 1)
            );
        }
        features.set(LENGTH_QUERY, &[LENGTH_QUERY, MODE]);
        assert_eq!(features.get(LENGTH_QUERY, &mut buf), None);
    }

    #[test]
    fn surface_and_mode_reports_carry_the_pad_size_and_the_host_mode() {
        let mut features = Features::new(SURFACE_156_BY_110_MM);
        let mut buf = [0; 80];
        assert_eq!(features.get(SURFACE, &mut buf), Some(17));
        assert_eq!(buf[..9], [SURFACE, 0xF0, 0x3C, 0, 0, 0x20, 0x2B, 0, 0]);
        assert_eq!(features.get(SURFACE, &mut buf[..16]), None, "short buffer");

        assert_eq!(features.get(MODE, &mut buf), Some(2));
        assert_eq!(buf[..2], [MODE, MULTITOUCH_ON]);
        features.set(MODE, &[MODE, 0]);
        features.set(MODE, &[MODE]);
        features.get(MODE, &mut buf);
        assert_eq!(
            buf[..2],
            [MODE, 0],
            "a write without a value changes nothing"
        );
    }
}
