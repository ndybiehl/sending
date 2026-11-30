//! Colours, type, and motion for the desktop window.
//!
//! The default is an obsidian war-room. Parchment is the light theme, stored
//! as `theme=light` so older settings files still load. Nothing here is copied
//! art: texture is drawn from gradients and noise in `look`.

use egui::epaint::text::{FontInsert, FontPriority, InsertFontFamily};
use egui::{Color32, FontData, FontFamily, FontId, FontTweak, Stroke};
pub const SHOTS: [&str; 9] = [
    "lobby",
    "create-name",
    "create-ancestry",
    "create-class",
    "create-sigil",
    "create-color",
    "call",
    "dice",
    "settings",
];

pub const STEPS: [&str; 5] = ["Name", "Ancestry", "Class", "Sigil", "Color"];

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

/// Spell-banner word for one card. Empty means no banner.
/// A silent local hero, a loud remote voice, and a stranger with no sheet
/// each get a different word, so the state is not carried by colour alone.
pub fn banner_for(me: bool, meter: f32, muted: bool, subtitle_empty: bool) -> &'static str {
    if me {
        if muted {
            return "Silenced";
        }
        if meter > 0.18 {
            return "Casting";
        }
        return "";
    }
    if subtitle_empty {
        return "Attuning";
    }
    if meter > 0.18 {
        return "Casting";
    }
    ""
}

/// "Elf Bard 5 (Troubadour)" -> ("Elf · Bard", "Troubadour", 5).
pub fn split_blurb(subtitle: &str) -> (String, String, u32) {
    if subtitle.trim().is_empty() {
        return ("Unknown road".into(), String::new(), 1);
    }
    let title = subtitle
        .split_once('(')
        .map(|(_, rest)| rest.trim().trim_end_matches(')').to_string())
        .unwrap_or_default();
    let head = subtitle.split('(').next().unwrap_or(subtitle).trim();
    let mut parts: Vec<&str> = head.split_whitespace().collect();
    let level = parts
        .last()
        .and_then(|w| w.parse::<u32>().ok())
        .unwrap_or(1);
    if parts.last().and_then(|w| w.parse::<u32>().ok()).is_some() {
        parts.pop();
    }
    let class = parts.pop().unwrap_or("").to_string();
    let ancestry = parts.join(" ");
    let line = if ancestry.is_empty() {
        class
    } else if class.is_empty() {
        ancestry
    } else {
        format!("{ancestry} · {class}")
    };
    (line, title, level)
}

/// `None` and `dark` are the obsidian war-room. Only an explicit light choice
/// is parchment.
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
    pub gold: Color32,
    pub gold_dim: Color32,
    pub ember: Color32,
    pub danger: Color32,
    pub ok: Color32,
    pub on_ember: Color32,
}

pub fn palette(obsidian: bool) -> Palette {
    if obsidian {
        Palette {
            obsidian: true,
            bg: Color32::from_rgb(18, 16, 14),
            bg_deep: Color32::from_rgb(10, 9, 8),
            panel: Color32::from_rgb(32, 28, 24),
            panel_hi: Color32::from_rgb(48, 40, 32),
            text: Color32::from_rgb(244, 236, 220),
            muted: Color32::from_rgb(196, 180, 156),
            gold: Color32::from_rgb(232, 196, 122),
            gold_dim: Color32::from_rgb(166, 132, 72),
            ember: Color32::from_rgb(255, 122, 64),
            danger: Color32::from_rgb(232, 96, 78),
            ok: Color32::from_rgb(140, 210, 160),
            on_ember: Color32::from_rgb(26, 14, 10),
        }
    } else {
        Palette {
            obsidian: false,
            bg: Color32::from_rgb(243, 232, 208),
            bg_deep: Color32::from_rgb(232, 216, 184),
            panel: Color32::from_rgb(250, 244, 228),
            panel_hi: Color32::from_rgb(236, 220, 188),
            text: Color32::from_rgb(42, 32, 22),
            muted: Color32::from_rgb(92, 72, 48),
            gold: Color32::from_rgb(122, 84, 28),
            gold_dim: Color32::from_rgb(92, 64, 24),
            ember: Color32::from_rgb(140, 52, 28),
            danger: Color32::from_rgb(140, 36, 28),
            ok: Color32::from_rgb(28, 96, 58),
            on_ember: Color32::from_rgb(255, 244, 230),
        }
    }
}

pub fn display(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("Cinzel".into()))
}

pub fn ui_font(size: f32) -> FontId {
    FontId::new(size, FontFamily::Proportional)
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
        vec![InsertFontFamily {
            family: FontFamily::Proportional,
            priority: FontPriority::Highest,
        }],
    ));
    let mut style = (*ctx.style()).clone();
    style
        .text_styles
        .insert(egui::TextStyle::Heading, display(32.0));
    style
        .text_styles
        .insert(egui::TextStyle::Body, ui_font(17.0));
    style
        .text_styles
        .insert(egui::TextStyle::Button, ui_font(17.0));
    style
        .text_styles
        .insert(egui::TextStyle::Small, ui_font(14.0));
    style
        .text_styles
        .insert(egui::TextStyle::Monospace, mono(15.0));
    style.spacing.button_padding = egui::vec2(14.0, 8.0);
    style.spacing.item_spacing = egui::vec2(12.0, 10.0);
    style.animation_time = if reduced { 0.0 } else { 0.16 };
    ctx.set_style(style);
}

pub fn visuals(p: &Palette) -> egui::Visuals {
    let mut v = if p.obsidian {
        egui::Visuals::dark()
    } else {
        egui::Visuals::light()
    };
    v.panel_fill = p.bg;
    v.window_fill = p.panel;
    v.extreme_bg_color = p.bg_deep;
    v.faint_bg_color = p.panel;
    v.override_text_color = Some(p.text);
    v.hyperlink_color = p.gold;
    v.selection.bg_fill = p.panel_hi;
    v.selection.stroke = Stroke::new(1.0_f32, p.gold);
    v.warn_fg_color = p.danger;
    v.error_fg_color = p.danger;
    let radius = egui::CornerRadius::same(4);
    let paint = |w: &mut egui::style::WidgetVisuals, fill: Color32| {
        w.corner_radius = radius;
        w.bg_fill = fill;
        w.weak_bg_fill = fill;
        w.bg_stroke = Stroke::new(1.0_f32, p.gold_dim);
        w.fg_stroke = Stroke::new(1.0_f32, p.text);
    };
    paint(&mut v.widgets.noninteractive, p.panel);
    paint(&mut v.widgets.inactive, p.panel);
    paint(&mut v.widgets.hovered, p.panel_hi);
    paint(&mut v.widgets.active, p.panel_hi);
    paint(&mut v.widgets.open, p.panel);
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
/// does not pulse but the level arc is still drawn.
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

/// How far a die roll has settled, 0 spinning through 1 popped.
/// Reduced motion jumps to the result.
pub fn die_settle(age: f32, reduced: bool) -> f32 {
    if reduced {
        return 1.0;
    }
    (age / 1.05).clamp(0.0, 1.0)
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
        assert!(contrast(dark.on_ember, dark.ember) >= 4.5);
        assert!(contrast(light.text, light.bg) >= 7.0);
        assert!(contrast(light.muted, light.bg) >= 4.5);
        assert!(contrast(light.gold, light.bg) >= 4.5);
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
    fn banners_name_the_three_spell_states() {
        assert_eq!(banner_for(true, 0.0, true, false), "Silenced");
        assert_eq!(banner_for(true, 0.4, false, false), "Casting");
        assert_eq!(banner_for(false, 0.0, false, true), "Attuning");
        assert_eq!(banner_for(false, 0.5, false, false), "Casting");
        assert_eq!(banner_for(false, 0.0, false, false), "");
    }

    #[test]
    fn blurb_splits_into_line_title_and_level() {
        let (line, title, level) = split_blurb("Half-Elf Rogue 4 (Cutpurse)");
        assert_eq!(line, "Half-Elf · Rogue");
        assert_eq!(title, "Cutpurse");
        assert_eq!(level, 4);
        let (line, title, level) = split_blurb("");
        assert_eq!(line, "Unknown road");
        assert!(title.is_empty());
        assert_eq!(level, 1);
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
            "lobby",
            "create-name",
            "create-ancestry",
            "create-class",
            "create-sigil",
            "create-color",
            "call",
            "dice",
            "settings",
        ] {
            assert!(SHOTS.contains(&name), "{name}");
        }
    }

    #[test]
    fn bundled_fonts_are_truetype_and_sil_licensed() {
        let cinzel = include_bytes!("../fonts/Cinzel-Bold.ttf");
        let body = include_bytes!("../fonts/SourceSans3-Regular.ttf");
        assert!(cinzel.len() > 8_000, "{}", cinzel.len());
        assert!(body.len() > 8_000, "{}", body.len());
        assert_eq!(&cinzel[..4], &[0, 1, 0, 0]);
        assert_eq!(&body[..4], &[0, 1, 0, 0]);
        let cinzel_lic = include_str!("../fonts/Cinzel-OFL.txt");
        let body_lic = include_str!("../fonts/SourceSans3-OFL.txt");
        assert!(cinzel_lic.contains("SIL Open Font License"));
        assert!(cinzel_lic.contains("Cinzel"));
        assert!(body_lic.contains("SIL Open Font License"));
        assert!(body_lic.contains("Source"));
    }
}
