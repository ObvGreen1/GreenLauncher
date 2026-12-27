//! Theme palettes. `dark` is the true-black OLED theme; `graphite` keeps the
//! original dim-gray dark look, and `light` is the daylight theme.

use eframe::egui::{self, Color32, FontData, FontDefinitions, FontFamily, Rounding, Shadow, Stroke};

pub struct Palette {
    pub background: Color32,
    pub panel: Color32,
    pub field: Color32,
    pub hover: Color32,
    pub text: Color32,
    pub muted: Color32,
    pub border: Color32,
    /// Brand / primary action colour.
    pub accent: Color32,
    /// Text placed on top of `accent`.
    pub ink: Color32,
    pub danger: Color32,
    pub warn: Color32,
}

pub fn palette(theme: &str) -> Palette {
    let c = Color32::from_rgb;
    match theme {
        "light" => Palette {
            background: c(0xff, 0xff, 0xff),
            panel: c(0xf6, 0xf8, 0xf6),
            field: c(0xec, 0xef, 0xec),
            hover: c(0xd8, 0xde, 0xd8),
            text: c(0x1b, 0x21, 0x1d),
            muted: c(0x64, 0x70, 0x65),
            border: c(0xd4, 0xdb, 0xd4),
            accent: c(0x2e, 0x7d, 0x4f),
            ink: c(0xff, 0xff, 0xff),
            danger: c(0xc5, 0x35, 0x3b),
            warn: c(0xb2, 0x6a, 0x00),
        },
        "graphite" => Palette {
            background: c(0x1e, 0x1f, 0x22),
            panel: c(0x16, 0x17, 0x19),
            field: c(0x2b, 0x2d, 0x31),
            hover: c(0x4d, 0x50, 0x58),
            text: c(0xe6, 0xe6, 0xe6),
            muted: c(0x94, 0x9b, 0xa4),
            border: c(0x2b, 0x2d, 0x31),
            accent: c(0x3b, 0xa5, 0x5d),
            ink: c(0xff, 0xff, 0xff),
            danger: c(0xda, 0x37, 0x3c),
            warn: c(0xe0, 0xa4, 0x4a),
        },
        // OLED: almost every pixel stays unlit. Surfaces only appear where
        // there is something to interact with, and separation is a hairline.
        _ => Palette {
            background: c(0x00, 0x00, 0x00),
            panel: c(0x00, 0x00, 0x00),
            field: c(0x0b, 0x0c, 0x0d),
            hover: c(0x17, 0x1a, 0x18),
            text: c(0xf2, 0xf4, 0xf3),
            muted: c(0x8b, 0x94, 0x8c),
            border: c(0x1c, 0x21, 0x1d),
            accent: c(0x7f, 0xc2, 0x42),
            ink: c(0x08, 0x12, 0x0a),
            danger: c(0xff, 0x5c, 0x5c),
            warn: c(0xe8, 0xb4, 0x4a),
        },
    }
}

pub fn apply(ctx: &egui::Context, theme: &str) {
    let p = palette(theme);
    let light = theme == "light";
    ctx.set_theme(if light { egui::Theme::Light } else { egui::Theme::Dark });
    let mut v = if light { egui::Visuals::light() } else { egui::Visuals::dark() };

    v.override_text_color = Some(p.text);
    v.panel_fill = p.background;
    v.window_fill = p.background;
    v.window_stroke = Stroke::new(1.0_f32,p.border);
    v.window_rounding = Rounding::same(10.0);
    v.window_shadow = Shadow::NONE;
    v.popup_shadow = Shadow::NONE;
    v.window_highlight_topmost = false;

    v.extreme_bg_color = p.field;
    v.faint_bg_color = p.panel;
    v.code_bg_color = p.field;
    v.hyperlink_color = p.accent;
    v.warn_fg_color = p.warn;
    v.error_fg_color = p.danger;
    v.selection.bg_fill = p.accent.gamma_multiply(0.32);
    v.selection.stroke = Stroke::new(1.0_f32,p.accent);

    for w in [&mut v.widgets.inactive, &mut v.widgets.hovered, &mut v.widgets.active, &mut v.widgets.open] {
        w.rounding = Rounding::same(7.0);
        // Buttons are invisible at rest on an OLED panel and only light up on
        // hover. `bg_fill` must never be transparent; `weak_bg_fill` may be.
        // Only checkboxes, radios and sliders use this, so their boxes stay visible.
        w.bg_fill = p.muted.gamma_multiply(0.35);
        w.weak_bg_fill = Color32::TRANSPARENT;
        w.bg_stroke = Stroke::NONE;
        w.fg_stroke = Stroke::new(1.0_f32, p.text);
    }
    v.widgets.hovered.weak_bg_fill = p.hover;
    v.widgets.active.weak_bg_fill = p.hover;
    v.widgets.hovered.bg_stroke = Stroke::NONE;
    v.widgets.active.bg_stroke = Stroke::NONE;
    v.widgets.open.weak_bg_fill = p.hover;

    v.widgets.noninteractive.bg_fill = p.panel;
    // Disabled widgets fade towards this colour, so it must not be transparent.
    v.widgets.noninteractive.weak_bg_fill = p.background;
    v.widgets.noninteractive.bg_stroke = Stroke::new(1.0_f32, p.border);
    v.widgets.noninteractive.fg_stroke = Stroke::new(1.0_f32, p.muted);

    v.button_frame = true;
    ctx.set_visuals(v);
    ctx.style_mut(|s| {
        s.spacing.button_padding = egui::vec2(14.0, 8.0);
        s.spacing.item_spacing = egui::vec2(10.0, 8.0);
        s.spacing.window_margin = egui::Margin::same(18.0);
    });
}

/// Segoe UI and Consolas, as in the Java UI. egui's own fonts remain as fallback.
pub fn load_fonts(ctx: &egui::Context) {
    let mut fonts = FontDefinitions::default();
    for (family, name, path) in [
        (FontFamily::Proportional, "segoe", r"C:\Windows\Fonts\segoeui.ttf"),
        (FontFamily::Monospace, "consolas", r"C:\Windows\Fonts\consola.ttf"),
    ] {
        if let Ok(bytes) = std::fs::read(path) {
            fonts.font_data.insert(name.into(), FontData::from_owned(bytes));
            fonts.families.entry(family).or_default().insert(0, name.into());
        }
    }
    ctx.set_fonts(fonts);
}
