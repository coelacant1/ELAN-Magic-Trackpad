//! Finds the pad, enables touchpad mode and caches its feature reports.

use embedded_hal_async::delay::DelayNs;
use embedded_hal_async::digital::Wait;
use embedded_hal_async::i2c::I2c;
use hid_descriptor::{Field, PtpLayout, ReportKind};
use i2c_hid::{I2cHid, ReportType};

use crate::config::{FeatureData, INPUT_MODE_TOUCHPAD, SWITCH_ON, padded};
use crate::{FEATURE_READ_LEN, Link, MAX_FEATURE};

const MAX_REPORT_DESCRIPTOR: usize = 1024;
/// Skips ELAN's firmware update reports, as named by fwupd's elantp plugin.
const ELAN_VENDOR_REPORTS: core::ops::RangeInclusive<u8> = 0x0B..=0x0D;
const GET_FEATURE_ATTEMPTS: usize = 3;
const GET_FEATURE_RETRY_MS: u32 = 1;

pub struct PadInfo {
    pub report_descriptor: heapless::Vec<u8, MAX_REPORT_DESCRIPTOR>,
    pub layout: PtpLayout,
    /// Locates the vendor pressure and size bytes, if the pad has them.
    pub extras: touch::Extras,
}

#[derive(Debug)]
pub enum InitError {
    I2c,
    ReportDescriptorTooLarge(u16),
    NotATouchpad,
    /// Names a feature report Windows requires that could not be cached.
    MissingFeature(u8),
}

impl<E> From<i2c_hid::Error<E>> for InitError {
    fn from(_: i2c_hid::Error<E>) -> Self {
        InitError::I2c
    }
}

/// Probes each address that answers; returns the parts if none suits.
pub async fn discover<I: I2c, P: Wait, D: DelayNs>(
    mut i2c: I,
    mut interrupt: P,
    mut delay: D,
    addresses: impl Iterator<Item = u8>,
) -> Result<I2cHid<I, P, D>, (I, P, D)> {
    for address in addresses {
        if !i2c_hid::ping(&mut i2c, address).await {
            continue;
        }
        log::info!("pad: device answers at 0x{address:02x}");
        let registers = i2c_hid::DEFAULT_DESCRIPTOR_REGISTERS;
        match I2cHid::probe(i2c, interrupt, delay, address, registers).await {
            Ok(pad) => return Ok(pad),
            Err(parts) => (i2c, interrupt, delay) = parts,
        }
    }
    Err((i2c, interrupt, delay))
}

pub async fn init<I: I2c, P: Wait, D: DelayNs>(
    pad: &mut I2cHid<I, P, D>,
    link: &Link,
) -> Result<PadInfo, InitError> {
    let descriptor = *pad.descriptor();
    log::info!(
        "pad: 0x{:02x} VID {:04x} PID {:04x} ver {:04x}, rdesc {} bytes, max input {}",
        pad.address(),
        descriptor.vendor_id,
        descriptor.product_id,
        descriptor.version_id,
        descriptor.report_desc_length,
        descriptor.max_input_length
    );
    pad.power_on_and_reset().await?;

    let length = descriptor.report_desc_length;
    let mut report_descriptor = heapless::Vec::new();
    if report_descriptor.resize(length.into(), 0).is_err() {
        return Err(InitError::ReportDescriptorTooLarge(length));
    }
    pad.read_report_descriptor(&mut report_descriptor).await?;
    let layout = hid_descriptor::parse(&report_descriptor).map_err(|_| InitError::NotATouchpad)?;
    if !layout.is_touchpad() {
        return Err(InitError::NotATouchpad);
    }
    link.configure(&layout);

    let mut setup = Setup {
        pad,
        layout: &layout,
    };
    setup.enable_touchpad_mode().await?;
    setup.cache_features(link).await?;

    let extras = touch::Extras::detect(&layout, descriptor.vendor_id);
    if extras.pressure.is_some() {
        log::info!("pad: vendor pressure/size bytes found in the touch report");
    }
    Ok(PadInfo {
        report_descriptor,
        layout,
        extras,
    })
}

struct Setup<'a, I, P, D> {
    pad: &'a mut I2cHid<I, P, D>,
    layout: &'a PtpLayout,
}

impl<I: I2c, P: Wait, D: DelayNs> Setup<'_, I, P, D> {
    /// Leaves mouse mode, which pads start in, and turns both switches on.
    async fn enable_touchpad_mode(&mut self) -> Result<(), InitError> {
        let (surface, button) = (self.layout.surface_switch, self.layout.button_switch);
        let is_apart = |button: &Field| surface.is_some_and(|s| s.report_id != button.report_id);
        let button_apart = button.filter(is_apart);
        let mode = [self.layout.input_mode];
        self.set_fields(&mode, INPUT_MODE_TOUCHPAD).await?;
        self.set_fields(&[surface, button], SWITCH_ON).await?;
        self.set_fields(&[button_apart], SWITCH_ON).await
    }

    /// Rewrites the first field's report with the `fields` in it set.
    async fn set_fields(&mut self, fields: &[Option<Field>], value: i32) -> Result<(), InitError> {
        let fields = fields.iter().flatten();
        let Some(first) = fields.clone().next() else {
            return Ok(());
        };
        let id = first.report_id;
        let len = self.layout.report_len(ReportKind::Feature, id);
        if len > MAX_FEATURE {
            return Ok(());
        }
        let current = self.get_feature(id, len).await;
        let mut data: FeatureData = padded(current.as_deref(), len);
        for field in fields.filter(|field| field.report_id == id) {
            field.set(&mut data, value);
        }
        self.pad.set_report(ReportType::Feature, id, &data).await?;
        Ok(())
    }

    /// Caches every feature report that fits, except ELAN's undeclared vendor reports.
    async fn cache_features(&mut self, link: &Link) -> Result<(), InitError> {
        let layout = self.layout;
        let known = [
            layout.input_mode,
            layout.contact_count_max,
            layout.pad_type,
            layout.surface_switch,
            layout.button_switch,
            layout.latency_mode,
            layout.cert_blob,
        ];
        let required = [layout.contact_count_max, layout.cert_blob];
        let holds = |fields: &[Option<Field>], id: u8| {
            let mut fields = fields.iter().flatten();
            fields.any(|field| field.report_id == id)
        };
        for id in self.layout.report_ids(ReportKind::Feature) {
            let len = self.layout.report_len(ReportKind::Feature, id);
            let is_vendor = ELAN_VENDOR_REPORTS.contains(&id) && !holds(&known, id);
            let is_readable = len <= MAX_FEATURE && !is_vendor;
            let data = match is_readable {
                true => self.get_feature(id, len).await,
                false => None,
            };
            if data.is_some_and(|data| link.cache_feature(id, &data)) {
                continue;
            }
            if holds(&required, id) {
                log::error!("pad: required feature {id} unreadable");
                return Err(InitError::MissingFeature(id));
            }
            if is_readable {
                log::warn!("pad: GET_REPORT feature {id} failed");
            }
        }
        Ok(())
    }

    async fn get_feature(&mut self, id: u8, len: usize) -> Option<FeatureData> {
        let mut buf = [0; FEATURE_READ_LEN];
        let buf = &mut buf[..len.min(MAX_FEATURE) + crate::GET_REPORT_OVERHEAD];
        for attempt in 1..=GET_FEATURE_ATTEMPTS {
            match self.pad.get_report(ReportType::Feature, id, buf).await {
                Ok([]) => log::debug!("pad: feature {id} empty (attempt {attempt})"),
                Ok(data) => return FeatureData::from_slice(data).ok(),
                Err(_) => log::debug!("pad: feature {id} GET failed (attempt {attempt})"),
            }
            self.pad.delay_ms(GET_FEATURE_RETRY_MS).await;
        }
        None
    }
}
