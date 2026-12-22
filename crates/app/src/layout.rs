//! Sizes from `docs/DESIGN.md`, in logical pixels.

use engine::Port;
use gpui_kit::{Rems, rems};

/// The size of the interface's text that all sizes here are drawn for.
pub const TEXT: f32 = 13.;
/// What the kit draws at that size.
pub const KIT_TEXT: f32 = 16.;

/// A size that grows with the interface's text.
#[must_use]
pub fn sized(at_default: f32) -> Rems {
    rems(at_default / KIT_TEXT)
}

pub const SIDEBAR: f32 = 236.0;
pub const SIDEBAR_MIN: f32 = 200.0;
pub const SIDEBAR_MAX: f32 = 400.0;
/// What the sidebar always leaves for the content.
pub const CONTENT_MIN: f32 = 420.0;
pub const BAR: f32 = 46.0;
/// Room for the window's 3 buttons.
pub const TRAFFIC_LIGHTS: f32 = 78.0;

#[must_use]
pub fn sidebar_width(wanted: f32, window: f32) -> f32 {
    let most = SIDEBAR_MAX.min(window - CONTENT_MIN).max(SIDEBAR_MIN);
    // Also turns a broken saved value into a usable one.
    if wanted.is_finite() {
        wanted.clamp(SIDEBAR_MIN, most)
    } else {
        SIDEBAR
    }
}

pub const DETAILS: f32 = 288.;
/// Narrower lists leave the image out.
pub const SHOW_IMAGE: f32 = 860.;
/// And even narrower ones CPU and memory.
pub const SHOW_USAGE: f32 = 640.;

/// The ports that can be opened in a browser, each once.
#[must_use]
pub fn open_ports(ports: &[Port]) -> Vec<u16> {
    let mut open: Vec<u16> = ports
        .iter()
        .filter(|port| port.protocol == "tcp")
        .filter_map(|port| port.public)
        .collect();
    open.sort_unstable();
    open.dedup();
    open
}

#[must_use]
pub fn url(port: u16) -> String {
    format!("http://localhost:{port}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_sidebar_stays_in_its_limits() {
        assert_eq!(sidebar_width(236.0, 1200.0), 236.0);
        assert_eq!(sidebar_width(10.0, 1200.0), 200.0);
        assert_eq!(sidebar_width(900.0, 1200.0), 400.0);
        assert_eq!(sidebar_width(400.0, 700.0), 280.0);
        assert_eq!(sidebar_width(400.0, 500.0), 200.0);
        assert_eq!(sidebar_width(f32::NAN, 1200.0), 236.0);
    }
}
