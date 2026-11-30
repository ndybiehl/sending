//! Painted chrome. Frames, seals, cards, and the stone behind them.
//! Every mark is geometry. No picture files.

use crate::sigil;
use crate::theme::{self, Flair, Palette};
use egui::{
    Align2, Color32, CornerRadius, Pos2, Rect, Response, Sense, Stroke, StrokeKind, Ui, Vec2,
};

fn pen(width: f32, color: Color32) -> Stroke {
    Stroke::new(width, color)
}

pub fn backdrop(painter: &egui::Painter, rect: Rect, pal: &Palette, flicker: f32) {
    painter.rect_filled(rect, CornerRadius::ZERO, pal.bg);
    let hearth = rect.left_top() + Vec2::new(rect.width() * 0.22, rect.height() * 0.08);
    for i in (1..=7).rev() {
        let radius = rect.width().max(420.0) * 0.08 * i as f32;
        let alpha = (10.0 + flicker * 8.0) as u8;
        painter.circle_filled(hearth, radius, theme::tint(pal.ember, alpha));
    }
    let cool = rect.right_bottom() - Vec2::new(rect.width() * 0.1, rect.height() * 0.05);
    for i in (1..=5).rev() {
        painter.circle_filled(
            cool,
            rect.width() * 0.1 * i as f32,
            theme::tint(Color32::BLACK, 22),
        );
    }
    let mut y = rect.top() + 28.0;
    while y < rect.bottom() {
        painter.line_segment(
            [Pos2::new(rect.left(), y), Pos2::new(rect.right(), y)],
            pen(1.0, theme::tint(pal.gold_dim, 18)),
        );
        y += 56.0;
    }
    let step = 18i32;
    let x0 = rect.left() as i32;
    let y0 = rect.top() as i32;
    let x1 = rect.right() as i32;
    let y1 = rect.bottom() as i32;
    let mut gy = y0;
    while gy < y1 {
        let mut gx = x0;
        while gx < x1 {
            let h = mix(gx, gy);
            if h.is_multiple_of(7) {
                let w = if h.is_multiple_of(3) { 2.0 } else { 1.0 };
                let speck = Rect::from_min_size(Pos2::new(gx as f32, gy as f32), Vec2::splat(w));
                let tone = if pal.obsidian { pal.gold } else { pal.gold_dim };
                painter.rect_filled(speck, CornerRadius::ZERO, theme::tint(tone, 28));
            }
            gx += step;
        }
        gy += step;
    }
}

fn mix(x: i32, y: i32) -> u32 {
    let x = x as u32;
    let y = y as u32;
    let n = x
        .wrapping_mul(374761393)
        .wrapping_add(y.wrapping_mul(668265263));
    let n = (n ^ (n >> 13)).wrapping_mul(1274126177);
    n ^ (n >> 16)
}

pub fn rune_frame(painter: &egui::Painter, rect: Rect, pal: &Palette, hot: f32) {
    let radius = CornerRadius::same(8);
    if hot > 0.04 {
        painter.rect_stroke(
            rect.expand(1.5),
            radius,
            pen(3.0 + hot * 2.0, theme::tint(pal.ember, (70.0 * hot) as u8)),
            StrokeKind::Outside,
        );
    }
    painter.rect_stroke(rect, radius, pen(1.5, pal.gold), StrokeKind::Inside);
    painter.rect_stroke(
        rect.shrink(5.0),
        CornerRadius::same(5),
        pen(1.0, theme::tint(pal.gold_dim, 180)),
        StrokeKind::Inside,
    );
    let tick = 12.0;
    let color = pen(1.5, pal.gold);
    let corners = [
        (rect.left_top(), Vec2::new(tick, 0.0), Vec2::new(0.0, tick)),
        (
            rect.right_top(),
            Vec2::new(-tick, 0.0),
            Vec2::new(0.0, tick),
        ),
        (
            rect.left_bottom(),
            Vec2::new(tick, 0.0),
            Vec2::new(0.0, -tick),
        ),
        (
            rect.right_bottom(),
            Vec2::new(-tick, 0.0),
            Vec2::new(0.0, -tick),
        ),
    ];
    for (origin, a, b) in corners {
        painter.line_segment([origin, origin + a], color);
        painter.line_segment([origin, origin + b], color);
    }
}

pub fn plate(painter: &egui::Painter, rect: Rect, pal: &Palette, hot: f32) {
    painter.rect_filled(rect, CornerRadius::same(8), pal.panel);
    painter.rect_filled(
        Rect::from_min_max(
            rect.min,
            Pos2::new(rect.right(), rect.top() + rect.height() * 0.45),
        ),
        CornerRadius::same(8),
        theme::tint(pal.panel_hi, 90),
    );
    rune_frame(painter, rect, pal, hot);
}

pub fn ward(painter: &egui::Painter, center: Pos2, radius: f32, pal: &Palette, glow: f32) {
    let gold = pen(2.0, pal.gold);
    for i in 0..3 {
        let a = (40 + (glow * 50.0) as u8).saturating_sub(i * 12);
        painter.circle_stroke(
            center,
            radius + 3.0 + i as f32 * 3.0,
            pen(2.0, theme::tint(pal.gold, a)),
        );
    }
    painter.circle_filled(center, radius, pal.bg_deep);
    painter.circle_stroke(center, radius, gold);
    painter.circle_stroke(center, radius * 0.78, pen(1.0, pal.gold_dim));
    let ticks = 12;
    for i in 0..ticks {
        let turns = i as f32 / ticks as f32;
        let outer = polar(center, radius * 0.92, turns);
        let inner = polar(center, radius * 0.78, turns);
        painter.line_segment([inner, outer], pen(1.5, pal.gold));
    }
    // Closed shackle over a filled body. The bar through the bow is the lock.
    let body = Rect::from_center_size(
        center + Vec2::new(0.0, radius * 0.16),
        Vec2::new(radius * 0.72, radius * 0.62),
    );
    painter.rect_filled(body, CornerRadius::same(3), pal.gold);
    painter.line_segment(
        [
            center + Vec2::new(-radius * 0.22, -radius * 0.05),
            center + Vec2::new(-radius * 0.22, -radius * 0.38),
        ],
        pen(2.5, pal.gold),
    );
    painter.line_segment(
        [
            center + Vec2::new(radius * 0.22, -radius * 0.05),
            center + Vec2::new(radius * 0.22, -radius * 0.38),
        ],
        pen(2.5, pal.gold),
    );
    painter.line_segment(
        [
            center + Vec2::new(-radius * 0.22, -radius * 0.38),
            center + Vec2::new(radius * 0.22, -radius * 0.38),
        ],
        pen(2.5, pal.gold),
    );
    painter.line_segment(
        [
            center + Vec2::new(-radius * 0.34, -radius * 0.2),
            center + Vec2::new(radius * 0.34, -radius * 0.2),
        ],
        pen(2.0, pal.bg_deep),
    );
    painter.circle_filled(
        center + Vec2::new(0.0, radius * 0.18),
        radius * 0.08,
        pal.bg_deep,
    );
}

pub fn heading(ui: &mut Ui, text: &str, size: f32, color: Color32) {
    ui.label(
        egui::RichText::new(text)
            .font(theme::display(size))
            .color(color),
    );
}

pub fn command(ui: &mut Ui, pal: &Palette, label: &str, hint: &str, ember: bool) -> Response {
    let font = theme::ui_font(18.0);
    let galley = ui
        .painter()
        .layout_no_wrap(label.to_string(), font.clone(), pal.text);
    let width = galley.size().x.max(168.0) + 36.0;
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(width, 52.0), Sense::click());
    let hot = heat(ui, &resp);
    let rect = if resp.is_pointer_button_down_on() {
        rect.shrink(1.5)
    } else {
        rect
    };
    if ember {
        ui.painter()
            .rect_filled(rect, CornerRadius::same(8), pal.ember);
        rune_frame(ui.painter(), rect, pal, hot);
        ui.painter().text(
            rect.center(),
            Align2::CENTER_CENTER,
            label,
            font,
            pal.on_ember,
        );
    } else {
        plate(ui.painter(), rect, pal, hot * 0.85);
        ui.painter()
            .text(rect.center(), Align2::CENTER_CENTER, label, font, pal.text);
    }
    hover(resp, hint)
}

pub fn banner(ui: &mut Ui, pal: &Palette, title: &str, subtitle: &str, selected: bool) -> Response {
    let width = ui.available_width().max(220.0);
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(width, 74.0), Sense::click());
    let hot = heat(ui, &resp).max(if selected { 1.0 } else { 0.0 });
    plate(ui.painter(), rect, pal, hot);
    let text_x = rect.left() + 18.0;
    ui.painter().text(
        Pos2::new(text_x, rect.center().y - 12.0),
        Align2::LEFT_CENTER,
        title,
        theme::display(20.0),
        if selected { pal.gold } else { pal.text },
    );
    ui.painter().text(
        Pos2::new(text_x, rect.center().y + 14.0),
        Align2::LEFT_CENTER,
        subtitle,
        theme::ui_font(14.0),
        pal.muted,
    );
    if selected {
        ui.painter().rect_filled(
            Rect::from_min_max(
                Pos2::new(rect.left() + 6.0, rect.top() + 14.0),
                Pos2::new(rect.left() + 10.0, rect.bottom() - 14.0),
            ),
            CornerRadius::same(2),
            pal.ember,
        );
    }
    resp
}

#[derive(Clone, Copy)]
pub enum Mark {
    Mic,
    MicOff,
    Hear,
    Deaf,
    Echo,
    Noise,
    Gain,
    Dice,
    Leave,
    Talk,
}

pub fn icon_button(
    ui: &mut Ui,
    pal: &Palette,
    mark: Mark,
    caption: &str,
    lit: bool,
    tip: &str,
) -> Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(76.0, 84.0), Sense::click());
    let hot = heat(ui, &resp).max(if lit { 0.75 } else { 0.0 });
    let draw = if resp.is_pointer_button_down_on() {
        rect.shrink(1.5)
    } else {
        rect
    };
    plate(ui.painter(), draw, pal, hot);
    let color = if lit { pal.ember } else { pal.gold };
    let icon = Rect::from_center_size(
        Pos2::new(draw.center().x, draw.top() + 32.0),
        Vec2::splat(28.0),
    );
    paint_mark(ui.painter(), icon, mark, color);
    ui.painter().text(
        Pos2::new(draw.center().x, draw.bottom() - 16.0),
        Align2::CENTER_CENTER,
        caption,
        theme::ui_font(12.0),
        pal.text,
    );
    hover(resp, tip)
}

pub fn hold_talk(ui: &mut Ui, pal: &Palette) -> bool {
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(168.0, 84.0), Sense::click_and_drag());
    let down = resp.is_pointer_button_down_on();
    let hot = if down { 1.0 } else { heat(ui, &resp) };
    plate(ui.painter(), rect, pal, hot);
    if down {
        ui.painter().rect_filled(
            rect.shrink(6.0),
            CornerRadius::same(6),
            theme::tint(pal.ember, 180),
        );
    }
    ui.painter().text(
        rect.center() - Vec2::new(0.0, 10.0),
        Align2::CENTER_CENTER,
        "Hold to talk",
        theme::ui_font(16.0),
        if down { pal.on_ember } else { pal.text },
    );
    ui.painter().text(
        rect.center() + Vec2::new(0.0, 14.0),
        Align2::CENTER_CENTER,
        "Space",
        theme::ui_font(12.0),
        pal.muted,
    );
    down
}

pub struct Portrait<'a> {
    pub name: &'a str,
    pub line: &'a str,
    pub title: &'a str,
    pub level: u32,
    pub sigil: u8,
    pub ink: [u8; 3],
    pub meter: f32,
    pub status: &'a str,
}

pub fn portrait(ui: &mut Ui, pal: &Palette, card: &Portrait<'_>, now: f64, reduced: bool) {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(220.0, 276.0), Sense::hover());
    let speaking = card.meter > 0.18;
    let hot = if speaking {
        0.45 + 0.55 * theme::pulse(now, reduced) * card.meter.clamp(0.0, 1.0)
    } else {
        0.0
    };
    plate(ui.painter(), rect, pal, hot);
    let ink = Color32::from_rgb(card.ink[0], card.ink[1], card.ink[2]);
    let center = Pos2::new(rect.center().x, rect.top() + 92.0);
    aura(
        ui.painter(),
        center,
        52.0,
        &Glow {
            meter: card.meter,
            ink,
            ember: pal.ember,
            now,
            reduced,
        },
    );
    medallion(ui.painter(), center, 46.0, card.sigil, ink, pal);
    let name_y = rect.top() + 162.0;
    ui.painter().text(
        Pos2::new(rect.center().x, name_y),
        Align2::CENTER_CENTER,
        card.name,
        theme::display(22.0),
        pal.text,
    );
    ui.painter().text(
        Pos2::new(rect.center().x, name_y + 26.0),
        Align2::CENTER_CENTER,
        card.line,
        theme::ui_font(14.0),
        pal.muted,
    );
    let rank = if card.title.is_empty() {
        format!("Level {}", card.level)
    } else {
        format!("Level {} · {}", card.level, card.title)
    };
    ui.painter().text(
        Pos2::new(rect.center().x, name_y + 48.0),
        Align2::CENTER_CENTER,
        rank,
        theme::ui_font(14.0),
        pal.gold,
    );
    if !card.status.is_empty() {
        ribbon(
            ui.painter(),
            Rect::from_center_size(
                Pos2::new(rect.center().x, rect.bottom() - 28.0),
                Vec2::new(rect.width() - 28.0, 28.0),
            ),
            card.status,
            pal,
            now,
            reduced,
        );
    }
}

pub fn hud(
    ui: &mut Ui,
    pal: &Palette,
    card: &Portrait<'_>,
    xp: f32,
    xp_label: &str,
    now: f64,
    reduced: bool,
) {
    let width = ui.available_width();
    let (rect, _) = ui.allocate_exact_size(Vec2::new(width, 132.0), Sense::hover());
    let speaking = card.meter > 0.18 && card.status != "Silenced";
    let hot = if speaking {
        0.4 + 0.6 * theme::pulse(now, reduced)
    } else {
        0.15
    };
    plate(ui.painter(), rect, pal, hot);
    let ink = Color32::from_rgb(card.ink[0], card.ink[1], card.ink[2]);
    let center = Pos2::new(rect.left() + 74.0, rect.center().y - 6.0);
    aura(
        ui.painter(),
        center,
        46.0,
        &Glow {
            meter: card.meter,
            ink,
            ember: pal.ember,
            now,
            reduced,
        },
    );
    medallion(ui.painter(), center, 40.0, card.sigil, ink, pal);
    let text_x = rect.left() + 132.0;
    ui.painter().text(
        Pos2::new(text_x, rect.top() + 28.0),
        Align2::LEFT_CENTER,
        card.name,
        theme::display(26.0),
        pal.text,
    );
    ui.painter().text(
        Pos2::new(text_x, rect.top() + 54.0),
        Align2::LEFT_CENTER,
        format!("{}  ·  {}", card.line, {
            if card.title.is_empty() {
                format!("Level {}", card.level)
            } else {
                format!("Level {} {}", card.level, card.title)
            }
        }),
        theme::ui_font(15.0),
        pal.muted,
    );
    let bar = Rect::from_min_size(Pos2::new(text_x, rect.top() + 74.0), Vec2::new(280.0, 14.0));
    xp_bar(ui.painter(), bar, xp, pal);
    ui.painter().text(
        Pos2::new(text_x, rect.top() + 104.0),
        Align2::LEFT_CENTER,
        xp_label,
        theme::ui_font(13.0),
        pal.gold,
    );
    if !card.status.is_empty() {
        ribbon(
            ui.painter(),
            Rect::from_min_size(
                Pos2::new(rect.right() - 168.0, rect.top() + 16.0),
                Vec2::new(148.0, 28.0),
            ),
            card.status,
            pal,
            now,
            reduced,
        );
    }
}

fn xp_bar(painter: &egui::Painter, rect: Rect, frac: f32, pal: &Palette) {
    painter.rect_filled(rect, CornerRadius::same(4), pal.bg_deep);
    let mut fill = rect;
    fill.set_width((rect.width() * frac.clamp(0.0, 1.0)).max(0.0));
    if fill.width() > 1.0 {
        painter.rect_filled(fill, CornerRadius::same(4), pal.gold);
        let ember_w = fill.width() * 0.25;
        let mut tip = fill;
        tip.set_left(fill.right() - ember_w);
        painter.rect_filled(tip, CornerRadius::same(4), pal.ember);
    }
    painter.rect_stroke(
        rect,
        CornerRadius::same(4),
        pen(1.0, pal.gold_dim),
        StrokeKind::Inside,
    );
}

pub fn class_card(
    ui: &mut Ui,
    pal: &Palette,
    name: &str,
    blurb: &str,
    sigil: u8,
    ink: [u8; 3],
    selected: bool,
) -> Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(196.0, 248.0), Sense::click());
    let hot = heat(ui, &resp).max(if selected { 1.0 } else { 0.0 });
    plate(ui.painter(), rect, pal, hot);
    mark_chosen(ui.painter(), rect, pal, selected);
    let color = Color32::from_rgb(ink[0], ink[1], ink[2]);
    medallion(
        ui.painter(),
        Pos2::new(rect.center().x, rect.top() + 78.0),
        52.0,
        sigil,
        color,
        pal,
    );
    ui.painter().text(
        Pos2::new(rect.center().x, rect.top() + 148.0),
        Align2::CENTER_CENTER,
        name,
        theme::display(20.0),
        if selected { pal.gold } else { pal.text },
    );
    let galley = ui.painter().layout(
        blurb.to_string(),
        theme::ui_font(13.0),
        pal.muted,
        rect.width() - 24.0,
    );
    ui.painter().galley(
        Pos2::new(rect.left() + 12.0, rect.top() + 168.0),
        galley,
        pal.muted,
    );
    resp
}

pub fn ancestry_card(
    ui: &mut Ui,
    pal: &Palette,
    name: &str,
    blurb: &str,
    selected: bool,
) -> Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(168.0, 132.0), Sense::click());
    let hot = heat(ui, &resp).max(if selected { 1.0 } else { 0.0 });
    plate(ui.painter(), rect, pal, hot);
    mark_chosen(ui.painter(), rect, pal, selected);
    ui.painter().text(
        Pos2::new(rect.left() + 14.0, rect.top() + 28.0),
        Align2::LEFT_CENTER,
        name,
        theme::display(18.0),
        if selected { pal.gold } else { pal.text },
    );
    let galley = ui.painter().layout(
        blurb.to_string(),
        theme::ui_font(13.0),
        pal.muted,
        rect.width() - 24.0,
    );
    ui.painter().galley(
        Pos2::new(rect.left() + 12.0, rect.top() + 48.0),
        galley,
        pal.muted,
    );
    resp
}

pub fn sigil_cell(ui: &mut Ui, pal: &Palette, kind: u8, ink: Color32, selected: bool) -> Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(84.0), Sense::click());
    let hot = heat(ui, &resp).max(if selected { 1.0 } else { 0.0 });
    plate(ui.painter(), rect, pal, hot);
    mark_chosen(ui.painter(), rect, pal, selected);
    medallion(ui.painter(), rect.center(), 30.0, kind, ink, pal);
    resp
}

pub fn ink_swatch(
    ui: &mut Ui,
    pal: &Palette,
    ink: [u8; 3],
    name: &str,
    selected: bool,
) -> Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(104.0, 96.0), Sense::click());
    let hot = heat(ui, &resp).max(if selected { 1.0 } else { 0.0 });
    plate(ui.painter(), rect, pal, hot);
    mark_chosen(ui.painter(), rect, pal, selected);
    let color = Color32::from_rgb(ink[0], ink[1], ink[2]);
    painter_circle(
        ui,
        rect.center() - Vec2::new(0.0, 10.0),
        18.0,
        color,
        pal,
        selected,
    );
    ui.painter().text(
        Pos2::new(rect.center().x, rect.bottom() - 16.0),
        Align2::CENTER_CENTER,
        name,
        theme::ui_font(12.0),
        pal.text,
    );
    resp
}

fn mark_chosen(painter: &egui::Painter, rect: Rect, pal: &Palette, selected: bool) {
    if !selected {
        return;
    }
    painter.rect_filled(rect, CornerRadius::same(8), theme::tint(pal.ember, 48));
    painter.rect_filled(
        Rect::from_min_max(
            Pos2::new(rect.left() + 7.0, rect.top() + 12.0),
            Pos2::new(rect.left() + 12.0, rect.bottom() - 12.0),
        ),
        CornerRadius::same(2),
        pal.ember,
    );
    painter.rect_stroke(
        rect.expand(3.0),
        CornerRadius::same(10),
        pen(3.0, pal.ember),
        StrokeKind::Outside,
    );
}

fn painter_circle(
    ui: &Ui,
    center: Pos2,
    radius: f32,
    color: Color32,
    pal: &Palette,
    selected: bool,
) {
    ui.painter().circle_filled(center, radius, color);
    ui.painter().circle_stroke(
        center,
        radius,
        pen(
            if selected { 3.0 } else { 1.5 },
            if selected { pal.gold } else { pal.gold_dim },
        ),
    );
}

pub fn step_pips(ui: &mut Ui, pal: &Palette, step: usize) {
    ui.horizontal(|ui| {
        for (i, name) in theme::STEPS.iter().enumerate() {
            let on = i == step;
            let color = if i < step {
                pal.gold
            } else if on {
                pal.ember
            } else {
                pal.muted
            };
            let label = format!("{}  {name}", i + 1);
            ui.label(
                egui::RichText::new(label)
                    .font(if on {
                        theme::display(16.0)
                    } else {
                        theme::ui_font(14.0)
                    })
                    .color(color),
            );
            if i + 1 != theme::STEPS.len() {
                ui.label(egui::RichText::new("·").color(pal.gold_dim));
            }
        }
    });
}

pub fn preview_card(
    ui: &mut Ui,
    pal: &Palette,
    name: &str,
    ancestry: &str,
    class_name: &str,
    sigil: u8,
    ink: [u8; 3],
) {
    let width = ui.available_width().clamp(220.0, 320.0);
    let (rect, _) = ui.allocate_exact_size(Vec2::new(width, 420.0), Sense::hover());
    plate(ui.painter(), rect, pal, 0.35);
    ui.painter().text(
        Pos2::new(rect.center().x, rect.top() + 28.0),
        Align2::CENTER_CENTER,
        "YOUR SEAT",
        theme::display(16.0),
        pal.gold,
    );
    let color = Color32::from_rgb(ink[0], ink[1], ink[2]);
    medallion(
        ui.painter(),
        Pos2::new(rect.center().x, rect.top() + 150.0),
        72.0,
        sigil,
        color,
        pal,
    );
    let shown = if name.trim().is_empty() {
        "Unnamed"
    } else {
        name
    };
    ui.painter().text(
        Pos2::new(rect.center().x, rect.top() + 250.0),
        Align2::CENTER_CENTER,
        shown,
        theme::display(28.0),
        pal.text,
    );
    ui.painter().text(
        Pos2::new(rect.center().x, rect.top() + 286.0),
        Align2::CENTER_CENTER,
        format!("{ancestry} · {class_name}"),
        theme::ui_font(16.0),
        pal.muted,
    );
    ui.painter().text(
        Pos2::new(rect.center().x, rect.bottom() - 36.0),
        Align2::CENTER_CENTER,
        "Stays on this computer",
        theme::ui_font(13.0),
        pal.gold_dim,
    );
}

pub fn dice_overlay(ui: &Ui, pal: &Palette, sides: u32, face: u32, age: f32, reduced: bool) {
    let settle = theme::die_settle(age, reduced);
    let rect = ui.clip_rect();
    let scrim = theme::tint(Color32::BLACK, (180.0 * settle.min(1.0)) as u8);
    ui.painter().rect_filled(rect, CornerRadius::ZERO, scrim);
    let flair = theme::flair(sides, face);
    let plate_rect = Rect::from_center_size(rect.center(), Vec2::new(300.0, 340.0));
    let hot = match flair {
        Flair::Crit => 1.0,
        Flair::Fumble => 0.65,
        Flair::None => 0.35,
    };
    plate(ui.painter(), plate_rect, pal, hot * settle);
    let spin = if settle >= 1.0 {
        0.0
    } else {
        (1.0 - settle) * 14.0
    };
    let pop = if settle > 0.72 {
        let t = ((settle - 0.72) / 0.28).clamp(0.0, 1.0);
        1.0 + (1.0 - t) * 0.18 * (t * 4.0).sin().abs()
    } else {
        1.0
    };
    let die_center = plate_rect.center() - Vec2::new(0.0, 28.0);
    let size = 132.0 * pop;
    paint_die(ui.painter(), die_center, size, spin, face, settle, pal);
    if settle > 0.66 {
        let (word, color) = match flair {
            Flair::Crit => ("CRITICAL", pal.gold),
            Flair::Fumble => ("FUMBLE", pal.danger),
            Flair::None => ("", pal.text),
        };
        ui.painter().text(
            Pos2::new(plate_rect.center().x, plate_rect.bottom() - 72.0),
            Align2::CENTER_CENTER,
            format!("d{sides}  ·  {face}"),
            theme::display(26.0),
            pal.text,
        );
        if !word.is_empty() {
            ui.painter().text(
                Pos2::new(plate_rect.center().x, plate_rect.bottom() - 40.0),
                Align2::CENTER_CENTER,
                word,
                theme::display(20.0),
                color,
            );
        }
    }
}

fn paint_die(
    painter: &egui::Painter,
    center: Pos2,
    size: f32,
    spin: f32,
    face: u32,
    settle: f32,
    pal: &Palette,
) {
    let half = size * 0.5;
    let corners = [
        Vec2::new(-half, -half),
        Vec2::new(half, -half),
        Vec2::new(half, half),
        Vec2::new(-half, half),
    ];
    painter.add(egui::Shape::convex_polygon(
        corners
            .into_iter()
            .map(|v| rotate(center, center + v, spin))
            .collect(),
        pal.bg_deep,
        pen(4.0, pal.gold),
    ));
    painter.add(egui::Shape::convex_polygon(
        corners
            .into_iter()
            .map(|v| rotate(center, center + v * 0.78, spin))
            .collect(),
        pal.panel,
        pen(2.0, pal.ember),
    ));
    if settle > 0.45 {
        painter.text(
            center,
            Align2::CENTER_CENTER,
            face.to_string(),
            theme::display(size * 0.42),
            pal.ember,
        );
    } else {
        // Motion pips, not the result, while the die is still turning.
        for offset in [Vec2::new(-16.0, -16.0), Vec2::ZERO, Vec2::new(16.0, 16.0)] {
            painter.circle_filled(rotate(center, center + offset, spin), 5.0, pal.gold);
        }
    }
}

fn rotate(origin: Pos2, point: Pos2, turns: f32) -> Pos2 {
    let v = point - origin;
    let a = turns * std::f32::consts::TAU;
    let (s, c) = a.sin_cos();
    origin + Vec2::new(c * v.x - s * v.y, s * v.x + c * v.y)
}

fn ribbon(painter: &egui::Painter, rect: Rect, word: &str, pal: &Palette, now: f64, reduced: bool) {
    let color = match word {
        "Silenced" => pal.danger,
        "Attuning" => pal.gold,
        _ => pal.ember,
    };
    let breathe = if reduced {
        1.0
    } else {
        0.75 + 0.25 * theme::pulse(now, false)
    };
    painter.rect_filled(
        rect,
        CornerRadius::same(4),
        theme::tint(color, (150.0 * breathe) as u8),
    );
    painter.rect_stroke(
        rect,
        CornerRadius::same(4),
        pen(1.0, color),
        StrokeKind::Inside,
    );
    let ink = if pal.obsidian {
        pal.bg_deep
    } else {
        Color32::from_rgb(255, 248, 236)
    };
    painter.text(
        rect.center(),
        Align2::CENTER_CENTER,
        word.to_uppercase(),
        theme::display(14.0),
        ink,
    );
}

struct Glow {
    meter: f32,
    ink: Color32,
    ember: Color32,
    now: f64,
    reduced: bool,
}

fn aura(painter: &egui::Painter, center: Pos2, radius: f32, glow: &Glow) {
    let meter = glow.meter.clamp(0.0, 1.0);
    if meter < 0.02 {
        return;
    }
    let breathe = theme::pulse(glow.now + meter as f64, glow.reduced);
    let reach = radius
        + 6.0
        + if glow.reduced {
            4.0
        } else {
            breathe * 10.0 * meter
        };
    for i in 0..3 {
        let a = (40.0 + meter * 140.0) as u8 / (i as u8 + 1);
        painter.circle_stroke(
            center,
            reach + i as f32 * 5.0,
            pen(2.0 + meter * 2.0, theme::tint(glow.ink, a)),
        );
    }
    arc(painter, center, radius + 4.0, meter, pen(3.0, glow.ember));
}

fn arc(painter: &egui::Painter, center: Pos2, radius: f32, frac: f32, stroke: Stroke) {
    let n = 24;
    let sweep = frac.clamp(0.0, 1.0);
    if sweep <= 0.01 {
        return;
    }
    let start = 0.75;
    let mut prev = polar(center, radius, start);
    for i in 1..=n {
        let t = start + sweep * (i as f32 / n as f32);
        let point = polar(center, radius, t);
        painter.line_segment([prev, point], stroke);
        prev = point;
    }
}

fn medallion(
    painter: &egui::Painter,
    center: Pos2,
    radius: f32,
    kind: u8,
    ink: Color32,
    pal: &Palette,
) {
    painter.circle_filled(center, radius + 6.0, theme::tint(ink, 50));
    painter.circle_filled(center, radius, pal.bg_deep);
    painter.circle_stroke(center, radius, pen(2.0, ink));
    painter.circle_stroke(center, radius * 0.82, pen(1.0, pal.gold_dim));
    let tile = radius / 0.36;
    let rect = Rect::from_center_size(center, Vec2::splat(tile));
    sigil::paint(painter, rect, kind, ink);
}

fn polar(center: Pos2, radius: f32, turns: f32) -> Pos2 {
    let a = turns * std::f32::consts::TAU;
    center + Vec2::new(a.cos(), a.sin()) * radius
}

fn heat(ui: &Ui, resp: &Response) -> f32 {
    let reduced = ui.style().animation_time <= 0.0;
    let time = if reduced { 0.0 } else { 0.12 };
    ui.ctx()
        .animate_bool_with_time(resp.id, resp.hovered(), time)
}

fn hover(resp: Response, tip: &str) -> Response {
    if tip.is_empty() {
        resp
    } else {
        resp.on_hover_text(tip)
    }
}

fn paint_mark(painter: &egui::Painter, rect: Rect, mark: Mark, color: Color32) {
    let c = rect.center();
    let s = pen(2.2, color);
    match mark {
        Mark::Mic | Mark::MicOff => {
            let body = Rect::from_center_size(c + Vec2::new(0.0, -4.0), Vec2::new(10.0, 16.0));
            painter.rect_stroke(body, CornerRadius::same(4), s, StrokeKind::Inside);
            painter.line_segment([c + Vec2::new(-8.0, 2.0), c + Vec2::new(-8.0, 6.0)], s);
            painter.line_segment([c + Vec2::new(8.0, 2.0), c + Vec2::new(8.0, 6.0)], s);
            painter.line_segment([c + Vec2::new(-8.0, 6.0), c + Vec2::new(8.0, 6.0)], s);
            painter.line_segment([c + Vec2::new(0.0, 6.0), c + Vec2::new(0.0, 12.0)], s);
            if matches!(mark, Mark::MicOff) {
                painter.line_segment(
                    [
                        rect.left_bottom() + Vec2::new(4.0, -4.0),
                        rect.right_top() + Vec2::new(-4.0, 4.0),
                    ],
                    pen(2.4, color),
                );
            }
        }
        Mark::Hear | Mark::Deaf => {
            painter.line_segment([c + Vec2::new(-8.0, -2.0), c + Vec2::new(-2.0, -2.0)], s);
            painter.line_segment([c + Vec2::new(-2.0, -8.0), c + Vec2::new(-2.0, 8.0)], s);
            painter.line_segment([c + Vec2::new(-2.0, -8.0), c + Vec2::new(4.0, -2.0)], s);
            painter.line_segment([c + Vec2::new(4.0, -2.0), c + Vec2::new(4.0, 6.0)], s);
            painter.line_segment([c + Vec2::new(-2.0, 8.0), c + Vec2::new(4.0, 6.0)], s);
            if matches!(mark, Mark::Hear) {
                painter.circle_stroke(c + Vec2::new(8.0, 0.0), 4.0, pen(1.6, color));
                painter.circle_stroke(c + Vec2::new(8.0, 0.0), 8.0, pen(1.4, color));
            } else {
                painter.line_segment(
                    [
                        rect.left_bottom() + Vec2::new(4.0, -4.0),
                        rect.right_top() + Vec2::new(-4.0, 4.0),
                    ],
                    pen(2.4, color),
                );
            }
        }
        Mark::Echo => {
            painter.circle_stroke(c, 4.0, s);
            painter.circle_stroke(c, 9.0, pen(1.6, color));
            painter.circle_stroke(c, 14.0, pen(1.3, color));
        }
        Mark::Noise => {
            let pts = [
                Vec2::new(-12.0, 4.0),
                Vec2::new(-6.0, -8.0),
                Vec2::new(-1.0, 8.0),
                Vec2::new(5.0, -6.0),
                Vec2::new(12.0, 3.0),
            ];
            for pair in pts.windows(2) {
                painter.line_segment([c + pair[0], c + pair[1]], s);
            }
        }
        Mark::Gain => {
            for (i, h) in [8.0, 14.0, 20.0].into_iter().enumerate() {
                let x = -10.0 + i as f32 * 10.0;
                painter.line_segment([c + Vec2::new(x, 8.0), c + Vec2::new(x, 8.0 - h)], s);
            }
        }
        Mark::Dice => {
            let die = Rect::from_center_size(c, Vec2::splat(20.0));
            painter.rect_stroke(die, CornerRadius::same(3), s, StrokeKind::Inside);
            for offset in [Vec2::new(-5.0, -5.0), Vec2::ZERO, Vec2::new(5.0, 5.0)] {
                painter.circle_filled(c + offset, 1.8, color);
            }
        }
        Mark::Talk => {
            let key = Rect::from_center_size(c, Vec2::new(18.0, 14.0));
            painter.rect_stroke(key, CornerRadius::same(2), s, StrokeKind::Inside);
            painter.line_segment([c + Vec2::new(-4.0, 1.0), c + Vec2::new(4.0, 1.0)], s);
        }
        Mark::Leave => {
            let door = Rect::from_center_size(c + Vec2::new(-2.0, 1.0), Vec2::new(14.0, 20.0));
            painter.rect_stroke(door, CornerRadius::same(2), s, StrokeKind::Inside);
            painter.circle_filled(c + Vec2::new(2.0, 2.0), 1.6, color);
            painter.line_segment([c + Vec2::new(8.0, 0.0), c + Vec2::new(14.0, 0.0)], s);
            painter.line_segment([c + Vec2::new(11.0, -3.0), c + Vec2::new(14.0, 0.0)], s);
            painter.line_segment([c + Vec2::new(11.0, 3.0), c + Vec2::new(14.0, 0.0)], s);
        }
    }
}
