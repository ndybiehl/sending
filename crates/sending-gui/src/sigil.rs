//! Procedural marks. Circles, stars, and polygons drawn from math.
//! Nothing here is a picture of a published game.

use egui::{Color32, Painter, Pos2, Rect, Stroke, Vec2};

pub fn paint(painter: &Painter, rect: Rect, kind: u8, color: Color32) {
    let c = rect.center();
    let r = rect.width().min(rect.height()) * 0.36;
    if r < 2.0 {
        return;
    }
    let weight = (r * 0.09).clamp(1.6_f32, 5.0_f32);
    let stroke = Stroke::new(weight, color);
    match kind % 12 {
        0 => cross(painter, c, r, stroke),
        1 => diamond(painter, c, r, stroke),
        2 => star(painter, c, r, stroke),
        3 => chevron(painter, c, r, stroke),
        4 => rune(painter, c, r, stroke),
        5 => shield(painter, c, r, stroke),
        6 => eye(painter, c, r, stroke),
        7 => tower(painter, c, r, stroke),
        8 => leaf(painter, c, r, stroke),
        9 => knot(painter, c, r, stroke),
        10 => moon(painter, c, r, color),
        _ => flame(painter, c, r, stroke),
    }
}

fn line(painter: &Painter, a: Pos2, b: Pos2, stroke: Stroke) {
    painter.line_segment([a, b], stroke);
}

fn at(c: Pos2, r: f32, turns: f32) -> Pos2 {
    let a = turns * std::f32::consts::TAU;
    c + Vec2::new(a.cos(), a.sin()) * r
}

fn cross(painter: &Painter, c: Pos2, r: f32, stroke: Stroke) {
    painter.circle_stroke(c, r, stroke);
    line(
        painter,
        c - Vec2::new(0.0, r),
        c + Vec2::new(0.0, r),
        stroke,
    );
    line(
        painter,
        c - Vec2::new(r, 0.0),
        c + Vec2::new(r, 0.0),
        stroke,
    );
}

fn diamond(painter: &Painter, c: Pos2, r: f32, stroke: Stroke) {
    let p = [at(c, r, 0.75), at(c, r, 0.0), at(c, r, 0.25), at(c, r, 0.5)];
    painter.add(egui::Shape::closed_line(p.to_vec(), stroke));
}

fn star(painter: &Painter, c: Pos2, r: f32, stroke: Stroke) {
    let p: Vec<Pos2> = (0..5).map(|i| at(c, r, -0.25 + i as f32 * 0.4)).collect();
    for i in 0..5 {
        line(painter, p[i], p[(i + 2) % 5], stroke);
    }
}

fn chevron(painter: &Painter, c: Pos2, r: f32, stroke: Stroke) {
    line(
        painter,
        c + Vec2::new(-r, r * 0.4),
        c + Vec2::new(0.0, -r),
        stroke,
    );
    line(
        painter,
        c + Vec2::new(0.0, -r),
        c + Vec2::new(r, r * 0.4),
        stroke,
    );
    line(
        painter,
        c + Vec2::new(-r * 0.55, r * 0.15),
        c + Vec2::new(0.0, -r * 0.45),
        stroke,
    );
    line(
        painter,
        c + Vec2::new(0.0, -r * 0.45),
        c + Vec2::new(r * 0.55, r * 0.15),
        stroke,
    );
}

fn rune(painter: &Painter, c: Pos2, r: f32, stroke: Stroke) {
    line(
        painter,
        c + Vec2::new(0.0, -r),
        c + Vec2::new(0.0, r),
        stroke,
    );
    line(
        painter,
        c + Vec2::new(0.0, -r * 0.2),
        c + Vec2::new(r * 0.7, -r * 0.7),
        stroke,
    );
    line(
        painter,
        c + Vec2::new(0.0, 0.15 * r),
        c + Vec2::new(-r * 0.65, r * 0.55),
        stroke,
    );
}

fn shield(painter: &Painter, c: Pos2, r: f32, stroke: Stroke) {
    let p = vec![
        c + Vec2::new(-r, -r * 0.8),
        c + Vec2::new(r, -r * 0.8),
        c + Vec2::new(r, r * 0.15),
        c + Vec2::new(0.0, r),
        c + Vec2::new(-r, r * 0.15),
    ];
    painter.add(egui::Shape::closed_line(p, stroke));
}

fn eye(painter: &Painter, c: Pos2, r: f32, stroke: Stroke) {
    painter.circle_stroke(c, r * 0.38, stroke);
    painter.circle_filled(c, r * 0.14, stroke.color);
    line(
        painter,
        c + Vec2::new(-r, 0.0),
        c + Vec2::new(-r * 0.4, -r * 0.45),
        stroke,
    );
    line(
        painter,
        c + Vec2::new(-r * 0.4, -r * 0.45),
        c + Vec2::new(r * 0.4, -r * 0.45),
        stroke,
    );
    line(
        painter,
        c + Vec2::new(r * 0.4, -r * 0.45),
        c + Vec2::new(r, 0.0),
        stroke,
    );
    line(
        painter,
        c + Vec2::new(r, 0.0),
        c + Vec2::new(r * 0.4, r * 0.45),
        stroke,
    );
    line(
        painter,
        c + Vec2::new(r * 0.4, r * 0.45),
        c + Vec2::new(-r * 0.4, r * 0.45),
        stroke,
    );
    line(
        painter,
        c + Vec2::new(-r * 0.4, r * 0.45),
        c + Vec2::new(-r, 0.0),
        stroke,
    );
}

fn tower(painter: &Painter, c: Pos2, r: f32, stroke: Stroke) {
    let p = vec![
        c + Vec2::new(-r * 0.55, r),
        c + Vec2::new(-r * 0.55, -r * 0.2),
        c + Vec2::new(-r * 0.85, -r * 0.2),
        c + Vec2::new(-r * 0.85, -r * 0.55),
        c + Vec2::new(-r * 0.35, -r * 0.55),
        c + Vec2::new(-r * 0.35, -r),
        c + Vec2::new(r * 0.35, -r),
        c + Vec2::new(r * 0.35, -r * 0.55),
        c + Vec2::new(r * 0.85, -r * 0.55),
        c + Vec2::new(r * 0.85, -r * 0.2),
        c + Vec2::new(r * 0.55, -r * 0.2),
        c + Vec2::new(r * 0.55, r),
    ];
    painter.add(egui::Shape::closed_line(p, stroke));
}

fn leaf(painter: &Painter, c: Pos2, r: f32, stroke: Stroke) {
    line(
        painter,
        c + Vec2::new(0.0, r),
        c + Vec2::new(0.0, -r),
        stroke,
    );
    painter.circle_stroke(c + Vec2::new(-r * 0.35, -r * 0.15), r * 0.45, stroke);
    painter.circle_stroke(c + Vec2::new(r * 0.35, r * 0.1), r * 0.4, stroke);
}

fn knot(painter: &Painter, c: Pos2, r: f32, stroke: Stroke) {
    painter.circle_stroke(c + Vec2::new(-r * 0.35, 0.0), r * 0.55, stroke);
    painter.circle_stroke(c + Vec2::new(r * 0.35, 0.0), r * 0.55, stroke);
}

fn moon(painter: &Painter, c: Pos2, r: f32, color: Color32) {
    painter.circle_filled(c, r, color);
    painter.circle_filled(
        c + Vec2::new(r * 0.38, -r * 0.12),
        r * 0.78,
        Color32::TRANSPARENT,
    );
    // Punch the crescent by painting the page colour is not available here.
    // A second ring reads as a moon without covering the parchment.
    painter.circle_stroke(
        c + Vec2::new(r * 0.42, -r * 0.08),
        r * 0.72,
        Stroke::new(r * 0.28, color),
    );
}

fn flame(painter: &Painter, c: Pos2, r: f32, stroke: Stroke) {
    let p = vec![
        c + Vec2::new(0.0, -r),
        c + Vec2::new(r * 0.55, r * 0.15),
        c + Vec2::new(r * 0.2, r * 0.05),
        c + Vec2::new(r * 0.45, r),
        c + Vec2::new(-r * 0.45, r),
        c + Vec2::new(-r * 0.15, r * 0.1),
        c + Vec2::new(-r * 0.6, r * 0.2),
    ];
    painter.add(egui::Shape::closed_line(p, stroke));
}
