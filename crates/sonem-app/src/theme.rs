//! Colours, fonts and egui styling for the light and the dark look.

use eframe::egui::{self, Color32, FontData, FontDefinitions, FontFamily, FontId, Rounding, Stroke, Theme, Vec2};

#[derive(Clone, Copy)]
pub struct Pal {
    pub dark: bool,
    pub bg: Color32,
    /// Shadow and highlight of raised surfaces.
    pub lo: Color32,
    pub hi: Color32,
    /// Pressed-in surfaces.
    pub well: Color32,
    pub well_lo: Color32,
    pub well_hi: Color32,
    pub text: Color32,
    pub muted: Color32,
    pub icon: Color32,
    pub blue: Color32,
    pub white_key: Color32,
    pub black_key: Color32,
    pub wave: Color32,
    pub wave_sel: Color32,
}

const fn c(v: u32) -> Color32 {
    Color32::from_rgb((v >> 16) as u8, (v >> 8) as u8, v as u8)
}

const LIGHT: Pal = Pal {
    dark: false,
    bg: c(0xe8edf5),
    lo: c(0xc3ccdb),
    hi: c(0xffffff),
    well: c(0xe2e8f2),
    well_lo: c(0xc6cfde),
    well_hi: c(0xfbfdff),
    text: c(0x27364f),
    muted: c(0x5f6e88),
    icon: c(0x5b6b87),
    blue: c(0x3a76ee),
    white_key: c(0xf7f9fd),
    black_key: c(0x3a4a66),
    wave: c(0xa9b7cd),
    wave_sel: c(0x9fbdf5),
};

const DARK: Pal = Pal {
    dark: true,
    bg: c(0x252c3a),
    lo: c(0x191e29),
    hi: c(0x323b4e),
    well: c(0x202633),
    well_lo: c(0x171b25),
    well_hi: c(0x2d3546),
    text: c(0xdde5f3),
    muted: c(0x95a2b9),
    icon: c(0xa7b3c9),
    blue: c(0x5a90ff),
    white_key: c(0xd5ddeb),
    black_key: c(0x161b26),
    wave: c(0x5b6883),
    wave_sel: c(0x46669f),
};

pub const ORANGE: Color32 = c(0xff8a5c);
pub const TEAL: Color32 = c(0x2fb3a0);
pub const VIOLET: Color32 = c(0x8b7bf0);
pub const WARN: Color32 = c(0xd9702f);

pub fn pal(ctx: &egui::Context) -> Pal {
    if ctx.theme() == Theme::Dark { DARK } else { LIGHT }
}

pub fn font(size: f32) -> FontId {
    FontId::proportional(size)
}

pub fn bold(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("bold".into()))
}

pub fn install(ctx: &egui::Context) {
    let mut f = FontDefinitions::default();
    // The system's own font where it is known; egui's stays as the fallback.
    let base = f.families[&FontFamily::Proportional].clone();
    let win = std::path::PathBuf::from(std::env::var("WINDIR").unwrap_or_else(|_| "C:\\Windows".into())).join("Fonts");
    let mac = std::path::PathBuf::from("/System/Library/Fonts/Supplemental");
    let linux = std::path::PathBuf::from("/usr/share/fonts");
    let pairs = [
        (win.join("segoeui.ttf"), win.join("seguisb.ttf")),
        (mac.join("Arial.ttf"), mac.join("Arial Bold.ttf")),
        (linux.join("truetype/ubuntu/Ubuntu-R.ttf"), linux.join("truetype/ubuntu/Ubuntu-M.ttf")),
        (linux.join("truetype/noto/NotoSans-Regular.ttf"), linux.join("truetype/noto/NotoSans-Bold.ttf")),
        (linux.join("noto/NotoSans-Regular.ttf"), linux.join("noto/NotoSans-Bold.ttf")),
        (linux.join("google-noto/NotoSans-Regular.ttf"), linux.join("google-noto/NotoSans-Bold.ttf")),
        (linux.join("truetype/dejavu/DejaVuSans.ttf"), linux.join("truetype/dejavu/DejaVuSans-Bold.ttf")),
        (linux.join("TTF/DejaVuSans.ttf"), linux.join("TTF/DejaVuSans-Bold.ttf")),
    ];
    let found = pairs.iter().find(|p| p.0.is_file() && p.1.is_file());
    let mut load = |file: Option<&std::path::PathBuf>, key: &str| {
        let mut list = base.clone();
        if let Some(d) = file.and_then(|f| std::fs::read(f).ok()) {
            f.font_data.insert(key.into(), FontData::from_owned(d));
            list.insert(0, key.into());
        }
        list
    };
    let (regular, semibold) = (load(found.map(|p| &p.0), "ui"), load(found.map(|p| &p.1), "ui-bold"));
    f.families.insert(FontFamily::Proportional, regular);
    f.families.insert(FontFamily::Name("bold".into()), semibold);
    ctx.set_fonts(f);

    ctx.all_styles_mut(|s| {
        // Names are for looking at, not for copying: no text cursor over them.
        s.interaction.selectable_labels = false;
        // Explanations wait until the mouse has rested on something for a while.
        s.interaction.tooltip_delay = 3.0;
        s.spacing.item_spacing = Vec2::new(8.0, 5.0);
        s.spacing.button_padding = Vec2::new(11.0, 5.0);
        s.spacing.interact_size.y = 26.0;
        s.spacing.menu_margin = egui::Margin::same(8.0);
        s.spacing.window_margin = egui::Margin::same(16.0);
        for (ts, size) in [
            (egui::TextStyle::Body, 13.5),
            (egui::TextStyle::Button, 13.5),
            (egui::TextStyle::Small, 12.0),
            (egui::TextStyle::Heading, 17.0),
            (egui::TextStyle::Monospace, 13.0),
        ] {
            s.text_styles.insert(ts, FontId::proportional(size));
        }
    });
    for (theme, p) in [(Theme::Light, LIGHT), (Theme::Dark, DARK)] {
        let mut v = if p.dark { egui::Visuals::dark() } else { egui::Visuals::light() };
        v.panel_fill = p.bg;
        v.window_fill = p.bg;
        v.extreme_bg_color = p.well;
        v.faint_bg_color = p.well;
        v.hyperlink_color = p.blue;
        v.selection.bg_fill = p.blue.gamma_multiply(if p.dark { 0.45 } else { 0.25 });
        v.selection.stroke = Stroke::new(1.0_f32, p.blue);
        v.window_rounding = Rounding::same(22.0);
        v.menu_rounding = Rounding::same(14.0);
        v.window_stroke = Stroke::new(1.0_f32, p.hi.gamma_multiply(0.7));
        let shade = Color32::from_black_alpha(if p.dark { 110 } else { 45 });
        v.window_shadow = egui::epaint::Shadow { offset: Vec2::new(0.0, 12.0), blur: 36.0, spread: 0.0, color: shade };
        v.popup_shadow = egui::epaint::Shadow { offset: Vec2::new(0.0, 6.0), blur: 20.0, spread: 0.0, color: shade };
        let w = &mut v.widgets;
        for (x, fill) in [(&mut w.noninteractive, p.bg), (&mut w.inactive, p.well_lo.lerp_to_gamma(p.bg, 0.45)), (&mut w.hovered, p.well_lo.lerp_to_gamma(p.bg, 0.15)), (&mut w.active, p.well_lo), (&mut w.open, p.well)] {
            x.bg_fill = fill;
            x.weak_bg_fill = fill;
            x.fg_stroke = Stroke::new(1.2_f32, p.text);
            x.bg_stroke = Stroke::NONE;
            x.rounding = Rounding::same(6.0);
            x.expansion = 0.0;
        }
        // Checkbox and slider parts need to stand out more than buttons.
        for x in [&mut w.inactive, &mut w.hovered, &mut w.active] {
            x.bg_fill = if p.dark { p.wave } else { p.lo };
        }
        w.noninteractive.bg_stroke = Stroke::new(1.0_f32, p.lo.gamma_multiply(0.6));
        ctx.set_visuals_of(theme, v);
    }
    egui_extras::install_image_loaders(ctx);
}
