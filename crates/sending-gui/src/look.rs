//! Painted chrome: light, surfaces, buttons, icons, and portraits.
//! Every mark is geometry. No picture files.

use crate::sigil;
use crate::theme::{self, Flair, Palette};
use egui::epaint::{Mesh, Shadow};
use egui::{
    Align2, Color32, CornerRadius, CursorIcon, FontId, Id, Painter, Pos2, Rect, Response, Sense,
    Shape, Stroke, StrokeKind, Ui, Vec2,
};
use std::f32::consts::{PI, TAU};

pub fn pen(width: f32, color: Color32) -> Stroke {
    Stroke::new(width, color)
}

fn lerp_color(a: Color32, b: Color32, t: f32) -> Color32 {
    let t = t.clamp(0.0, 1.0);
    let m = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * t).round() as u8;
    Color32::from_rgba_premultiplied(
        m(a.r(), b.r()),
        m(a.g(), b.g()),
        m(a.b(), b.b()),
        m(a.a(), b.a()),
    )
}

fn feather(painter: &Painter) -> f32 {
    1.0 / painter.pixels_per_point().max(0.5)
}

fn segments(radius: f32) -> usize {
    ((radius / 3.0) as usize).clamp(24, 120)
}

/// Round light: `inner` at the centre, gone at `radius`. The falloff is
/// shaped so it reads as light, not as a disc.
pub fn glow(painter: &Painter, center: Pos2, radius: f32, inner: Color32) {
    if radius <= 1.0 || inner.a() == 0 {
        return;
    }
    let stops = [
        (0.0, 1.0),
        (0.22, 0.72),
        (0.5, 0.3),
        (0.76, 0.09),
        (1.0, 0.0),
    ];
    let n = segments(radius);
    let mut mesh = Mesh::default();
    mesh.colored_vertex(center, inner);
    for &(at, a) in &stops[1..] {
        let color = inner.gamma_multiply(a);
        for i in 0..n {
            let turn = i as f32 / n as f32 * TAU;
            mesh.colored_vertex(
                center + Vec2::new(turn.cos(), turn.sin()) * radius * at,
                color,
            );
        }
    }
    let n32 = n as u32;
    for i in 0..n32 {
        mesh.add_triangle(0, 1 + i, 1 + (i + 1) % n32);
    }
    for ring in 0..(stops.len() as u32 - 2) {
        let a0 = 1 + ring * n32;
        let b0 = a0 + n32;
        for i in 0..n32 {
            let j = (i + 1) % n32;
            mesh.add_triangle(a0 + i, a0 + j, b0 + i);
            mesh.add_triangle(a0 + j, b0 + j, b0 + i);
        }
    }
    painter.add(Shape::mesh(mesh));
}

/// Outline of a rounded rectangle, clockwise from the top-left arc, with the
/// outward normal at each point.
pub fn rounded_outline(rect: Rect, radius: f32) -> Vec<(Pos2, Vec2)> {
    let r = radius
        .min(rect.width() * 0.5)
        .min(rect.height() * 0.5)
        .max(0.0);
    let corners = [
        (Pos2::new(rect.left() + r, rect.top() + r), PI),
        (Pos2::new(rect.right() - r, rect.top() + r), PI * 1.5),
        (Pos2::new(rect.right() - r, rect.bottom() - r), 0.0),
        (Pos2::new(rect.left() + r, rect.bottom() - r), PI * 0.5),
    ];
    let steps = ((r / 2.0) as usize).clamp(2, 12);
    let mut out = Vec::with_capacity(corners.len() * (steps + 1));
    for (c, start) in corners {
        for i in 0..=steps {
            let a = start + (i as f32 / steps as f32) * PI * 0.5;
            let n = Vec2::new(a.cos(), a.sin());
            out.push((c + n * r, n));
        }
    }
    out
}

/// A rounded rectangle lit from above: `top` at the top edge, `bottom` at the
/// bottom, anti-aliased by a one-pixel feather.
pub fn gradient_rect(painter: &Painter, rect: Rect, radius: f32, top: Color32, bottom: Color32) {
    if rect.width() < 1.0 || rect.height() < 1.0 {
        return;
    }
    let at = |p: Pos2| lerp_color(top, bottom, (p.y - rect.top()) / rect.height());
    let outline = rounded_outline(rect, radius);
    let f = feather(painter);
    let mut mesh = Mesh::default();
    mesh.colored_vertex(rect.center(), at(rect.center()));
    for (p, _) in &outline {
        mesh.colored_vertex(*p, at(*p));
    }
    for (p, n) in &outline {
        mesh.colored_vertex(*p + *n * f, Color32::TRANSPARENT);
    }
    let n = outline.len() as u32;
    for i in 0..n {
        let j = (i + 1) % n;
        mesh.add_triangle(0, 1 + i, 1 + j);
        mesh.add_triangle(1 + i, 1 + j, 1 + n + i);
        mesh.add_triangle(1 + j, 1 + n + j, 1 + n + i);
    }
    painter.add(Shape::mesh(mesh));
}

/// A straight hairline that fades out at both ends.
pub fn fade_line(painter: &Painter, a: Pos2, b: Pos2, color: Color32, width: f32) {
    let dir = (b - a).normalized();
    let side = Vec2::new(-dir.y, dir.x) * width * 0.5;
    let mid = a + (b - a) * 0.5;
    let mut mesh = Mesh::default();
    for (p, c) in [
        (a, Color32::TRANSPARENT),
        (mid, color),
        (b, Color32::TRANSPARENT),
    ] {
        mesh.colored_vertex(p - side, c);
        mesh.colored_vertex(p + side, c);
    }
    for k in 0..2u32 {
        let i = k * 2;
        mesh.add_triangle(i, i + 1, i + 2);
        mesh.add_triangle(i + 1, i + 3, i + 2);
    }
    painter.add(Shape::mesh(mesh));
}

pub fn shadow(painter: &Painter, rect: Rect, radius: f32, blur: f32, drop: f32, color: Color32) {
    let shape = Shadow {
        offset: [0, drop.clamp(-120.0, 120.0) as i8],
        blur: blur.clamp(0.0, 255.0) as u8,
        spread: 0,
        color,
    }
    .as_shape(rect, CornerRadius::same(radius.clamp(0.0, 255.0) as u8));
    painter.add(shape);
}

/// A raised surface: soft shadow, a lit gradient, a thin highlight on the
/// top edge, and one faint hairline. `lift` 0..1 deepens the shadow.
pub fn surface(painter: &Painter, rect: Rect, pal: &Palette, radius: f32, lift: f32) {
    shadow(
        painter,
        rect,
        radius,
        22.0 + lift * 14.0,
        8.0 + lift * 6.0,
        pal.shadow,
    );
    let (top, bottom) = if pal.obsidian {
        (
            theme::tint(theme::mix(pal.panel_hi, pal.gold, 0.04 + lift * 0.04), 238),
            theme::tint(pal.panel, 236),
        )
    } else {
        (pal.panel_hi, pal.panel)
    };
    gradient_rect(painter, rect, radius, top, bottom);
    painter.rect_stroke(
        rect,
        CornerRadius::same(radius as u8),
        pen(1.0, theme::tint(pal.gold, 24 + (lift * 30.0) as u8)),
        StrokeKind::Inside,
    );
    let inset = radius.max(12.0);
    fade_line(
        painter,
        Pos2::new(rect.left() + inset, rect.top() + 0.75),
        Pos2::new(rect.right() - inset, rect.top() + 0.75),
        theme::tint(pal.gold, if pal.obsidian { 70 } else { 40 }),
        1.0,
    );
}

/// A sunken well for lists and fields inside a surface.
pub fn well(painter: &Painter, rect: Rect, pal: &Palette, radius: f32) {
    let fill = if pal.obsidian {
        theme::tint(pal.bg_deep, 150)
    } else {
        theme::tint(pal.bg_deep, 110)
    };
    painter.rect_filled(rect, CornerRadius::same(radius as u8), fill);
}

// ---------------------------------------------------------------- backdrop

/// The room behind every page: a hearth glow on the left, a cooler corner,
/// a vignette, and a few motes of dust. Motes drift only when `moving`.
pub fn backdrop(painter: &Painter, rect: Rect, pal: &Palette, now: f64, moving: bool) {
    painter.rect_filled(rect, CornerRadius::ZERO, pal.bg);
    let big = rect.width().max(rect.height());
    let flicker = if moving {
        0.94 + 0.06 * ((now * 1.7).sin() * (now * 2.9).sin()) as f32
    } else {
        1.0
    };
    let hearth = Pos2::new(
        rect.left() + rect.width() * 0.24,
        rect.top() + rect.height() * 0.30,
    );
    let (warm, floor) = if pal.obsidian {
        (54.0, 26.0)
    } else {
        (40.0, 30.0)
    };
    glow(
        painter,
        hearth,
        big * 0.78,
        theme::tint(pal.glow, (warm * flicker) as u8),
    );
    glow(
        painter,
        Pos2::new(rect.center().x, rect.bottom() + rect.height() * 0.15),
        big * 0.6,
        theme::tint(pal.ember, (floor * flicker) as u8),
    );
    if pal.obsidian {
        glow(
            painter,
            rect.right_top() + Vec2::new(-rect.width() * 0.05, rect.height() * 0.05),
            big * 0.55,
            Color32::from_rgba_unmultiplied(40, 52, 70, 26),
        );
    }
    vignette(painter, rect, if pal.obsidian { 170 } else { 70 });
    motes(painter, rect, pal, if moving { now } else { 0.0 });
}

fn vignette(painter: &Painter, rect: Rect, strength: u8) {
    // An ellipse through the rect's corners, so the corners land on the
    // darkest ring whatever the aspect.
    let c = rect.center();
    let radii = rect.size() * 0.5 * std::f32::consts::SQRT_2;
    let n = 72usize;
    let dark = Color32::from_rgba_unmultiplied(0, 0, 0, strength);
    let rings = [
        (0.5, Color32::TRANSPARENT),
        (0.8, dark.gamma_multiply(0.4)),
        (1.0, dark),
    ];
    let mut mesh = Mesh::default();
    for (at, color) in rings {
        for i in 0..n {
            let a = i as f32 / n as f32 * TAU;
            let p = c + Vec2::new(a.cos() * radii.x, a.sin() * radii.y) * at;
            mesh.colored_vertex(p, color);
        }
    }
    let n32 = n as u32;
    for ring in 0..2u32 {
        let a0 = ring * n32;
        let b0 = a0 + n32;
        for i in 0..n32 {
            let j = (i + 1) % n32;
            mesh.add_triangle(a0 + i, a0 + j, b0 + i);
            mesh.add_triangle(a0 + j, b0 + j, b0 + i);
        }
    }
    painter.add(Shape::mesh(mesh));
}

fn hash(n: u32) -> u32 {
    let n = n.wrapping_mul(374_761_393).wrapping_add(668_265_263);
    let n = (n ^ (n >> 13)).wrapping_mul(1_274_126_177);
    n ^ (n >> 16)
}

fn unit(n: u32) -> f32 {
    (hash(n) % 10_000) as f32 / 10_000.0
}

fn motes(painter: &Painter, rect: Rect, pal: &Palette, now: f64) {
    let count = ((rect.width() * rect.height()) / 26_000.0) as u32;
    let tone = if pal.obsidian { pal.gold } else { pal.gold_dim };
    for i in 0..count.min(90) {
        let x = rect.left() + unit(i * 3 + 1) * rect.width();
        let speed = 6.0 + unit(i * 3 + 2) * 14.0;
        let span = rect.height() + 40.0;
        let y0 = unit(i * 3 + 3) * span;
        let y = rect.bottom() + 20.0 - ((y0 + now as f32 * speed) % span);
        let sway = ((now as f32 * 0.4 + i as f32) * 0.9).sin() * 6.0;
        let size = 0.8 + unit(i * 7) * 1.4;
        let alpha = (18.0 + unit(i * 11) * 40.0) as u8;
        painter.circle_filled(Pos2::new(x + sway, y), size, theme::tint(tone, alpha));
    }
}

// ----------------------------------------------------------------- text

pub fn text(
    painter: &Painter,
    pos: Pos2,
    align: Align2,
    s: &str,
    font: FontId,
    color: Color32,
) -> Rect {
    painter.text(pos, align, s, font, color)
}

/// Wrapped text whose top-left is `pos`. Returns the rect it filled.
pub fn para(
    painter: &Painter,
    pos: Pos2,
    width: f32,
    s: &str,
    font: FontId,
    color: Color32,
) -> Rect {
    let galley = painter.layout(s.to_string(), font, color, width.max(10.0));
    let rect = Rect::from_min_size(pos, galley.size());
    painter.galley(pos, galley, color);
    rect
}

/// Wrapped text centred on `center_x`, top at `top`.
pub fn para_centered(
    painter: &Painter,
    center_x: f32,
    top: f32,
    width: f32,
    s: &str,
    font: FontId,
    color: Color32,
) -> Rect {
    let mut job = egui::text::LayoutJob::simple(s.to_string(), font, color, width.max(10.0));
    job.halign = egui::Align::Center;
    let galley = painter.layout_job(job);
    let size = galley.size();
    let pos = Pos2::new(center_x, top);
    painter.galley(pos, galley, color);
    Rect::from_center_size(Pos2::new(center_x, top + size.y * 0.5), size)
}

pub fn measure(painter: &Painter, s: &str, font: FontId) -> Vec2 {
    painter
        .layout_no_wrap(s.to_string(), font, Color32::WHITE)
        .size()
}

/// The size of `s` wrapped at `width`.
pub fn measure_wrapped(painter: &Painter, s: &str, font: FontId, width: f32) -> Vec2 {
    painter
        .layout(s.to_string(), font, Color32::WHITE, width.max(10.0))
        .size()
}

/// The largest size (down to `min`) at which `s` fits in `width` on one line.
pub fn fit(
    painter: &Painter,
    s: &str,
    width: f32,
    max: f32,
    min: f32,
    make: fn(f32) -> FontId,
) -> f32 {
    let mut size = max;
    while size > min && measure(painter, s, make(size)).x > width {
        size -= 1.0;
    }
    size
}

// --------------------------------------------------------------- buttons

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tone {
    Primary,
    Secondary,
    Ghost,
}

fn heat(ui: &Ui, id: Id, on: bool) -> f32 {
    let reduced = ui.style().animation_time <= 0.0;
    ui.ctx()
        .animate_bool_with_time(id, on, if reduced { 0.0 } else { 0.14 })
}

/// A button in an exact rect. Hover lifts it; press settles it.
pub fn button_at(
    ui: &mut Ui,
    pal: &Palette,
    rect: Rect,
    id: Id,
    label: &str,
    icon: Option<Icon>,
    tone: Tone,
) -> Response {
    let resp = ui
        .interact(rect, id, Sense::click())
        .on_hover_cursor(CursorIcon::PointingHand);
    let hot = heat(ui, id.with("hot"), resp.hovered() || resp.has_focus());
    let down = resp.is_pointer_button_down_on();
    let rect = if down {
        rect.shrink(1.0)
    } else {
        rect.translate(Vec2::new(0.0, -hot))
    };
    let radius = (rect.height() * 0.5).min(14.0);
    let painter = ui.painter();
    let font = button_font(ui.ctx(), rect.height());
    let (ink, _) = match tone {
        Tone::Primary => {
            shadow(
                painter,
                rect,
                radius,
                24.0 + hot * 18.0,
                6.0,
                theme::tint(pal.ember, (70.0 + hot * 70.0) as u8),
            );
            let (top, bottom) = if down {
                (pal.ember, pal.ember_lo)
            } else {
                (
                    theme::mix(pal.ember_hi, Color32::WHITE, hot * 0.08),
                    pal.ember_lo,
                )
            };
            gradient_rect(painter, rect, radius, top, bottom);
            fade_line(
                painter,
                Pos2::new(rect.left() + radius, rect.top() + 1.0),
                Pos2::new(rect.right() - radius, rect.top() + 1.0),
                theme::tint(Color32::WHITE, 110),
                1.0,
            );
            (pal.on_ember, ())
        }
        Tone::Secondary => {
            shadow(painter, rect, radius, 14.0 + hot * 8.0, 4.0, pal.shadow);
            let top = theme::mix(pal.panel_hi, pal.gold, 0.05 + hot * 0.07);
            gradient_rect(painter, rect, radius, top, pal.panel);
            painter.rect_stroke(
                rect,
                CornerRadius::same(radius as u8),
                pen(1.0, theme::tint(pal.gold, (60.0 + hot * 90.0) as u8)),
                StrokeKind::Inside,
            );
            (pal.text, ())
        }
        Tone::Ghost => {
            if hot > 0.01 {
                painter.rect_filled(
                    rect,
                    CornerRadius::same(radius as u8),
                    theme::tint(pal.panel_hi, (170.0 * hot) as u8),
                );
            }
            (theme::mix(pal.muted, pal.text, hot), ())
        }
    };
    let label_size = measure(painter, label, font.clone());
    let icon_size = (rect.height() * 0.42).clamp(14.0, 22.0);
    let gap = if icon.is_some() && !label.is_empty() {
        10.0
    } else {
        0.0
    };
    let total = label_size.x + if icon.is_some() { icon_size + gap } else { 0.0 };
    let mut x = rect.center().x - total * 0.5;
    if let Some(icon) = icon {
        paint_icon(
            painter,
            Rect::from_center_size(
                Pos2::new(x + icon_size * 0.5, rect.center().y),
                Vec2::splat(icon_size),
            ),
            icon,
            ink,
        );
        x += icon_size + gap;
    }
    if !label.is_empty() {
        painter.text(
            Pos2::new(x, rect.center().y),
            Align2::LEFT_CENTER,
            label,
            font,
            ink,
        );
    }
    resp
}

fn button_font(ctx: &egui::Context, height: f32) -> FontId {
    if height >= 52.0 {
        theme::display(theme::scale(ctx.content_rect().width(), 18.0, 21.0))
    } else {
        theme::strong(if height >= 40.0 { 16.0 } else { 15.0 })
    }
}

/// How wide [`button_at`] needs to be for `label` at `height`.
pub fn button_width(painter: &Painter, label: &str, icon: bool, height: f32) -> f32 {
    let font = button_font(painter.ctx(), height);
    let icon_w = if icon {
        (height * 0.42).clamp(14.0, 22.0) + 10.0
    } else {
        0.0
    };
    measure(painter, label, font).x + icon_w + height.max(32.0) * 0.9
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Round {
    /// Ready and doing its job (mic open, sound on).
    Plain,
    /// Switched off by you (muted, deafened). Shown in red with a slash.
    Off,
    /// Lit by an action in progress (push to talk held, tray open).
    Lit,
    /// Leaves the call.
    Leave,
}

/// A round control for the call dock.
pub fn round_button(
    ui: &mut Ui,
    pal: &Palette,
    center: Pos2,
    radius: f32,
    id: Id,
    icon: Icon,
    state: Round,
) -> Response {
    let rect = Rect::from_center_size(center, Vec2::splat(radius * 2.0));
    let resp = ui
        .interact(rect, id, Sense::click())
        .on_hover_cursor(CursorIcon::PointingHand);
    let hot = heat(ui, id.with("hot"), resp.hovered());
    let down = resp.is_pointer_button_down_on();
    let r = if down {
        radius - 1.5
    } else {
        radius + hot * 1.5
    };
    let painter = ui.painter();
    let (fill_top, fill_bottom, ring, ink, halo) = match state {
        Round::Plain => (
            theme::mix(pal.panel_hi, pal.gold, 0.06 + hot * 0.08),
            pal.panel,
            theme::tint(pal.gold, (50.0 + hot * 80.0) as u8),
            pal.text,
            pal.shadow,
        ),
        Round::Off => (
            theme::mix(pal.panel_hi, pal.danger, 0.32 + hot * 0.1),
            theme::mix(pal.panel, pal.danger, 0.18),
            theme::tint(pal.danger, 200),
            theme::mix(pal.danger, Color32::WHITE, 0.25),
            theme::tint(pal.danger, 70),
        ),
        Round::Lit => (
            pal.ember_hi,
            pal.ember_lo,
            theme::tint(pal.ember_hi, 220),
            pal.on_ember,
            theme::tint(pal.ember, 120),
        ),
        Round::Leave => (
            theme::mix(pal.danger, Color32::WHITE, 0.1 + hot * 0.08),
            theme::mix(pal.danger, Color32::BLACK, 0.22),
            theme::tint(pal.danger, 220),
            Color32::from_rgb(255, 246, 240),
            theme::tint(pal.danger, 90),
        ),
    };
    let disc = Rect::from_center_size(center, Vec2::splat(r * 2.0));
    shadow(painter, disc, r, 18.0 + hot * 10.0, 5.0, halo);
    gradient_rect(painter, disc, r, fill_top, fill_bottom);
    painter.circle_stroke(center, r - 0.5, pen(1.0, ring));
    let size = r * 0.95;
    paint_icon(
        painter,
        Rect::from_center_size(center, Vec2::splat(size)),
        icon,
        ink,
    );
    resp
}

/// A quiet square icon button for bars (settings, close).
pub fn icon_button(
    ui: &mut Ui,
    pal: &Palette,
    rect: Rect,
    id: Id,
    icon: Icon,
    tip: &str,
) -> Response {
    let resp = ui
        .interact(rect, id, Sense::click())
        .on_hover_cursor(CursorIcon::PointingHand);
    let hot = heat(ui, id.with("hot"), resp.hovered());
    let painter = ui.painter();
    if hot > 0.01 {
        painter.rect_filled(
            rect,
            CornerRadius::same(10),
            theme::tint(pal.panel_hi, (190.0 * hot) as u8),
        );
    }
    paint_icon(
        painter,
        Rect::from_center_size(rect.center(), Vec2::splat(rect.height() * 0.5)),
        icon,
        theme::mix(pal.muted, pal.gold, hot),
    );
    if tip.is_empty() {
        resp
    } else {
        resp.on_hover_text(tip)
    }
}

/// The encryption lock. Small, gold, and always in the same corner.
pub fn lock_badge(
    ui: &mut Ui,
    pal: &Palette,
    right_center: Pos2,
    label: &str,
    open: bool,
) -> Response {
    let font = theme::strong(14.0);
    let w = measure(ui.painter(), label, font.clone()).x + 48.0;
    let rect = Rect::from_min_size(
        Pos2::new(right_center.x - w, right_center.y - 17.0),
        Vec2::new(w, 34.0),
    );
    let id = ui.id().with("lock-badge");
    let resp = ui
        .interact(rect, id, Sense::click())
        .on_hover_cursor(CursorIcon::PointingHand);
    let hot = heat(ui, id.with("hot"), resp.hovered() || open);
    let painter = ui.painter();
    painter.rect_filled(
        rect,
        CornerRadius::same(17),
        theme::tint(pal.gold, (18.0 + hot * 22.0) as u8),
    );
    painter.rect_stroke(
        rect,
        CornerRadius::same(17),
        pen(1.0, theme::tint(pal.gold, (60.0 + hot * 80.0) as u8)),
        StrokeKind::Inside,
    );
    paint_icon(
        painter,
        Rect::from_center_size(
            Pos2::new(rect.left() + 21.0, rect.center().y),
            Vec2::splat(17.0),
        ),
        Icon::Lock,
        pal.gold,
    );
    painter.text(
        Pos2::new(rect.left() + 36.0, rect.center().y),
        Align2::LEFT_CENTER,
        label,
        font,
        pal.gold,
    );
    resp
}

/// A small rounded label.
pub fn chip(
    painter: &Painter,
    left_center: Pos2,
    label: &str,
    color: Color32,
    pal: &Palette,
) -> Rect {
    let font = theme::strong(12.0);
    let size = measure(painter, label, font.clone());
    let rect = Rect::from_min_size(
        Pos2::new(left_center.x, left_center.y - 10.0),
        Vec2::new(size.x + 16.0, 20.0),
    );
    painter.rect_filled(
        rect,
        CornerRadius::same(10),
        theme::tint(color, if pal.obsidian { 34 } else { 40 }),
    );
    painter.text(rect.center(), Align2::CENTER_CENTER, label, font, color);
    rect
}

/// An on/off switch with a label to its left, filling `rect`.
pub fn switch(
    ui: &mut Ui,
    pal: &Palette,
    rect: Rect,
    id: Id,
    on: &mut bool,
    label: &str,
    detail: &str,
) -> Response {
    let mut resp = ui
        .interact(rect, id, Sense::click())
        .on_hover_cursor(CursorIcon::PointingHand);
    if resp.clicked() {
        *on = !*on;
        resp.mark_changed();
    }
    let t = heat(ui, id.with("knob"), *on);
    let hot = heat(ui, id.with("hot"), resp.hovered());
    let painter = ui.painter();
    let track = Rect::from_center_size(
        Pos2::new(rect.right() - 24.0, rect.center().y),
        Vec2::new(44.0, 24.0),
    );
    let off_fill = theme::tint(pal.bg_deep, 200);
    gradient_rect(
        painter,
        track,
        12.0,
        lerp_color(off_fill, pal.ember_hi, t),
        lerp_color(off_fill, pal.ember_lo, t),
    );
    painter.rect_stroke(
        track,
        CornerRadius::same(12),
        pen(1.0, theme::tint(pal.gold, (50.0 + hot * 70.0) as u8)),
        StrokeKind::Inside,
    );
    let knob = Pos2::new(track.left() + 12.0 + t * 20.0, track.center().y);
    painter.circle_filled(
        knob + Vec2::new(0.0, 1.0),
        9.0,
        theme::tint(Color32::BLACK, 80),
    );
    painter.circle_filled(knob, 9.0, theme::mix(pal.text, Color32::WHITE, 0.3));
    let text_w = rect.width() - 70.0;
    if detail.is_empty() {
        painter.text(
            Pos2::new(rect.left(), rect.center().y),
            Align2::LEFT_CENTER,
            label,
            theme::strong(15.0),
            pal.text,
        );
    } else {
        painter.text(
            Pos2::new(rect.left(), rect.center().y - 10.0),
            Align2::LEFT_CENTER,
            label,
            theme::strong(15.0),
            pal.text,
        );
        let galley = painter.layout(detail.to_string(), theme::ui_font(13.5), pal.faint, text_w);
        painter.galley(
            Pos2::new(rect.left(), rect.center().y + 1.0),
            galley,
            pal.faint,
        );
    }
    resp
}

/// Pick one of a few words. Returns the newly picked index.
pub fn segmented(
    ui: &mut Ui,
    pal: &Palette,
    rect: Rect,
    id: Id,
    options: &[&str],
    selected: usize,
) -> Option<usize> {
    let painter = ui.painter().clone();
    well(&painter, rect, pal, 12.0);
    let n = options.len().max(1) as f32;
    let w = rect.width() / n;
    let reduced = ui.style().animation_time <= 0.0;
    let x = ui.ctx().animate_value_with_time(
        id.with("slide"),
        selected as f32,
        if reduced { 0.0 } else { 0.18 },
    );
    let pill = Rect::from_min_size(
        Pos2::new(rect.left() + 3.0 + x * w, rect.top() + 3.0),
        Vec2::new(w - 6.0, rect.height() - 6.0),
    );
    shadow(&painter, pill, 9.0, 10.0, 2.0, pal.shadow);
    gradient_rect(
        &painter,
        pill,
        9.0,
        theme::mix(pal.panel_hi, pal.gold, 0.1),
        pal.panel_hi,
    );
    painter.rect_stroke(
        pill,
        CornerRadius::same(9),
        pen(1.0, theme::tint(pal.gold, 90)),
        StrokeKind::Inside,
    );
    let mut picked = None;
    for (i, label) in options.iter().enumerate() {
        let cell = Rect::from_min_size(
            Pos2::new(rect.left() + i as f32 * w, rect.top()),
            Vec2::new(w, rect.height()),
        );
        let resp = ui
            .interact(cell, id.with(i), Sense::click())
            .on_hover_cursor(CursorIcon::PointingHand);
        if resp.clicked() && i != selected {
            picked = Some(i);
        }
        let color = if i == selected {
            pal.text
        } else if resp.hovered() {
            theme::mix(pal.muted, pal.text, 0.5)
        } else {
            pal.muted
        };
        painter.text(
            cell.center(),
            Align2::CENTER_CENTER,
            *label,
            theme::strong(14.5),
            color,
        );
    }
    picked
}

// ----------------------------------------------------------- portraits

/// A character's round seal: lit stone, a gold rim, and their sigil in ink.
pub fn medallion(painter: &Painter, center: Pos2, r: f32, kind: u8, rgb: [u8; 3], pal: &Palette) {
    let ink = theme::ink(rgb);
    let bright = theme::ink_glow(rgb, pal);
    painter.circle_filled(
        center + Vec2::new(0.0, r * 0.1),
        r * 1.04,
        theme::tint(Color32::BLACK, if pal.obsidian { 110 } else { 40 }),
    );
    let disc = Rect::from_center_size(center, Vec2::splat(r * 2.0));
    let (top, bottom) = if pal.obsidian {
        (
            theme::mix(pal.panel_hi, ink, 0.45),
            theme::mix(pal.bg_deep, ink, 0.12),
        )
    } else {
        (
            theme::mix(pal.panel_hi, ink, 0.18),
            theme::mix(pal.bg_deep, ink, 0.3),
        )
    };
    gradient_rect(painter, disc, r, top, bottom);
    glow(
        painter,
        center - Vec2::new(r * 0.2, r * 0.3),
        r * 0.85,
        theme::tint(bright, if pal.obsidian { 46 } else { 30 }),
    );
    painter.circle_stroke(
        center,
        r - 0.5,
        pen(
            (r * 0.05).clamp(1.5, 3.0),
            theme::mix(pal.gold_dim, pal.gold, 0.5),
        ),
    );
    painter.circle_stroke(center, r * 0.86, pen(1.0, theme::tint(bright, 70)));
    sigil::paint(
        painter,
        Rect::from_center_size(center, Vec2::splat(r * 1.5)),
        kind,
        bright,
    );
}

/// Light around someone who is speaking. `level` 0..1. Without a clock
/// the rings hold still.
pub fn aura(
    painter: &Painter,
    center: Pos2,
    r: f32,
    level: f32,
    rgb: [u8; 3],
    pal: &Palette,
    clock: Option<f64>,
) {
    let level = level.clamp(0.0, 1.0);
    if level < 0.02 {
        return;
    }
    let bright = theme::ink_glow(rgb, pal);
    let warm = theme::mix(pal.ember_hi, bright, 0.35);
    let breathe = clock.map_or(0.5, |now| 0.5 + 0.5 * ((now * 5.2).sin() as f32));
    glow(
        painter,
        center,
        r * (1.7 + 0.35 * level),
        theme::tint(warm, (40.0 + 120.0 * level) as u8),
    );
    painter.circle_stroke(
        center,
        r + 4.0 + 3.0 * level * breathe,
        pen(2.5, theme::tint(pal.ember_hi, (90.0 + 160.0 * level) as u8)),
    );
    painter.circle_stroke(
        center,
        r + 10.0 + 6.0 * level * breathe,
        pen(1.5, theme::tint(warm, (40.0 + 80.0 * level) as u8)),
    );
}

pub struct Seat<'a> {
    pub name: &'a str,
    pub line: &'a str,
    pub level: u32,
    pub sigil: u8,
    pub ink: [u8; 3],
    /// Smoothed 0..1 voice level.
    pub voice: f32,
    pub me: bool,
    pub muted: bool,
    pub joining: bool,
}

/// One person at the table, drawn into `rect`.
pub fn seat_card(
    painter: &Painter,
    pal: &Palette,
    rect: Rect,
    seat: &Seat<'_>,
    now: f64,
    reduced: bool,
) {
    let speaking = !seat.muted && seat.voice > 0.12;
    let level = if seat.muted {
        0.0
    } else {
        ((seat.voice - 0.06) / 0.5).clamp(0.0, 1.0)
    };
    if speaking {
        shadow(
            painter,
            rect,
            20.0,
            34.0,
            0.0,
            theme::tint(pal.ember, (60.0 * level + 20.0) as u8),
        );
    }
    surface(painter, rect, pal, 20.0, if speaking { 0.6 } else { 0.0 });
    if speaking {
        painter.rect_stroke(
            rect,
            CornerRadius::same(20),
            pen(1.5, theme::tint(pal.ember_hi, (80.0 + 140.0 * level) as u8)),
            StrokeKind::Inside,
        );
    }
    let r = (rect.width() * 0.27).min(rect.height() * 0.24).max(22.0);
    let center = Pos2::new(rect.center().x, rect.top() + rect.height() * 0.42);
    aura(
        painter,
        center,
        r,
        level,
        seat.ink,
        pal,
        (!reduced).then_some(now),
    );
    medallion(painter, center, r, seat.sigil, seat.ink, pal);
    if seat.me && seat.muted {
        let badge = center + Vec2::new(r * 0.72, r * 0.72);
        let br = (r * 0.3).clamp(11.0, 18.0);
        painter.circle_filled(badge, br + 2.0, pal.bg_deep);
        painter.circle_filled(badge, br, theme::mix(pal.panel, pal.danger, 0.4));
        paint_icon(
            painter,
            Rect::from_center_size(badge, Vec2::splat(br * 1.3)),
            Icon::MicOff,
            Color32::from_rgb(255, 236, 228),
        );
    }
    if seat.me {
        chip(
            painter,
            Pos2::new(rect.left() + 14.0, rect.top() + 22.0),
            "YOU",
            pal.gold,
            pal,
        );
    }
    let name_size = (rect.width() * 0.095).clamp(16.0, 26.0);
    let name_y = center.y + r + 14.0 + name_size * 0.6;
    let shown = fit_name(painter, seat.name, rect.width() - 24.0, name_size);
    painter.text(
        Pos2::new(rect.center().x, name_y),
        Align2::CENTER_CENTER,
        &shown,
        theme::display(name_size),
        if speaking {
            theme::mix(pal.text, pal.ember_hi, 0.35)
        } else {
            pal.text
        },
    );
    let sub_size = (rect.width() * 0.06).clamp(13.0, 15.5);
    let sub = if seat.joining {
        "Pulling up a chair…".to_string()
    } else if seat.level == 0 {
        if seat.line.is_empty() {
            "Just a voice for now".to_string()
        } else {
            seat.line.to_string()
        }
    } else if seat.line.is_empty() {
        format!("Level {}", seat.level)
    } else {
        format!("{}  ·  Lv {}", seat.line, seat.level)
    };
    painter.text(
        Pos2::new(rect.center().x, name_y + name_size * 0.6 + 12.0),
        Align2::CENTER_CENTER,
        sub,
        theme::ui_font(sub_size),
        if seat.joining { pal.faint } else { pal.muted },
    );
}

fn fit_name(painter: &Painter, name: &str, width: f32, size: f32) -> String {
    let font = theme::display(size);
    if measure(painter, name, font.clone()).x <= width {
        return name.to_string();
    }
    let mut out: String = name.to_string();
    while out.chars().count() > 2 {
        out.pop();
        let tried = format!("{}…", out.trim_end());
        if measure(painter, &tried, font.clone()).x <= width {
            return tried;
        }
    }
    out
}

/// A level track: gold that warms to ember at the tip.
pub fn xp_bar(painter: &Painter, rect: Rect, frac: f32, pal: &Palette) {
    let r = rect.height() * 0.5;
    well(painter, rect, pal, r);
    let mut fill = rect;
    fill.set_width((rect.width() * frac.clamp(0.0, 1.0)).max(rect.height()));
    if frac > 0.0 {
        shadow(painter, fill, r, 12.0, 0.0, theme::tint(pal.ember, 70));
        gradient_rect(
            painter,
            fill,
            r,
            pal.gold,
            theme::mix(pal.gold, pal.ember, 0.55),
        );
        glow(
            painter,
            Pos2::new(fill.right() - r, fill.center().y),
            r * 3.0,
            theme::tint(pal.ember_hi, 120),
        );
    }
}

/// Rotating rune rings, for "waiting" pages. A medallion sits in the middle.
pub fn ward(painter: &Painter, center: Pos2, r: f32, pal: &Palette, now: f64, reduced: bool) {
    let t = if reduced { 0.0 } else { now as f32 };
    glow(
        painter,
        center,
        r * 2.6,
        theme::tint(pal.glow, if pal.obsidian { 54 } else { 40 }),
    );
    if !reduced {
        for k in 0..2 {
            let phase = ((t * 0.45 + k as f32 * 0.5) % 1.0).clamp(0.0, 1.0);
            let rr = r * (1.08 + phase * 0.9);
            painter.circle_stroke(
                center,
                rr,
                pen(
                    1.5,
                    theme::tint(pal.ember_hi, ((1.0 - phase) * 120.0) as u8),
                ),
            );
        }
    }
    let ring = r * 1.28;
    painter.circle_stroke(center, ring, pen(1.0, theme::tint(pal.gold, 80)));
    let ticks = 36;
    for i in 0..ticks {
        let a = i as f32 / ticks as f32 * TAU + t * 0.12;
        let long = i % 3 == 0;
        let inner = ring - if long { 7.0 } else { 3.5 };
        let p0 = center + Vec2::new(a.cos(), a.sin()) * inner;
        let p1 = center + Vec2::new(a.cos(), a.sin()) * ring;
        painter.line_segment(
            [p0, p1],
            pen(1.2, theme::tint(pal.gold, if long { 150 } else { 80 })),
        );
    }
    let outer = r * 1.52;
    for i in 0..6 {
        let a0 = i as f32 / 6.0 * TAU - t * 0.2;
        arc(
            painter,
            center,
            outer,
            a0,
            a0 + TAU / 6.0 * 0.62,
            pen(1.5, theme::tint(pal.gold, 110)),
        );
    }
}

fn arc(painter: &Painter, center: Pos2, r: f32, a0: f32, a1: f32, stroke: Stroke) {
    let n = (((a1 - a0).abs() * r / 4.0) as usize).clamp(6, 96);
    let points: Vec<Pos2> = (0..=n)
        .map(|i| {
            let a = a0 + (a1 - a0) * i as f32 / n as f32;
            center + Vec2::new(a.cos(), a.sin()) * r
        })
        .collect();
    painter.add(Shape::line(points, stroke));
}

// ---------------------------------------------------------------- dice

#[allow(clippy::too_many_arguments)]
pub fn dice_overlay(
    painter: &Painter,
    rect: Rect,
    pal: &Palette,
    sides: u32,
    face: u32,
    age: f32,
    reduced: bool,
    who: Option<&str>,
) {
    let settle = theme::die_settle(age, reduced);
    let fade_out = if reduced {
        1.0
    } else {
        (1.0 - ((age - 2.3) / 0.5)).clamp(0.0, 1.0)
    };
    let a = settle.min(0.4) / 0.4 * fade_out;
    painter.rect_filled(
        rect,
        CornerRadius::ZERO,
        theme::tint(Color32::BLACK, (150.0 * a) as u8),
    );
    let flair = theme::flair(sides, face);
    let center = rect.center() - Vec2::new(0.0, 20.0);
    let burst = match flair {
        Flair::Crit => pal.gold,
        Flair::Fumble => pal.danger,
        Flair::None => pal.ember,
    };
    glow(
        painter,
        center,
        220.0 * (0.6 + settle * 0.4),
        theme::tint(burst, (110.0 * a) as u8),
    );
    let spin = if settle >= 1.0 {
        0.0
    } else {
        (1.0 - settle).powi(2) * 9.0
    };
    let pop = if settle > 0.72 {
        let k = ((settle - 0.72) / 0.28).clamp(0.0, 1.0);
        1.0 + (1.0 - k) * 0.16 * (k * 4.0).sin().abs()
    } else {
        1.0
    };
    let r = (rect.height().min(rect.width()) * 0.15).clamp(78.0, 124.0) * pop;
    let hex: Vec<Pos2> = (0..6)
        .map(|i| {
            let ang = (i as f32 / 6.0 + spin) * TAU - PI / 2.0;
            center + Vec2::new(ang.cos(), ang.sin()) * r
        })
        .collect();
    let alpha = |c: Color32| c.gamma_multiply(fade_out);
    painter.add(Shape::convex_polygon(
        hex.clone(),
        alpha(pal.bg_deep),
        pen(3.0, alpha(pal.gold)),
    ));
    let tri: Vec<Pos2> = (0..3)
        .map(|i| {
            let ang = (i as f32 / 3.0 + spin) * TAU - PI / 2.0;
            center + Vec2::new(ang.cos(), ang.sin()) * r * 0.66
        })
        .collect();
    painter.add(Shape::closed_line(
        tri.clone(),
        pen(1.5, alpha(theme::tint(pal.ember, 200))),
    ));
    for (i, p) in tri.iter().enumerate() {
        painter.line_segment(
            [*p, hex[i * 2]],
            pen(1.0, alpha(theme::tint(pal.gold, 120))),
        );
    }
    if settle > 0.45 {
        painter.text(
            center,
            Align2::CENTER_CENTER,
            face.to_string(),
            theme::display(r * 0.62),
            alpha(pal.text),
        );
    }
    if settle > 0.66 {
        let (word, color) = match flair {
            Flair::Crit => ("Critical!", pal.gold),
            Flair::Fumble => ("Fumble", pal.danger),
            Flair::None => ("", pal.text),
        };
        painter.text(
            Pos2::new(center.x, center.y + r + 34.0),
            Align2::CENTER_CENTER,
            match who {
                Some(name) => format!("{name} rolled a d{sides}"),
                None => format!("Rolled a d{sides}"),
            },
            theme::strong(18.0),
            alpha(pal.muted),
        );
        if !word.is_empty() {
            painter.text(
                Pos2::new(center.x, center.y + r + 66.0),
                Align2::CENTER_CENTER,
                word,
                theme::display(28.0),
                alpha(color),
            );
        }
    }
}

// --------------------------------------------------------------- icons

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Icon {
    Mic,
    MicOff,
    Headphones,
    HeadphonesOff,
    Leave,
    Dice,
    File,
    Star,
    Gear,
    Lock,
    Copy,
    Paste,
    Spark,
    Check,
    Edit,
    Back,
    Chevron,
    Close,
    Satchel,
    People,
    Shield,
    Folder,
    Hold,
}

/// Draw an icon on a 24-unit grid scaled into `rect`. One stroke weight for
/// every icon, so the set reads as a family.
pub fn paint_icon(painter: &Painter, rect: Rect, icon: Icon, color: Color32) {
    let s = rect.width().min(rect.height()) / 24.0;
    let o = rect.center() - Vec2::splat(12.0 * s);
    let p = |x: f32, y: f32| o + Vec2::new(x * s, y * s);
    let w = (1.9 * s).clamp(1.3, 3.2);
    let st = pen(w, color);
    let line = |pts: &[(f32, f32)]| {
        painter.add(Shape::line(pts.iter().map(|&(x, y)| p(x, y)).collect(), st));
    };
    let closed = |pts: &[(f32, f32)]| {
        painter.add(Shape::closed_line(
            pts.iter().map(|&(x, y)| p(x, y)).collect(),
            st,
        ));
    };
    let ring =
        |cx: f32, cy: f32, r: f32, a0: f32, a1: f32| arc(painter, p(cx, cy), r * s, a0, a1, st);
    let rrect = |x0: f32, y0: f32, x1: f32, y1: f32, r: f32| {
        painter.rect_stroke(
            Rect::from_min_max(p(x0, y0), p(x1, y1)),
            CornerRadius::same((r * s) as u8),
            st,
            StrokeKind::Middle,
        );
    };
    let slash = || {
        painter.line_segment([p(4.0, 3.5), p(20.0, 20.5)], pen(w * 1.05, color));
    };
    match icon {
        Icon::Mic | Icon::MicOff => {
            rrect(9.0, 3.0, 15.0, 14.5, 3.0);
            ring(12.0, 11.0, 6.5, 0.0, PI);
            line(&[(12.0, 17.5), (12.0, 21.0)]);
            line(&[(8.5, 21.0), (15.5, 21.0)]);
            if icon == Icon::MicOff {
                slash();
            }
        }
        Icon::Headphones | Icon::HeadphonesOff => {
            ring(12.0, 13.0, 8.0, PI, TAU);
            line(&[(4.0, 13.0), (4.0, 17.0)]);
            line(&[(20.0, 13.0), (20.0, 17.0)]);
            rrect(4.0, 13.5, 8.0, 20.5, 2.0);
            rrect(16.0, 13.5, 20.0, 20.5, 2.0);
            if icon == Icon::HeadphonesOff {
                slash();
            }
        }
        Icon::Leave => {
            line(&[(13.0, 4.0), (5.5, 4.0), (5.5, 20.0), (13.0, 20.0)]);
            line(&[(10.0, 12.0), (20.5, 12.0)]);
            line(&[(16.5, 8.0), (20.5, 12.0), (16.5, 16.0)]);
        }
        Icon::Dice => {
            let hex: Vec<(f32, f32)> = (0..6)
                .map(|i| {
                    let a = i as f32 / 6.0 * TAU - PI / 2.0;
                    (12.0 + a.cos() * 9.0, 12.0 + a.sin() * 9.0)
                })
                .collect();
            closed(&hex);
            closed(&[(12.0, 6.5), (17.0, 15.0), (7.0, 15.0)]);
            line(&[(12.0, 3.0), (12.0, 6.5)]);
            line(&[(4.2, 16.5), (7.0, 15.0)]);
            line(&[(19.8, 16.5), (17.0, 15.0)]);
        }
        Icon::File => {
            closed(&[
                (6.0, 3.0),
                (14.0, 3.0),
                (19.0, 8.0),
                (19.0, 21.0),
                (6.0, 21.0),
            ]);
            line(&[(14.0, 3.0), (14.0, 8.0), (19.0, 8.0)]);
            line(&[(9.0, 13.0), (16.0, 13.0)]);
            line(&[(9.0, 17.0), (14.0, 17.0)]);
        }
        Icon::Star => {
            let pts: Vec<(f32, f32)> = (0..10)
                .map(|i| {
                    let a = i as f32 / 10.0 * TAU - PI / 2.0;
                    let r = if i % 2 == 0 { 9.5 } else { 4.2 };
                    (12.0 + a.cos() * r, 12.8 + a.sin() * r)
                })
                .collect();
            closed(&pts);
        }
        Icon::Gear => {
            painter.circle_stroke(p(12.0, 12.0), 3.2 * s, st);
            painter.circle_stroke(p(12.0, 12.0), 6.6 * s, st);
            for i in 0..8 {
                let a = i as f32 / 8.0 * TAU;
                let (c, sn) = (a.cos(), a.sin());
                painter.line_segment(
                    [
                        p(12.0 + c * 6.6, 12.0 + sn * 6.6),
                        p(12.0 + c * 9.6, 12.0 + sn * 9.6),
                    ],
                    pen(w * 1.5, color),
                );
            }
        }
        Icon::Lock => {
            rrect(5.0, 10.5, 19.0, 21.0, 2.5);
            ring(12.0, 9.5, 4.5, PI, TAU);
            line(&[(7.5, 9.5), (7.5, 10.5)]);
            line(&[(16.5, 9.5), (16.5, 10.5)]);
            painter.circle_filled(p(12.0, 15.2), 1.4 * s, color);
            line(&[(12.0, 15.5), (12.0, 18.0)]);
        }
        Icon::Copy => {
            rrect(8.5, 8.5, 20.0, 20.0, 2.5);
            line(&[
                (15.5, 5.5),
                (15.5, 4.0),
                (4.0, 4.0),
                (4.0, 15.5),
                (5.5, 15.5),
            ]);
        }
        Icon::Paste => {
            rrect(5.0, 5.0, 19.0, 21.0, 2.5);
            rrect(9.0, 3.0, 15.0, 7.0, 1.5);
            line(&[(8.5, 12.0), (15.5, 12.0)]);
            line(&[(8.5, 16.0), (13.5, 16.0)]);
        }
        Icon::Spark => {
            let fill = |pts: [(f32, f32); 4]| {
                painter.add(Shape::convex_polygon(
                    pts.iter().map(|&(x, y)| p(x, y)).collect(),
                    color,
                    Stroke::NONE,
                ));
            };
            fill([(12.0, 2.0), (14.0, 12.0), (12.0, 22.0), (10.0, 12.0)]);
            fill([(2.0, 12.0), (12.0, 10.0), (22.0, 12.0), (12.0, 14.0)]);
            painter.circle_filled(p(19.0, 5.0), 1.5 * s, color);
            painter.circle_filled(p(5.0, 19.5), 1.1 * s, color);
        }
        Icon::Check => line(&[(5.0, 12.5), (10.0, 17.5), (19.0, 7.0)]),
        Icon::Edit => {
            closed(&[
                (15.5, 4.5),
                (19.5, 8.5),
                (9.0, 19.0),
                (4.5, 19.5),
                (5.0, 15.0),
            ]);
            line(&[(13.0, 7.0), (17.0, 11.0)]);
        }
        Icon::Back => line(&[(15.0, 5.0), (8.0, 12.0), (15.0, 19.0)]),
        Icon::Chevron => line(&[(9.0, 5.0), (16.0, 12.0), (9.0, 19.0)]),
        Icon::Close => {
            line(&[(6.0, 6.0), (18.0, 18.0)]);
            line(&[(18.0, 6.0), (6.0, 18.0)]);
        }
        Icon::Satchel => {
            rrect(4.0, 9.0, 20.0, 21.0, 3.0);
            ring(12.0, 9.0, 4.0, PI, TAU);
            line(&[(4.0, 13.5), (20.0, 13.5)]);
            rrect(10.5, 12.5, 13.5, 16.0, 1.0);
        }
        Icon::People => {
            painter.circle_stroke(p(9.0, 8.5), 3.5 * s, st);
            ring(9.0, 20.5, 6.5, PI, TAU);
            painter.circle_stroke(p(16.5, 9.5), 2.8 * s, st);
            ring(17.0, 20.0, 5.0, PI * 1.25, TAU);
        }
        Icon::Shield => {
            closed(&[
                (12.0, 3.0),
                (19.5, 6.0),
                (19.0, 13.0),
                (12.0, 21.0),
                (5.0, 13.0),
                (4.5, 6.0),
            ]);
            line(&[(8.5, 12.0), (11.0, 14.5), (15.5, 9.5)]);
        }
        Icon::Folder => {
            closed(&[
                (3.5, 6.0),
                (9.5, 6.0),
                (11.5, 8.5),
                (20.5, 8.5),
                (20.5, 19.5),
                (3.5, 19.5),
            ]);
        }
        Icon::Hold => {
            rrect(3.5, 7.0, 20.5, 17.0, 3.0);
            line(&[(8.0, 12.0), (16.0, 12.0)]);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rounded_outline_stays_on_the_rect_and_faces_out() {
        let rect = Rect::from_min_size(Pos2::new(10.0, 20.0), Vec2::new(100.0, 40.0));
        let pts = rounded_outline(rect, 12.0);
        assert!(pts.len() >= 12);
        for (p, n) in &pts {
            assert!(rect.expand(0.01).contains(*p), "{p:?}");
            assert!(
                (*p - rect.center()).dot(*n) > 0.0,
                "normal points inward at {p:?}"
            );
            assert!((n.length() - 1.0).abs() < 1e-3);
        }
        // A radius larger than the rect is clamped to a pill.
        let pill = rounded_outline(rect, 500.0);
        for (p, _) in &pill {
            assert!(rect.expand(0.01).contains(*p));
        }
    }

    #[test]
    fn colours_blend_in_premultiplied_space() {
        let a = Color32::from_rgba_premultiplied(0, 0, 0, 0);
        let b = Color32::from_rgba_premultiplied(200, 100, 50, 200);
        let mid = lerp_color(a, b, 0.5);
        assert_eq!(mid, Color32::from_rgba_premultiplied(100, 50, 25, 100));
        assert_eq!(lerp_color(a, b, 2.0), b);
    }
}
