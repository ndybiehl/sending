//! Your character on one screen: a name, a class, a colour. Everything has a
//! default, and "Not now" leaves without saving.

use super::{field, App};
use crate::character::{self, Draft};
use crate::flow::Page;
use crate::look::{self, Icon, Tone};
use crate::sigil;
use crate::theme::{self, Palette};
use egui::{Align2, CornerRadius, Id, Pos2, Rect, Sense, StrokeKind, Vec2};
use sending::hero::{self, Ancestry, Class};

impl App {
    pub(super) fn sheet_page(&mut self, ui: &mut egui::Ui, pal: &Palette) {
        let area = ui.max_rect();
        let w = area.width();
        let pad = theme::scale(w, 30.0, 60.0);
        let inner = Rect::from_min_max(
            Pos2::new(area.left() + pad, area.top() + 6.0),
            Pos2::new(area.right() - pad, area.bottom() - pad * 0.7),
        );
        let gap = theme::scale(w, 26.0, 44.0);
        let preview_w = (inner.width() * 0.36).clamp(290.0, 430.0);
        let preview = Rect::from_min_size(inner.min, Vec2::new(preview_w, inner.height()));
        let form = Rect::from_min_max(Pos2::new(preview.right() + gap, inner.top()), inner.max);
        self.sheet_preview(ui, preview, pal);
        self.sheet_form(ui, form, pal);
    }

    fn sheet_preview(&self, ui: &mut egui::Ui, card: Rect, pal: &Palette) {
        let painter = ui.painter().clone();
        look::surface(&painter, card, pal, 26.0, 0.3);
        let r = (card.width() * 0.26)
            .min(card.height() * 0.18)
            .clamp(48.0, 92.0);
        let c = Pos2::new(card.center().x, card.top() + card.height() * 0.36);
        look::aura(
            &painter,
            c,
            r,
            0.45,
            self.draft.ink,
            pal,
            (!self.reduced).then_some(self.now),
        );
        look::medallion(&painter, c, r, self.draft.sigil, self.draft.ink, pal);
        let name = hero::clean_name(&self.draft.name);
        let (shown, color) = if name.is_empty() {
            ("Your name".to_string(), pal.faint)
        } else {
            (name, pal.text)
        };
        let size = look::fit(
            &painter,
            &shown,
            card.width() - 40.0,
            32.0,
            18.0,
            theme::display,
        );
        let mut y = c.y + r + 36.0;
        painter.text(
            Pos2::new(c.x, y),
            Align2::CENTER_CENTER,
            shown,
            theme::display(size),
            color,
        );
        y += 30.0;
        painter.text(
            Pos2::new(c.x, y),
            Align2::CENTER_CENTER,
            format!("{} {}", self.draft.ancestry.name(), self.draft.class.name()),
            theme::strong(16.5),
            theme::ink_glow(self.draft.ink, pal),
        );
        y += 22.0;
        look::para_centered(
            &painter,
            c.x,
            y,
            card.width() - 56.0,
            self.draft.class.blurb(),
            theme::ui_font(15.0),
            pal.muted,
        );
        if self.draft.editing || self.demo {
            let bar = Rect::from_min_size(
                Pos2::new(card.left() + 32.0, card.bottom() - 40.0),
                Vec2::new(card.width() - 64.0, 8.0),
            );
            look::xp_bar(&painter, bar, self.hero.frac, pal);
            painter.text(
                Pos2::new(bar.left(), bar.top() - 14.0),
                Align2::LEFT_CENTER,
                format!("Level {}", self.hero.level),
                theme::strong(13.5),
                pal.gold,
            );
            painter.text(
                Pos2::new(bar.right(), bar.top() - 14.0),
                Align2::RIGHT_CENTER,
                &self.hero.xp,
                theme::ui_font(13.5),
                pal.faint,
            );
        }
    }

    fn sheet_form(&mut self, ui: &mut egui::Ui, form: Rect, pal: &Palette) {
        let painter = ui.painter().clone();
        let tall = ((form.height() - 470.0) / 220.0).clamp(0.0, 1.0);
        let gap = 14.0 + 12.0 * tall;
        let chip_h = 44.0 + 10.0 * tall;
        let sw = ((form.width() - 11.0 * 10.0) / 12.0).clamp(26.0, 38.0);
        let total = 50.0
            + 12.0 * tall
            + 24.0
            + 22.0
            + 46.0
            + 22.0
            + 3.0 * chip_h
            + 20.0
            + 22.0
            + sw
            + 52.0
            + 4.0 * gap;
        let mut y = form.top() + ((form.height() - total) * 0.4).max(4.0);
        let editing = self.draft.editing;
        let title = if editing {
            "Your character"
        } else {
            "Make it yours"
        };
        painter.text(
            Pos2::new(form.left(), y),
            Align2::LEFT_TOP,
            title,
            theme::display(32.0 + 6.0 * tall),
            pal.text,
        );
        y += 44.0 + 6.0 * tall;
        painter.text(
            Pos2::new(form.left(), y),
            Align2::LEFT_TOP,
            "Friends see your name, class, and level. Change it any time.",
            theme::ui_font(16.0),
            pal.muted,
        );
        y += 24.0 + gap;

        let name_w = (form.width() * 0.58).min(420.0);
        super::kicker(&painter, Pos2::new(form.left(), y), "NAME", pal);
        super::kicker(
            &painter,
            Pos2::new(form.left() + name_w + 14.0, y),
            "ANCESTRY",
            pal,
        );
        y += 22.0;
        let name_rect = Rect::from_min_size(Pos2::new(form.left(), y), Vec2::new(name_w, 46.0));
        let resp = field(
            ui,
            name_rect,
            &mut self.draft.name,
            "What do they call you?",
            18.0,
        );
        if resp.changed() {
            self.draft.name = self.draft.name.chars().take(hero::MAX_NAME).collect();
        }
        let enter = resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
        let anc = Rect::from_min_size(
            Pos2::new(name_rect.right() + 14.0, y),
            Vec2::new((form.right() - name_rect.right() - 14.0).min(240.0), 46.0),
        );
        ui.scope_builder(egui::UiBuilder::new().max_rect(anc), |ui| {
            ui.spacing_mut().interact_size.y = 46.0;
            ui.spacing_mut().button_padding = egui::vec2(14.0, 12.0);
            egui::ComboBox::from_id_salt("ancestry")
                .selected_text(
                    egui::RichText::new(self.draft.ancestry.name()).font(theme::strong(17.0)),
                )
                .width(anc.width())
                .height(320.0)
                .show_ui(ui, |ui| {
                    for a in Ancestry::ALL {
                        let label = egui::RichText::new(a.name()).font(theme::strong(15.5));
                        ui.selectable_value(&mut self.draft.ancestry, a, label)
                            .on_hover_text(a.blurb());
                    }
                });
        });
        y += 46.0 + gap;

        super::kicker(&painter, Pos2::new(form.left(), y), "CLASS", pal);
        y += 22.0;
        let cols = 4usize;
        let chip_gap = 10.0;
        let chip_w = (form.width() - chip_gap * (cols as f32 - 1.0)) / cols as f32;
        for (i, class) in Class::ALL.into_iter().enumerate() {
            let col = i % cols;
            let row = i / cols;
            let r = Rect::from_min_size(
                Pos2::new(
                    form.left() + col as f32 * (chip_w + chip_gap),
                    y + row as f32 * (chip_h + chip_gap),
                ),
                Vec2::new(chip_w, chip_h),
            );
            if self.class_chip(ui, r, class, pal).clicked() {
                pick_class(&mut self.draft, class);
            }
        }
        y += 3.0 * chip_h + 2.0 * chip_gap + gap;

        super::kicker(&painter, Pos2::new(form.left(), y), "COLOR", pal);
        y += 22.0;
        for (i, class) in Class::ALL.into_iter().enumerate() {
            let rgb = hero::class_ink(class);
            let c = Pos2::new(
                form.left() + sw * 0.5 + i as f32 * (sw + 10.0),
                y + sw * 0.5,
            );
            let rect = Rect::from_center_size(c, Vec2::splat(sw));
            let id = Id::new(("ink", i));
            let resp = ui
                .interact(rect, id, Sense::click())
                .on_hover_cursor(egui::CursorIcon::PointingHand);
            let on = self.draft.ink == rgb;
            let hot = resp.hovered();
            let p = ui.painter();
            let rr = sw * 0.5 - if on || hot { 0.0 } else { 2.0 };
            if on {
                look::glow(p, c, sw * 1.1, theme::tint(theme::ink_glow(rgb, pal), 90));
            }
            p.circle_filled(c, rr, theme::ink_glow(rgb, pal));
            p.circle_stroke(c, rr, look::pen(1.0, theme::tint(pal.bg_deep, 120)));
            if on {
                p.circle_stroke(c, rr + 4.0, look::pen(2.0, pal.gold));
                look::paint_icon(
                    p,
                    Rect::from_center_size(c, Vec2::splat(sw * 0.55)),
                    Icon::Check,
                    pal.bg_deep,
                );
            }
            if resp.clicked() {
                self.draft.ink = rgb;
            }
        }
        y += sw + gap + 6.0 * tall;

        let save_label = if editing {
            "Save changes"
        } else {
            "Take your seat"
        };
        let bh = 52.0;
        let bw = look::button_width(&painter, save_label, true, bh).max(220.0);
        let save = Rect::from_min_size(
            Pos2::new(form.left(), y.min(form.bottom() - bh)),
            Vec2::new(bw, bh),
        );
        let saved = look::button_at(
            ui,
            pal,
            save,
            Id::new("sheet-save"),
            save_label,
            Some(Icon::Check),
            Tone::Primary,
        )
        .clicked();
        let skip_label = if editing { "Cancel" } else { "Not now" };
        let skip = Rect::from_min_size(
            Pos2::new(save.right() + 12.0, save.top() + 4.0),
            Vec2::new(120.0, bh - 8.0),
        );
        if look::button_at(
            ui,
            pal,
            skip,
            Id::new("sheet-skip"),
            skip_label,
            None,
            Tone::Ghost,
        )
        .clicked()
        {
            self.refresh_hero();
            self.flow.page = Page::Home;
        }
        if saved || enter {
            self.commit_character();
        }
    }

    fn class_chip(
        &self,
        ui: &mut egui::Ui,
        r: Rect,
        class: Class,
        pal: &Palette,
    ) -> egui::Response {
        let id = Id::new(("class", class.index()));
        let resp = ui
            .interact(r, id, Sense::click())
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .on_hover_text(class.blurb());
        let on = self.draft.class == class;
        let hot = ui.ctx().animate_bool_with_time(
            id.with("hot"),
            resp.hovered(),
            if self.reduced { 0.0 } else { 0.12 },
        );
        let p = ui.painter();
        let rgb = hero::class_ink(class);
        if on {
            look::shadow(p, r, 12.0, 18.0, 0.0, theme::tint(pal.ember, 70));
            look::gradient_rect(
                p,
                r,
                12.0,
                theme::mix(pal.panel_hi, pal.ember, 0.16),
                theme::mix(pal.panel, pal.ember, 0.06),
            );
            p.rect_stroke(
                r,
                CornerRadius::same(12),
                look::pen(1.5, pal.ember_hi),
                StrokeKind::Inside,
            );
        } else {
            p.rect_filled(
                r,
                CornerRadius::same(12),
                theme::tint(pal.panel_hi, (120.0 + 100.0 * hot) as u8),
            );
            p.rect_stroke(
                r,
                CornerRadius::same(12),
                look::pen(1.0, theme::tint(pal.gold, (24.0 + 60.0 * hot) as u8)),
                StrokeKind::Inside,
            );
        }
        let s = (r.height() * 0.56).min(28.0);
        let mark = Rect::from_center_size(
            Pos2::new(r.left() + 12.0 + s * 0.5, r.center().y),
            Vec2::splat(s),
        );
        sigil::paint(p, mark, class.index() as u8, theme::ink_glow(rgb, pal));
        p.text(
            Pos2::new(mark.right() + 8.0, r.center().y),
            Align2::LEFT_CENTER,
            class.name(),
            theme::strong(15.5),
            if on { pal.text } else { pal.muted },
        );
        resp
    }

    fn commit_character(&mut self) {
        if self.demo {
            self.flow.page = Page::Home;
            return;
        }
        if hero::clean_name(&self.draft.name).is_empty() {
            self.say("Every hero needs a name.", true);
            return;
        }
        let Some(home) = &self.home else {
            return;
        };
        match character::save(home, &self.draft) {
            Ok(hero) => {
                self.say(format!("Welcome to the table, {}.", hero.name), false);
                self.refresh_hero();
                self.flow.page = Page::Home;
            }
            Err(e) => self.say(e, true),
        }
    }
}

/// A class brings its own sigil and colour, unless you picked others.
fn pick_class(draft: &mut Draft, class: Class) {
    if draft.class == class {
        return;
    }
    if draft.sigil == draft.class.index() as u8 {
        draft.sigil = class.index() as u8;
    }
    if draft.ink == hero::class_ink(draft.class) {
        draft.ink = hero::class_ink(class);
    }
    draft.class = class;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_class_brings_its_colours_unless_you_chose_your_own() {
        let mut d = Draft::fresh();
        pick_class(&mut d, Class::Wizard);
        assert_eq!(d.class, Class::Wizard);
        assert_eq!(d.sigil, Class::Wizard.index() as u8);
        assert_eq!(d.ink, hero::class_ink(Class::Wizard));
        d.ink = hero::class_ink(Class::Rogue);
        d.sigil = 9;
        pick_class(&mut d, Class::Cleric);
        assert_eq!(d.ink, hero::class_ink(Class::Rogue));
        assert_eq!(d.sigil, 9);
    }
}
