use crate::boot::BootRequest;
use crate::{HostOs, Variant};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Strategy {
    Fixed(Variant),
    /// Starts as `WindowsPtp`, which works on every host. A macOS host reboots it into
    /// `MacTrackpad` if enabled.
    Auto {
        mac_trackpad: bool,
    },
}

impl Strategy {
    /// Fixes the variant that a build feature names; detects macOS otherwise.
    pub const fn from_features(variant_ptp: bool, variant_mac: bool) -> Self {
        if variant_ptp {
            Strategy::Fixed(Variant::WindowsPtp)
        } else if variant_mac {
            Strategy::Fixed(Variant::MacTrackpad)
        } else {
            Strategy::Auto { mac_trackpad: true }
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Plan {
    pub variant: Variant,
    pub host: HostOs,
    pub detect_mac: bool,
}

/// A boot request takes precedence over the strategy and the remembered host. A remembered Mac
/// skips detection, because `MacTrackpad` falls back to `WindowsPtp` by itself if the
/// handshake never starts.
pub fn plan(
    strategy: Strategy,
    boot_request: Option<BootRequest>,
    remembered_host: Option<HostOs>,
) -> Plan {
    if let Some(BootRequest { variant, host }) = boot_request {
        return Plan {
            variant,
            host,
            detect_mac: false,
        };
    }
    let (variant, host, detect_mac) = match strategy {
        Strategy::Fixed(variant) => (variant, HostOs::Unknown, false),
        Strategy::Auto { mac_trackpad: true } if remembered_host == Some(HostOs::MacOs) => {
            (Variant::MacTrackpad, HostOs::MacOs, false)
        }
        Strategy::Auto { mac_trackpad } => (Variant::WindowsPtp, HostOs::Unknown, mac_trackpad),
    };
    Plan {
        variant,
        host,
        detect_mac,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const AUTO: Strategy = Strategy::Auto { mac_trackpad: true };
    const PTP_DETECTING: Plan = Plan {
        variant: Variant::WindowsPtp,
        host: HostOs::Unknown,
        detect_mac: true,
    };
    const MAC: Plan = Plan {
        variant: Variant::MacTrackpad,
        host: HostOs::MacOs,
        detect_mac: false,
    };

    #[test]
    fn auto_detects_unless_the_host_is_a_remembered_mac() {
        assert_eq!(plan(AUTO, None, None), PTP_DETECTING);
        assert_eq!(plan(AUTO, None, Some(HostOs::Windows)), PTP_DETECTING);
        assert_eq!(plan(AUTO, None, Some(HostOs::MacOs)), MAC);
        let without_mac = plan(
            Strategy::Auto {
                mac_trackpad: false,
            },
            None,
            Some(HostOs::MacOs),
        );
        assert_eq!(
            without_mac,
            Plan {
                detect_mac: false,
                ..PTP_DETECTING
            }
        );
    }

    #[test]
    fn boot_request_wins_and_stops_detection() {
        let mac = BootRequest {
            variant: Variant::MacTrackpad,
            host: HostOs::MacOs,
        };
        assert_eq!(plan(AUTO, Some(mac), None), MAC);
        let fallback = BootRequest {
            variant: Variant::WindowsPtp,
            host: HostOs::MacOs,
        };
        let after_fallback = plan(AUTO, Some(fallback), Some(HostOs::MacOs));
        assert_eq!(
            (after_fallback.variant, after_fallback.detect_mac),
            (Variant::WindowsPtp, false)
        );
    }
}
