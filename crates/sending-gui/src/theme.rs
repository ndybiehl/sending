//! Colours, type, and motion for the desktop window.
//!
//! The default is obsidian: near-black stone, gold, and ember light.
//! Parchment is the light theme, stored as `theme=light` so older settings
//! files still load. Nothing here is copied art: texture and light are drawn
//! from gradients in `look`.

use egui::epaint::text::{FontInsert, FontPriority, InsertFontFamily};
use egui::{Color32, CornerRadius, FontData, FontFamily, FontId, FontTweak, Shadow, Stroke};

/// Every screen `--shots` writes, in order.
pub const SHOTS: [&str; 20] = [
    "home-empty",
    "home",
    "invite",
    "character",
    "party-open",
    "joining",
    "call",
    "call-tray",
    "dice",
    "quest-menu",
    "quest-gear",
    "quest-scene",
    "quest-check",
    "quest-fight",
    "quest-epilogue",
    "ended",
    "settings",
    "settings-advanced",
    "home-900x600",
    "call-900x600",
];

/// The window opens at this size, and `--shots` draws at it.
pub const WINDOW: [f32; 2] = [1200.0, 760.0];
/// Smallest window the layout is drawn for.
pub const WINDOW_MIN: [f32; 2] = [900.0, 600.0];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Flair {
    None,
    Crit,
    Fumble,
}

pub fn flair(sides: u32, face: u32) -> Flair {
    match (sides, face) {
        (20, 20) => Flair::Crit,
        (20, 1) => Flair::Fumble,
        _ => Flair::None,
    }
}

/// `None` and `dark` are obsidian. Only an explicit light choice is parchment.
pub fn is_obsidian(theme: Option<crate::state::ThemeChoice>) -> bool {
    theme != Some(crate::state::ThemeChoice::Light)
}

#[derive(Clone, Copy, Debug)]
pub struct Palette {
    pub obsidian: bool,
    pub bg: Color32,
    pub bg_deep: Color32,
    pub panel: Color32,
    pub panel_hi: Color32,
    pub text: Color32,
    pub muted: Color32,
    /// Captions and hints. Large or secondary text only.
    pub faint: Color32,
    pub gold: Color32,
    pub gold_dim: Color32,
    pub ember: Color32,
    pub ember_hi: Color32,
    pub ember_lo: Color32,
    pub danger: Color32,
    pub ok: Color32,
    pub on_ember: Color32,
    /// Hairlines between and around surfaces.
    pub line: Color32,
    pub shadow: Color32,
    /// Light that falls from the hearth onto the stone.
    pub glow: Color32,
}

pub fn palette(obsidian: bool) -> Palette {
    if obsidian {
        Palette {
            obsidian: true,
            bg: Color32::from_rgb(16, 14, 13),
            bg_deep: Color32::from_rgb(9, 8, 8),
            panel: Color32::from_rgb(29, 25, 22),
            panel_hi: Color32::from_rgb(44, 37, 31),
            text: Color32::from_rgb(245, 238, 224),
            muted: Color32::from_rgb(192, 178, 156),
            faint: Color32::from_rgb(150, 136, 116),
            gold: Color32::from_rgb(232, 196, 122),
            gold_dim: Color32::from_rgb(158, 126, 74),
            ember: Color32::from_rgb(255, 122, 64),
            ember_hi: Color32::from_rgb(255, 160, 98),
            ember_lo: Color32::from_rgb(222, 86, 42),
            danger: Color32::from_rgb(238, 100, 82),
            ok: Color32::from_rgb(140, 214, 160),
            on_ember: Color32::from_rgb(28, 14, 8),
            line: Color32::from_rgba_unmultiplied(232, 196, 122, 34),
            shadow: Color32::from_rgba_unmultiplied(0, 0, 0, 150),
            glow: Color32::from_rgb(255, 110, 50),
        }
    } else {
        Palette {
            obsidian: false,
            bg: Color32::from_rgb(242, 232, 210),
            bg_deep: Color32::from_rgb(228, 212, 182),
            panel: Color32::from_rgb(251, 246, 233),
            panel_hi: Color32::from_rgb(255, 251, 242),
            text: Color32::from_rgb(40, 30, 20),
            muted: Color32::from_rgb(92, 72, 48),
            faint: Color32::from_rgb(120, 98, 70),
            gold: Color32::from_rgb(122, 84, 28),
            gold_dim: Color32::from_rgb(150, 116, 60),
            ember: Color32::from_rgb(168, 60, 28),
            ember_hi: Color32::from_rgb(196, 84, 40),
            ember_lo: Color32::from_rgb(140, 46, 20),
            danger: Color32::from_rgb(150, 38, 28),
            ok: Color32::from_rgb(28, 96, 58),
            on_ember: Color32::from_rgb(255, 246, 234),
            line: Color32::from_rgba_unmultiplied(122, 84, 28, 46),
            shadow: Color32::from_rgba_unmultiplied(80, 50, 20, 60),
            glow: Color32::from_rgb(255, 170, 90),
        }
    }
}

pub fn display(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("Cinzel".into()))
}

pub fn ui_font(size: f32) -> FontId {
    FontId::new(size, FontFamily::Proportional)
}

/// Semibold body type for names, buttons, and labels.
pub fn strong(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("Strong".into()))
}

pub fn mono(size: f32) -> FontId {
    FontId::new(size, FontFamily::Monospace)
}

pub fn install(ctx: &egui::Context, reduced: bool) {
    ctx.add_font(FontInsert::new(
        "Cinzel",
        FontData::from_static(include_bytes!("../fonts/Cinzel-Bold.ttf")).tweak(FontTweak {
            scale: 1.0,
            y_offset_factor: -0.04,
            ..Default::default()
        }),
        vec![InsertFontFamily {
            family: FontFamily::Name("Cinzel".into()),
            priority: FontPriority::Highest,
        }],
    ));
    ctx.add_font(FontInsert::new(
        "SourceSans3",
        FontData::from_static(include_bytes!("../fonts/SourceSans3-Regular.ttf")),
        vec![
            InsertFontFamily {
                family: FontFamily::Proportional,
                priority: FontPriority::Highest,
            },
            InsertFontFamily {
                family: FontFamily::Name("Cinzel".into()),
                priority: FontPriority::Lowest,
            },
        ],
    ));
    ctx.add_font(FontInsert::new(
        "SourceSans3Semibold",
        FontData::from_static(include_bytes!("../fonts/SourceSans3-Semibold.ttf")),
        vec![InsertFontFamily {
            family: FontFamily::Name("Strong".into()),
            priority: FontPriority::Highest,
        }],
    ));
    let mut style = (*ctx.style()).clone();
    style
        .text_styles
        .insert(egui::TextStyle::Heading, display(30.0));
    style
        .text_styles
        .insert(egui::TextStyle::Body, ui_font(16.0));
    style
        .text_styles
        .insert(egui::TextStyle::Button, strong(16.0));
    style
        .text_styles
        .insert(egui::TextStyle::Small, ui_font(13.0));
    style
        .text_styles
        .insert(egui::TextStyle::Monospace, mono(14.0));
    style.spacing.button_padding = egui::vec2(14.0, 8.0);
    style.spacing.item_spacing = egui::vec2(10.0, 10.0);
    style.spacing.interact_size.y = 34.0;
    style.spacing.menu_margin = egui::Margin::same(8);
    set_motion(&mut style, reduced);
    ctx.set_style(style);
}

pub fn set_motion(style: &mut egui::Style, reduced: bool) {
    style.animation_time = if reduced { 0.0 } else { 0.16 };
    style.scroll_animation = if reduced {
        egui::style::ScrollAnimation::none()
    } else {
        egui::style::ScrollAnimation::default()
    };
}

pub fn visuals(p: &Palette) -> egui::Visuals {
    let mut v = if p.obsidian {
        egui::Visuals::dark()
    } else {
        egui::Visuals::light()
    };
    v.panel_fill = p.bg;
    v.window_fill = p.panel;
    v.window_stroke = Stroke::new(1.0, p.line);
    v.window_corner_radius = CornerRadius::same(14);
    v.menu_corner_radius = CornerRadius::same(12);
    v.window_shadow = Shadow {
        offset: [0, 10],
        blur: 30,
        spread: 0,
        color: p.shadow,
    };
    v.popup_shadow = v.window_shadow;
    v.extreme_bg_color = if p.obsidian {
        Color32::from_rgb(12, 11, 10)
    } else {
        Color32::from_rgb(255, 252, 244)
    };
    v.text_edit_bg_color = Some(v.extreme_bg_color);
    v.faint_bg_color = p.panel;
    v.override_text_color = Some(p.text);
    v.hyperlink_color = p.gold;
    v.selection.bg_fill = tint(p.ember, 90);
    v.selection.stroke = Stroke::new(1.0, p.gold);
    v.text_cursor.stroke = Stroke::new(2.0, p.ember);
    v.warn_fg_color = p.danger;
    v.error_fg_color = p.danger;
    let radius = CornerRadius::same(10);
    let paint = |w: &mut egui::style::WidgetVisuals, fill: Color32, edge: Color32| {
        w.corner_radius = radius;
        w.bg_fill = fill;
        w.weak_bg_fill = fill;
        w.bg_stroke = Stroke::new(1.0, edge);
        w.fg_stroke = Stroke::new(1.0, p.text);
        w.expansion = 0.0;
    };
    paint(&mut v.widgets.noninteractive, p.panel, p.line);
    paint(&mut v.widgets.inactive, p.panel, p.line);
    paint(&mut v.widgets.hovered, p.panel_hi, tint(p.gold, 90));
    paint(&mut v.widgets.active, p.panel_hi, p.gold);
    paint(&mut v.widgets.open, p.panel_hi, tint(p.gold, 90));
    v
}

/// WCAG relative-luminance contrast. 4.5 is AA for body text, 3.0 for large text.
#[cfg(test)]
fn contrast(a: Color32, b: Color32) -> f32 {
    fn channel(c: u8) -> f32 {
        let s = c as f32 / 255.0;
        if s <= 0.04045 {
            s / 12.92
        } else {
            ((s + 0.055) / 1.055).powf(2.4)
        }
    }
    fn lum(c: Color32) -> f32 {
        let [r, g, b, _] = c.to_srgba_unmultiplied();
        0.2126 * channel(r) + 0.7152 * channel(g) + 0.0722 * channel(b)
    }
    let (hi, lo) = {
        let x = lum(a);
        let y = lum(b);
        if x > y {
            (x, y)
        } else {
            (y, x)
        }
    };
    (hi + 0.05) / (lo + 0.05)
}

pub fn ease_out(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    1.0 - (1.0 - t).powi(3)
}

/// 0 at `start`, 1 after `seconds`. Reduced motion is already finished.
pub fn fade(now: f64, start: f64, seconds: f32, reduced: bool) -> f32 {
    if reduced || seconds <= 0.0 {
        return 1.0;
    }
    ease_out(((now - start) as f32 / seconds).clamp(0.0, 1.0))
}

/// 0..1 breathing value. Reduced motion stays at full, so a speaking ring
/// does not pulse but is still drawn.
pub fn pulse(now: f64, reduced: bool) -> f32 {
    if reduced {
        return 1.0;
    }
    let x = (now * 2.8).sin() as f32;
    0.5 + 0.5 * x
}

pub fn prefers_reduced_motion() -> bool {
    if std::env::var("SENDING_REDUCE_MOTION").ok().as_deref() == Some("1") {
        return true;
    }
    #[cfg(target_os = "macos")]
    {
        if let Ok(out) = std::process::Command::new("defaults")
            .args(["read", "com.apple.universalaccess", "reduceMotion"])
            .output()
        {
            if out.status.success() && String::from_utf8_lossy(&out.stdout).trim() == "1" {
                return true;
            }
        }
    }
    #[cfg(target_os = "windows")]
    {
        // SPI_GETCLIENTAREAANIMATION. A zero result means animations are off.
        #[link(name = "user32")]
        extern "system" {
            fn SystemParametersInfoW(action: u32, param: u32, pv: *mut i32, ini: u32) -> i32;
        }
        let mut on = 1i32;
        let ok = unsafe { SystemParametersInfoW(0x1042, 0, &mut on, 0) };
        if ok != 0 && on == 0 {
            return true;
        }
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        if std::env::var("GTK_ENABLE_ANIMATIONS").ok().as_deref() == Some("0") {
            return true;
        }
        if let Ok(out) = std::process::Command::new("gsettings")
            .args(["get", "org.gnome.desktop.interface", "enable-animations"])
            .output()
        {
            if out.status.success()
                && String::from_utf8_lossy(&out.stdout)
                    .to_ascii_lowercase()
                    .contains("false")
            {
                return true;
            }
        }
    }
    false
}

pub fn tint(c: Color32, a: u8) -> Color32 {
    let [r, g, b, _] = c.to_srgba_unmultiplied();
    Color32::from_rgba_unmultiplied(r, g, b, a)
}

/// Mix two opaque colours. `t` 0 is `a`, 1 is `b`.
pub fn mix(a: Color32, b: Color32, t: f32) -> Color32 {
    let t = t.clamp(0.0, 1.0);
    let [ar, ag, ab, aa] = a.to_srgba_unmultiplied();
    let [br, bg, bb, ba] = b.to_srgba_unmultiplied();
    let m = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * t).round() as u8;
    Color32::from_rgba_unmultiplied(m(ar, br), m(ag, bg), m(ab, bb), m(aa, ba))
}

pub fn ink(rgb: [u8; 3]) -> Color32 {
    Color32::from_rgb(rgb[0], rgb[1], rgb[2])
}

/// A class ink bright enough to read as light on obsidian. Parchment keeps
/// the ink as it is.
pub fn ink_glow(rgb: [u8; 3], pal: &Palette) -> Color32 {
    let base = ink(rgb);
    if pal.obsidian {
        mix(base, Color32::from_rgb(255, 236, 210), 0.38)
    } else {
        base
    }
}

/// How far a die roll has settled, 0 spinning through 1 popped.
/// Reduced motion jumps to the result.
pub fn die_settle(age: f32, reduced: bool) -> f32 {
    if reduced {
        return 1.0;
    }
    (age / 1.05).clamp(0.0, 1.0)
}

/// Type sizes that follow the window: `small` at the 900-point minimum,
/// `large` from 1400 points up.
pub fn scale(width: f32, small: f32, large: f32) -> f32 {
    let t = ((width - WINDOW_MIN[0]) / (1400.0 - WINDOW_MIN[0])).clamp(0.0, 1.0);
    small + (large - small) * t
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn obsidian_and_parchment_text_clear_wcag_aa() {
        let dark = palette(true);
        let light = palette(false);
        assert!(contrast(dark.text, dark.bg) >= 7.0);
        assert!(contrast(dark.muted, dark.bg) >= 4.5);
        assert!(contrast(dark.gold, dark.bg) >= 4.5);
        assert!(contrast(dark.ember, dark.bg) >= 4.5);
        assert!(contrast(dark.text, dark.panel) >= 4.5);
        assert!(contrast(dark.muted, dark.panel_hi) >= 4.5);
        assert!(contrast(dark.faint, dark.bg) >= 3.0);
        assert!(contrast(dark.on_ember, dark.ember) >= 4.5);
        assert!(contrast(dark.on_ember, dark.ember_lo) >= 4.5);
        assert!(contrast(light.text, light.bg) >= 7.0);
        assert!(contrast(light.muted, light.bg) >= 4.5);
        assert!(contrast(light.gold, light.bg) >= 4.5);
        assert!(contrast(light.faint, light.bg) >= 3.0);
        assert!(contrast(light.on_ember, light.ember) >= 4.5);
        assert!(contrast(light.text, light.panel) >= 4.5);
    }

    #[test]
    fn unset_theme_is_obsidian_and_only_light_is_parchment() {
        assert!(is_obsidian(None));
        assert!(is_obsidian(Some(crate::state::ThemeChoice::Dark)));
        assert!(!is_obsidian(Some(crate::state::ThemeChoice::Light)));
    }

    #[test]
    fn nat_20_and_nat_1_are_the_only_flair() {
        assert_eq!(flair(20, 20), Flair::Crit);
        assert_eq!(flair(20, 1), Flair::Fumble);
        assert_eq!(flair(20, 14), Flair::None);
        assert_eq!(flair(6, 1), Flair::None);
    }

    #[test]
    fn reduced_motion_skips_the_tween() {
        assert_eq!(fade(10.0, 10.0, 0.3, true), 1.0);
        assert!(fade(10.0, 10.0, 0.3, false) < 0.05);
        assert_eq!(fade(10.3, 10.0, 0.3, false), 1.0);
        assert_eq!(die_settle(0.1, true), 1.0);
        assert!(die_settle(0.1, false) < 0.2);
        assert_eq!(pulse(0.0, true), 1.0);
    }

    #[test]
    fn shot_list_covers_every_major_screen() {
        for name in [
            "home-empty",
            "home",
            "character",
            "call",
            "call-tray",
            "settings",
            "settings-advanced",
            "home-900x600",
        ] {
            assert!(SHOTS.contains(&name), "{name}");
        }
        let mut seen = SHOTS.to_vec();
        seen.dedup();
        assert_eq!(seen.len(), SHOTS.len());
    }

    #[test]
    fn type_scales_between_the_smallest_and_a_wide_window() {
        assert_eq!(scale(900.0, 40.0, 56.0), 40.0);
        assert_eq!(scale(600.0, 40.0, 56.0), 40.0);
        assert_eq!(scale(1400.0, 40.0, 56.0), 56.0);
        assert_eq!(scale(3000.0, 40.0, 56.0), 56.0);
        let mid = scale(1150.0, 40.0, 56.0);
        assert!(mid > 40.0 && mid < 56.0);
    }

    #[test]
    fn ink_glow_brightens_dark_inks_on_obsidian_only() {
        let rogue = [72, 64, 96];
        let dark = palette(true);
        let light = palette(false);
        assert!(contrast(ink_glow(rogue, &dark), dark.bg) >= 3.0);
        assert_eq!(ink_glow(rogue, &light), ink(rogue));
        assert_eq!(mix(Color32::BLACK, Color32::WHITE, 0.0), Color32::BLACK);
        assert_eq!(mix(Color32::BLACK, Color32::WHITE, 1.0), Color32::WHITE);
    }

    #[test]
    fn bundled_fonts_are_truetype_and_sil_licensed() {
        let cinzel = include_bytes!("../fonts/Cinzel-Bold.ttf");
        let body = include_bytes!("../fonts/SourceSans3-Regular.ttf");
        let strong = include_bytes!("../fonts/SourceSans3-Semibold.ttf");
        for font in [&cinzel[..], &body[..], &strong[..]] {
            assert!(font.len() > 8_000, "{}", font.len());
            assert_eq!(&font[..4], &[0, 1, 0, 0]);
        }
        let cinzel_lic = include_str!("../fonts/Cinzel-OFL.txt");
        let body_lic = include_str!("../fonts/SourceSans3-OFL.txt");
        assert!(cinzel_lic.contains("SIL Open Font License"));
        assert!(cinzel_lic.contains("Cinzel"));
        assert!(body_lic.contains("SIL Open Font License"));
        assert!(body_lic.contains("Source"));
    }
}
