//! Small building blocks for the Quest tab: a top-to-bottom page that can
//! scroll, party rows, health bars, and choice cards.

use crate::look::{self, Icon, Tone};
use crate::quest::engine::Seat;
use crate::quest::table::Tone as LineTone;
use crate::theme::{self, Palette};
use egui::{Align2, Color32, CornerRadius, Id, Painter, Pos2, Rect, Sense, StrokeKind, Ui, Vec2};
use sending::hero::{self, Class};

/// A column that grows downward. Everything is painted at the cursor and
/// the height used is handed back to the scroll area at the end.
pub(super) struct Page {
    pub x: f32,
    pub w: f32,
    pub y: f32,
    top: f32,
    pub painter: Painter,
}

impl Page {
    pub fn begin(ui: &Ui) -> Page {
        let origin = ui.cursor().min;
        Page {
            x: origin.x,
            w: ui.available_width().max(120.0),
            y: origin.y,
            top: origin.y,
            painter: ui.painter().clone(),
        }
    }

    pub fn gap(&mut self, h: f32) {
        self.y += h;
    }

    pub fn row(&mut self, h: f32) -> Rect {
        let r = Rect::from_min_size(Pos2::new(self.x, self.y), Vec2::new(self.w, h));
        self.y += h;
        r
    }

    pub fn text(&mut self, s: &str, font: egui::FontId, color: Color32) -> Rect {
        let r = look::para(
            &self.painter,
            Pos2::new(self.x, self.y),
            self.w,
            s,
            font,
            color,
        );
        self.y = r.bottom();
        r
    }

    pub fn kicker(&mut self, s: &str, pal: &Palette) {
        self.text(&s.to_uppercase(), theme::strong(12.5), pal.gold);
        self.gap(4.0);
    }

    pub fn title(&mut self, s: &str, size: f32, pal: &Palette) {
        self.text(s, theme::display(size), pal.text);
        self.gap(6.0);
    }

    pub fn finish(self, ui: &mut Ui) {
        ui.allocate_space(Vec2::new(self.w, (self.y - self.top).max(0.0) + 4.0));
    }
}

pub(super) fn line_color(tone: LineTone, pal: &Palette) -> Color32 {
    match tone {
        LineTone::Plain => pal.muted,
        LineTone::Story => pal.text,
        LineTone::Good => pal.ok,
        LineTone::Bad => pal.danger,
        LineTone::Roll => pal.gold,
    }
}

pub(super) fn hp_color(frac: f32, pal: &Palette) -> Color32 {
    if frac > 0.5 {
        pal.ok
    } else if frac > 0.25 {
        pal.gold
    } else {
        pal.danger
    }
}

/// A health track with the numbers inside it.
pub(super) fn hp_bar(painter: &Painter, rect: Rect, hp: i32, max: i32, pal: &Palette) {
    let r = rect.height() * 0.5;
    look::well(painter, rect, pal, r);
    let frac = if max > 0 {
        (hp.max(0) as f32 / max as f32).clamp(0.0, 1.0)
    } else {
        0.0
    };
    if frac > 0.0 {
        let mut fill = rect.shrink(2.0);
        fill.set_width((fill.width() * frac).max(fill.height()));
        let c = hp_color(frac, pal);
        look::gradient_rect(
            painter,
            fill,
            fill.height() * 0.5,
            theme::mix(c, Color32::WHITE, 0.18),
            theme::mix(c, Color32::BLACK, 0.15),
        );
    }
    painter.text(
        rect.center(),
        Align2::CENTER_CENTER,
        format!("{} / {}", hp.max(0), max),
        theme::strong((rect.height() - 5.0).clamp(10.0, 13.0)),
        pal.text,
    );
}

/// The mark a seat wears: its class sigil in the class ink.
pub(super) fn seat_look(seat: &Seat) -> (u8, [u8; 3]) {
    let class = seat.profile.class().unwrap_or(Class::Bard);
    (class.index() as u8, hero::class_ink(class))
}

pub(super) fn seat_line(seat: &Seat) -> String {
    let race = seat.profile.race().map_or("", |r| r.name());
    let class = seat.profile.class().map_or("Adventurer", |c| c.name());
    let text = if race.is_empty() {
        class.to_string()
    } else {
        format!("{race} {class}")
    };
    format!("{text} \u{b7} Level {}", seat.profile.level)
}

/// A framed card. `lit` draws the ember edge of a chosen one.
pub(super) fn card(painter: &Painter, rect: Rect, pal: &Palette, lit: bool, hot: f32, dim: bool) {
    let radius = 14.0;
    if dim {
        look::well(painter, rect, pal, radius);
        return;
    }
    look::shadow(painter, rect, radius, 12.0 + hot * 8.0, 3.0, pal.shadow);
    let top = theme::mix(pal.panel_hi, pal.gold, 0.04 + hot * 0.07);
    look::gradient_rect(painter, rect, radius, top, pal.panel);
    let edge = if lit {
        theme::tint(pal.ember_hi, 230)
    } else {
        theme::tint(pal.gold, (55.0 + hot * 90.0) as u8)
    };
    painter.rect_stroke(
        rect,
        CornerRadius::same(radius as u8),
        look::pen(if lit { 2.0 } else { 1.0 }, edge),
        StrokeKind::Inside,
    );
}

pub(super) struct CardText<'a> {
    pub title: &'a str,
    pub body: &'a str,
    /// Small coloured tags under the text.
    pub tags: &'a [(String, Color32)],
}

/// How tall [`text_card`] will be for this text at this width.
pub(super) fn text_card_height(painter: &Painter, w: f32, t: &CardText) -> f32 {
    let inner = w - 28.0;
    let mut h = 24.0;
    if !t.title.is_empty() {
        h += look::measure_wrapped(painter, t.title, theme::strong(15.5), inner).y + 2.0;
    }
    if !t.body.is_empty() {
        h += look::measure_wrapped(painter, t.body, theme::ui_font(13.5), inner).y + 2.0;
    }
    if !t.tags.is_empty() {
        h += tag_layout(painter, t.tags, inner).1 as f32 * 26.0;
    }
    h
}

/// Where each tag goes: its x offset and its row, and how many rows.
fn tag_layout(
    painter: &Painter,
    tags: &[(String, Color32)],
    width: f32,
) -> (Vec<(f32, usize)>, usize) {
    let mut at = Vec::with_capacity(tags.len());
    let (mut x, mut row) = (0.0_f32, 0_usize);
    for (label, _) in tags {
        let w = look::measure(painter, label, theme::strong(12.0)).x + 16.0;
        if x > 0.0 && x + w > width {
            x = 0.0;
            row += 1;
        }
        at.push((x, row));
        x += w + 6.0;
    }
    (at, row + 1)
}

/// A clickable card with a title, a few lines, and tags. Returns the click.
#[allow(clippy::too_many_arguments)]
pub(super) fn text_card(
    ui: &mut Ui,
    pal: &Palette,
    page: &mut Page,
    id: Id,
    t: &CardText,
    lit: bool,
    enabled: bool,
) -> bool {
    let h = text_card_height(&page.painter, page.w, t);
    let rect = page.row(h);
    page.gap(8.0);
    let resp = ui
        .interact(
            rect,
            id,
            if enabled {
                Sense::click()
            } else {
                Sense::hover()
            },
        )
        .on_hover_cursor(if enabled {
            egui::CursorIcon::PointingHand
        } else {
            egui::CursorIcon::Default
        });
    let reduced = ui.style().animation_time <= 0.0;
    let hot = ui.ctx().animate_bool_with_time(
        id.with("hot"),
        enabled && resp.hovered(),
        if reduced { 0.0 } else { 0.14 },
    );
    card(&page.painter, rect, pal, lit, hot, !enabled);
    let painter = &page.painter;
    let mut y = rect.top() + 12.0;
    let inner = rect.width() - 28.0;
    let x = rect.left() + 14.0;
    let ink = if enabled { pal.text } else { pal.faint };
    if !t.title.is_empty() {
        let r = look::para(
            painter,
            Pos2::new(x, y),
            inner,
            t.title,
            theme::strong(15.5),
            ink,
        );
        y = r.bottom() + 2.0;
    }
    if !t.body.is_empty() {
        let body = if enabled { pal.muted } else { pal.faint };
        let r = look::para(
            painter,
            Pos2::new(x, y),
            inner,
            t.body,
            theme::ui_font(13.5),
            body,
        );
        y = r.bottom() + 2.0;
    }
    if !t.tags.is_empty() {
        let (at, _) = tag_layout(painter, t.tags, inner);
        for ((label, color), (dx, row)) in t.tags.iter().zip(at) {
            let c = if enabled { *color } else { pal.faint };
            look::chip(
                painter,
                Pos2::new(x + dx, y + 14.0 + row as f32 * 26.0),
                label,
                c,
                pal,
            );
        }
    }
    enabled && resp.clicked()
}

/// A party member in one line: mark, name, class line.
pub(super) fn party_row(
    painter: &Painter,
    rect: Rect,
    seat: &Seat,
    pal: &Palette,
    tag: Option<(&str, Color32)>,
) {
    look::well(painter, rect, pal, 12.0);
    let (sigil, ink) = seat_look(seat);
    look::medallion(
        painter,
        Pos2::new(rect.left() + 26.0, rect.center().y),
        18.0,
        sigil,
        ink,
        pal,
    );
    let x = rect.left() + 54.0;
    let right = rect.right() - 12.0;
    let tag_w = tag.map_or(0.0, |(t, _)| {
        look::measure(painter, t, theme::strong(12.0)).x + 26.0
    });
    let name = seat.profile.name.as_str();
    let size = look::fit(painter, name, right - x - tag_w, 16.0, 12.0, theme::strong);
    painter.text(
        Pos2::new(x, rect.center().y - 9.0),
        Align2::LEFT_CENTER,
        name,
        theme::strong(size),
        pal.text,
    );
    painter.text(
        Pos2::new(x, rect.center().y + 10.0),
        Align2::LEFT_CENTER,
        seat_line(seat),
        theme::ui_font(12.5),
        pal.faint,
    );
    if let Some((label, color)) = tag {
        let w = look::measure(painter, label, theme::strong(12.0)).x + 16.0;
        look::chip(
            painter,
            Pos2::new(right - w, rect.center().y),
            label,
            color,
            pal,
        );
    }
}

/// A full-width button on a page.
#[allow(clippy::too_many_arguments)]
pub(super) fn wide(
    ui: &mut Ui,
    pal: &Palette,
    page: &mut Page,
    id: &str,
    label: &str,
    icon: Option<Icon>,
    tone: Tone,
    h: f32,
) -> bool {
    let rect = page.row(h);
    page.gap(8.0);
    look::button_at(ui, pal, rect, Id::new(("quest-btn", id)), label, icon, tone).clicked()
}

/// Recent happenings in a framed box, newest last.
pub(super) fn journal(
    page: &mut Page,
    lines: &[crate::quest::table::Line],
    count: usize,
    pal: &Palette,
) {
    let from = lines.len().saturating_sub(count);
    let shown = &lines[from..];
    if shown.is_empty() {
        return;
    }
    let inner = page.w - 28.0;
    let font = theme::ui_font(13.5);
    let heights: Vec<f32> = shown
        .iter()
        .map(|l| look::measure_wrapped(&page.painter, &l.text, font.clone(), inner).y)
        .collect();
    let total: f32 = heights.iter().sum::<f32>() + 5.0 * (shown.len() as f32 - 1.0) + 22.0;
    let rect = page.row(total);
    page.gap(12.0);
    look::well(&page.painter, rect, pal, 12.0);
    let mut y = rect.top() + 11.0;
    for (line, h) in shown.iter().zip(heights) {
        look::para(
            &page.painter,
            Pos2::new(rect.left() + 14.0, y),
            inner,
            &line.text,
            font.clone(),
            line_color(line.tone, pal),
        );
        y += h + 5.0;
    }
}

/// A quest's own words with the per-run names swapped for plain ones, for
/// places that show a quest before any run has picked its cast.
pub(super) fn plain(text: &str) -> String {
    let mut out = text.to_string();
    for (token, word) in [
        ("{npc}", "a villager"),
        ("{npc2}", "a stranger"),
        ("{monster}", "a monster"),
        ("{monster2}", "another monster"),
        ("{loot}", "treasure"),
        ("{gold}", "some"),
        ("{leader}", "the leader"),
        ("{twist}", "something odd"),
    ] {
        out = out.replace(token, word);
    }
    out
}
