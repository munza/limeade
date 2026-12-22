//! Sizes from `docs/DESIGN.md`, in logical pixels.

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
