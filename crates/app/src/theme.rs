//! The tokens of `docs/DESIGN.md`.

use gpui_kit::{
    App, Global, Pixels, Rgba, SharedString, WindowAppearance,
    component::{Theme, ThemeMode},
    px, rgb,
};

use crate::{layout, settings::Settings};

#[derive(Debug, Clone)]
pub struct Tokens {
    pub chrome: Rgba,
    pub pane: Rgba,
    pub raise: Rgba,
    pub hover: Rgba,
    /// Of the row that is selected in a list. `raise` cannot be seen on a light pane.
    pub chosen: Rgba,
    pub line: Rgba,
    pub focus: Rgba,
    pub ink: Rgba,
    pub ink2: Rgba,
    pub ink3: Rgba,
    pub run: Rgba,
    pub warn: Rgba,
    pub warn_bg: Rgba,
    pub bad: Rgba,
    pub bad_bg: Rgba,
    pub link: Rgba,
    /// Only for the logo.
    pub brand: Rgba,
    /// Only for logs.
    pub magenta: Rgba,
    pub cyan: Rgba,
    pub ui_font: SharedString,
    pub ui_size: Pixels,
    pub mono_font: SharedString,
    pub mono_size: Pixels,
}

impl Global for Tokens {}

impl Tokens {
    #[must_use]
    pub fn new(dark: bool) -> Self {
        let pick = |on_dark: u32, on_light: u32| rgb(if dark { on_dark } else { on_light });
        Self {
            chrome: pick(0x0f_1111, 0xec_efed),
            pane: pick(0x16_1818, 0xff_ffff),
            raise: pick(0x21_2424, 0xff_ffff),
            hover: pick(0x1b_1e1e, 0xe2_e6e4),
            chosen: pick(0x21_2424, 0xe9_edeb),
            line: pick(0x26_2929, 0xda_dfdc),
            brand: pick(0xc3_e34a, 0x1d_3528),
            focus: pick(0x5b_6260, 0x8d_9693),
            ink: pick(0xec_eeed, 0x17_1a19),
            ink2: pick(0xa0_a6a4, 0x56_5e5b),
            ink3: pick(0x86_8e8b, 0x62_6a67),
            run: pick(0x5f_c98b, 0x1c_8a4c),
            warn: pick(0xea_b054, 0x8f_5c00),
            warn_bg: pick(0x33_291a, 0xfb_eccd),
            bad: pick(0xf0_806f, 0xbb_3a28),
            bad_bg: pick(0x38_1f1c, 0xfb_e3df),
            link: pick(0x8a_b8ea, 0x1f_63a8),
            magenta: pick(0xc9_9be0, 0x8a_3fa8),
            cyan: pick(0x6c_c5cf, 0x14_7683),
            ui_font: ".SystemUIFont".into(),
            ui_size: px(13.),
            mono_font: "Menlo".into(),
            mono_size: px(12.),
        }
    }

    /// The Kit's own parts, such as tooltips and scrollbars, change with ours.
    pub fn follow(system: WindowAppearance, cx: &mut App) {
        let settings = Settings::of(cx);
        let dark = settings.theme.is_dark(system);
        let mode = if dark {
            ThemeMode::Dark
        } else {
            ThemeMode::Light
        };
        Theme::change(mode, None, cx);
        let mut tokens = Self::new(dark);
        tokens.ui_font = settings.ui_font.unwrap_or(tokens.ui_font);
        tokens.ui_size = px(settings.ui_size.into());
        tokens.mono_font = settings.mono_font.unwrap_or(tokens.mono_font);
        tokens.mono_size = px(settings.mono_size.into());
        Theme::update(cx, |theme| {
            theme.font_family = tokens.ui_font.clone();
            // All of `layout::sized` follows this one.
            theme.font_size = tokens.ui_size * (layout::KIT_TEXT / layout::TEXT);
            theme.mono_font_family = tokens.mono_font.clone();
        });
        cx.set_global(tokens);
    }

    /// Labels are a little smaller than the text.
    #[must_use]
    pub fn label_size(&self) -> Pixels {
        self.ui_size - px(1.)
    }

    #[must_use]
    pub fn of(cx: &App) -> Self {
        cx.try_global::<Self>()
            .cloned()
            .unwrap_or_else(|| Self::new(true))
    }
}
