//! The feature report cache and the Precision Touchpad configuration fields in it.

use hid_descriptor::{Field, PtpLayout, ReportKind};

use crate::MAX_FEATURE;

pub(crate) const INPUT_MODE_TOUCHPAD: i32 = 3;
pub(crate) const SWITCH_ON: i32 = 1;
const LATENCY_NORMAL: i32 = 0;
const LATENCY_HIGH: i32 = 1;
const MAX_CACHED_FEATURES: usize = 12;
/// Refuses longer configuration reports because the pad's are 2 bytes.
const MAX_CONFIG_REPORT: usize = 32;
const CONFIG_FIELDS: usize = 4;

pub(crate) type FeatureData = heapless::Vec<u8, MAX_FEATURE>;
pub(crate) type ConfigReport = heapless::Vec<u8, MAX_CONFIG_REPORT>;
/// Lists report IDs with the payload to send, one entry per report.
pub(crate) type ConfigWrites = heapless::Vec<(u8, ConfigReport), CONFIG_FIELDS>;

/// Returns false when `entries` is full and holds no `id` to replace.
fn upsert<T, const N: usize>(entries: &mut heapless::Vec<(u8, T), N>, id: u8, value: T) -> bool {
    match entries.iter_mut().find(|(entry_id, _)| *entry_id == id) {
        Some((_, stored)) => *stored = value,
        None => return entries.push((id, value)).is_ok(),
    }
    true
}

/// Copies `src` into `len` zeroed bytes, capped at the capacity.
pub(crate) fn padded<const N: usize>(src: Option<&[u8]>, len: usize) -> heapless::Vec<u8, N> {
    let src = src.unwrap_or_default();
    let byte = |at| src.get(at).copied().unwrap_or(0);
    (0..len.min(N)).map(byte).collect()
}

#[derive(Clone, Copy)]
struct ConfigField {
    field: Field,
    report_len: usize,
}

impl ConfigField {
    fn is_in(&self, report_id: u8) -> bool {
        self.field.report_id == report_id
    }
}

#[derive(Clone, Copy)]
struct Config {
    input_mode: Option<ConfigField>,
    surface_switch: Option<ConfigField>,
    button_switch: Option<ConfigField>,
    latency_mode: Option<ConfigField>,
}

impl Config {
    const fn new() -> Self {
        Self {
            input_mode: None,
            surface_switch: None,
            button_switch: None,
            latency_mode: None,
        }
    }

    fn from_layout(layout: &PtpLayout) -> Self {
        let config = |field: Option<Field>| {
            let field = field?;
            let report_len = layout.report_len(ReportKind::Feature, field.report_id);
            let is_writable = (1..=MAX_CONFIG_REPORT).contains(&report_len);
            is_writable.then_some(ConfigField { field, report_len })
        };
        Self {
            input_mode: config(layout.input_mode),
            surface_switch: config(layout.surface_switch),
            button_switch: config(layout.button_switch),
            latency_mode: config(layout.latency_mode),
        }
    }

    fn fields(&self) -> impl Iterator<Item = ConfigField> + use<> {
        let fields = [
            self.input_mode,
            self.surface_switch,
            self.button_switch,
            self.latency_mode,
        ];
        fields.into_iter().flatten()
    }

    /// Sets the fields of report `id` that a reset pad loses to their initial values.
    ///
    /// Returns false for a report with no such field, because the latency mode's
    /// power-on value is already right.
    fn apply_initial(&self, id: u8, data: &mut [u8]) -> bool {
        let initial = [
            (self.surface_switch, SWITCH_ON),
            (self.button_switch, SWITCH_ON),
            (self.input_mode, INPUT_MODE_TOUCHPAD),
        ];
        let mut is_applied = false;
        for (config, value) in initial {
            if let Some(config) = config.filter(|config| config.is_in(id)) {
                config.field.set(data, value);
                is_applied = true;
            }
        }
        is_applied
    }
}

/// Caches the pad's feature reports as last read or written.
pub(crate) struct Features {
    config: Config,
    cache: heapless::Vec<(u8, FeatureData), MAX_CACHED_FEATURES>,
}

impl Features {
    pub(crate) const fn new() -> Self {
        Self {
            config: Config::new(),
            cache: heapless::Vec::new(),
        }
    }

    pub(crate) fn configure(&mut self, layout: &PtpLayout) {
        self.config = Config::from_layout(layout);
    }

    /// Returns the report without its ID.
    pub(crate) fn get(&self, id: u8) -> Option<&[u8]> {
        let (_, data) = self.cache.iter().find(|(cached_id, _)| *cached_id == id)?;
        Some(data)
    }

    /// Returns false, and logs it, when the cache is full.
    pub(crate) fn set(&mut self, id: u8, data: &[u8]) -> bool {
        let data = padded(Some(data), data.len());
        let is_stored = upsert(&mut self.cache, id, data);
        if !is_stored {
            log::warn!("pad: feature cache full, not caching feature {id}");
        }
        is_stored
    }

    /// Accepts only a configuration report at its exact length.
    ///
    /// Everything else is refused, notably ELAN's firmware update reports 0x0B to 0x0D.
    pub(crate) fn host_write(&mut self, id: u8, data: &[u8]) -> Option<ConfigReport> {
        let mut fields = self.config.fields();
        fields.find(|config| config.is_in(id) && config.report_len == data.len())?;
        self.set(id, data);
        Some(padded(Some(data), data.len()))
    }

    /// Returns nothing if the pad has no latency mode.
    pub(crate) fn latency_write(&mut self, high: bool) -> Option<(u8, ConfigReport)> {
        let value = if high { LATENCY_HIGH } else { LATENCY_NORMAL };
        Some(self.update(self.config.latency_mode?, value))
    }

    /// Restores what a new host expects, with the switches on and normal latency.
    /// Leaves the input mode as the host set it.
    pub(crate) fn host_reset_writes(&mut self) -> ConfigWrites {
        let defaults = [
            (self.config.surface_switch, SWITCH_ON),
            (self.config.button_switch, SWITCH_ON),
            (self.config.latency_mode, LATENCY_NORMAL),
        ];
        let mut writes = ConfigWrites::new();
        for (config, value) in defaults {
            let Some(config) = config else { continue };
            let (id, data) = self.update(config, value);
            // ignore the result because there's room for an entry per field
            let _ = upsert(&mut writes, id, data);
        }
        writes
    }

    /// Returns the host's last configuration with the input mode forced to touchpad.
    ///
    /// A report missing from the cache gets its initial values.
    pub(crate) fn restore_writes(&mut self) -> ConfigWrites {
        let mut writes = ConfigWrites::new();
        for config in self.config.fields() {
            let id = config.field.report_id;
            if writes.iter().any(|(written_id, _)| *written_id == id) {
                continue;
            }
            let cached = self.get(id);
            let is_cached = cached.is_some();
            let mut data: ConfigReport = padded(cached, config.report_len);
            if !is_cached {
                if !self.config.apply_initial(id, &mut data) {
                    continue;
                }
            } else if let Some(mode) = self.config.input_mode.filter(|mode| mode.is_in(id)) {
                mode.field.set(&mut data, INPUT_MODE_TOUCHPAD);
            }
            self.set(id, &data);
            // ignore the result because there's room for an entry per field
            let _ = writes.push((id, data));
        }
        writes
    }

    fn update(&mut self, config: ConfigField, value: i32) -> (u8, ConfigReport) {
        let id = config.field.report_id;
        let mut data: ConfigReport = padded(self.get(id), config.report_len);
        config.field.set(&mut data, value);
        self.set(id, &data);
        (id, data)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn full_cache_refuses_only_new_reports() {
        let mut features = Features::new();
        for id in 0..MAX_CACHED_FEATURES as u8 {
            assert!(features.set(id, &[id]));
        }
        assert!(!features.set(u8::MAX, &[1]));
        assert!(features.set(0, &[9]));
        assert_eq!(features.get(0), Some(&[9][..]));
    }
}
