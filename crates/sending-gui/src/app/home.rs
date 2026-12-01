//! The home page: one big way in, the friends you play with, and the card
//! that pops up when an invite is pasted.

use super::{friend_look, App};
use crate::flow::Page;
use crate::look::{self, Icon, Tone};
use crate::state;
use crate::theme::{self, Palette};
use egui::{Align2, Color32, CornerRadius, Id, Pos2, Rect, Sense, Vec2};

const PASTE_KEY: &str = if cfg!(target_os = "macos") {
    "or press Cmd+V"
} else {
    "or press Ctrl+V"
};

impl App {
    pub(super) fn home_page(&mut self, ui: &mut egui::Ui, pal: &Palette) {
        let area = ui.max_rect();
        let w = area.width();
        let pad = theme::scale(w, 30.0, 60.0);
        let inner = Rect::from_min_max(
            Pos2::new(area.left() + pad, area.top() + 10.0),
            Pos2::new(area.right() - pad, area.bottom() - pad * 0.8),
        );
        let gap = theme::scale(w, 30.0, 56.0);
        let left_w = ((inner.width() - gap) * 0.47).clamp(380.0, 580.0);
        let left = Rect::from_min_size(inner.min, Vec2::new(left_w, inner.height()));
        let right = Rect::from_min_max(Pos2::new(left.right() + gap, inner.top()), inner.max);
        self.welcome(ui, left, pal);
        self.party_panel(ui, right, pal);
        if self.flow.prompt.is_some() {
            self.prompt_card(ui, ui.ctx().content_rect(), pal);
        }
    }

    fn welcome(&mut self, ui: &mut egui::Ui, col: Rect, pal: &Palette) {
        let painter = ui.painter().clone();
        let w = ui.ctx().content_rect().width();
        let card_h = 92.0;
        let upper = Rect::from_min_max(
            col.min,
            Pos2::new(col.right(), col.bottom() - card_h - 24.0),
        );

        let kicker = if self.hero.made {
            format!("WELCOME BACK, {}", self.hero.name.to_uppercase())
        } else {
            "WELCOME, TRAVELER".to_string()
        };
        let title_size = theme::scale(w, 42.0, 60.0)
            .min(upper.height() * 0.085)
            .max(34.0);
        let title = painter.layout(
            "Gather your party".into(),
            theme::display(title_size),
            pal.text,
            col.width(),
        );
        let sub_w = col.width().min(470.0);
        let sub = painter.layout(
            "Voice chat for your table, sealed end to end. Start a party, send the invite, and you're talking."
                .into(),
            theme::ui_font(theme::scale(w, 17.0, 19.5)),
            pal.muted,
            sub_w,
        );
        let cta_h = theme::scale(w, 60.0, 68.0);
        // Gaps give way first when the window is short.
        let fixed = 18.0 + title.size().y + sub.size().y + cta_h + 20.0 + 44.0;
        let gaps = 12.0 + 14.0 + 34.0 + 12.0 + 30.0;
        let k = ((upper.height() - fixed) / gaps).clamp(0.45, 1.0);
        let block = fixed + gaps * k;
        let mut y = upper.top() + ((upper.height() - block) * 0.45).max(0.0);

        painter.text(
            Pos2::new(col.left(), y),
            Align2::LEFT_TOP,
            kicker,
            theme::strong(13.5),
            pal.gold,
        );
        y += 18.0 + 12.0 * k;
        let title_h = title.size().y;
        painter.galley(Pos2::new(col.left() - 2.0, y), title, pal.text);
        y += title_h + 14.0 * k;
        let sub_h = sub.size().y;
        painter.galley(Pos2::new(col.left(), y), sub, pal.muted);
        y += sub_h + 34.0 * k;

        let cta = Rect::from_min_size(
            Pos2::new(col.left(), y),
            Vec2::new(col.width().min(390.0), cta_h),
        );
        if !self.reduced && self.invite_rx.is_none() {
            let breathe = theme::pulse(self.now, false);
            look::glow(
                &painter,
                cta.center(),
                cta.width() * 0.62,
                theme::tint(pal.ember, (18.0 + 14.0 * breathe) as u8),
            );
        }
        let label = if self.invite_rx.is_some() {
            "Opening the door…"
        } else {
            "Start a party"
        };
        if look::button_at(
            ui,
            pal,
            cta,
            Id::new("start-party"),
            label,
            Some(Icon::Spark),
            Tone::Primary,
        )
        .clicked()
        {
            let ctx = ui.ctx().clone();
            self.start_party(&ctx);
        }
        y += cta_h + 12.0 * k;
        painter.text(
            Pos2::new(col.left() + 4.0, y),
            Align2::LEFT_TOP,
            "We'll copy an invite for you to send.",
            theme::ui_font(14.5),
            pal.faint,
        );
        y += 20.0 + 30.0 * k;
        let paste_w = look::button_width(&painter, "Paste an invite", true, 44.0);
        let paste = Rect::from_min_size(Pos2::new(col.left(), y), Vec2::new(paste_w, 44.0));
        if look::button_at(
            ui,
            pal,
            paste,
            Id::new("paste"),
            "Paste an invite",
            Some(Icon::Paste),
            Tone::Secondary,
        )
        .clicked()
        {
            self.paste_asked = true;
            ui.ctx()
                .send_viewport_cmd(egui::ViewportCommand::RequestPaste);
        }
        painter.text(
            Pos2::new(paste.right() + 14.0, paste.center().y),
            Align2::LEFT_CENTER,
            PASTE_KEY,
            theme::ui_font(14.5),
            pal.faint,
        );

        let card = Rect::from_min_size(
            Pos2::new(col.left(), col.bottom() - card_h),
            Vec2::new(col.width().min(460.0), card_h),
        );
        self.hero_card(ui, card, pal);
    }

    fn hero_card(&mut self, ui: &mut egui::Ui, card: Rect, pal: &Palette) {
        let id = Id::new("hero-card");
        let resp = ui
            .interact(card, id, Sense::click())
            .on_hover_cursor(egui::CursorIcon::PointingHand);
        let hot = ui.ctx().animate_bool_with_time(
            id.with("hot"),
            resp.hovered(),
            if self.reduced { 0.0 } else { 0.14 },
        );
        let painter = ui.painter().clone();
        look::surface(&painter, card, pal, 20.0, hot * 0.6);
        let r = 28.0;
        let c = Pos2::new(card.left() + 20.0 + r, card.center().y);
        look::medallion(&painter, c, r, self.hero.sigil, self.hero.ink, pal);
        let x = c.x + r + 16.0;
        let name = self.shown_name();
        let (line, button) = if self.hero.made {
            (
                format!("{}  ·  Level {}", self.hero.line, self.hero.level),
                "Edit",
            )
        } else {
            ("Pick a name, class, and color".to_string(), "Make it yours")
        };
        painter.text(
            Pos2::new(x, card.center().y - 12.0),
            Align2::LEFT_CENTER,
            name,
            theme::display(19.0),
            pal.text,
        );
        painter.text(
            Pos2::new(x, card.center().y + 13.0),
            Align2::LEFT_CENTER,
            line,
            theme::ui_font(14.5),
            pal.muted,
        );
        let bw = look::button_width(&painter, button, true, 38.0);
        let b = Rect::from_min_size(
            Pos2::new(card.right() - bw - 18.0, card.center().y - 19.0),
            Vec2::new(bw, 38.0),
        );
        let tone = if self.hero.made {
            Tone::Ghost
        } else {
            Tone::Secondary
        };
        let clicked =
            look::button_at(ui, pal, b, id.with("edit"), button, Some(Icon::Edit), tone).clicked();
        if clicked || resp.clicked() {
            self.open_page(Page::Character);
        }
    }

    fn party_panel(&mut self, ui: &mut egui::Ui, panel: Rect, pal: &Palette) {
        let painter = ui.painter().clone();
        look::surface(&painter, panel, pal, 24.0, 0.0);
        let inset = 26.0;
        let head_y = panel.top() + inset + 12.0;
        painter.text(
            Pos2::new(panel.left() + inset, head_y),
            Align2::LEFT_CENTER,
            "Your party",
            theme::display(24.0),
            pal.text,
        );
        let count = self.friends.len();
        if count > 0 {
            let tw = look::measure(&painter, "Your party", theme::display(24.0)).x;
            look::chip(
                &painter,
                Pos2::new(panel.left() + inset + tw + 12.0, head_y),
                &count.to_string(),
                pal.gold,
                pal,
            );
        }
        let rule_y = head_y + 30.0;
        look::fade_line(
            &painter,
            Pos2::new(panel.left() + inset, rule_y),
            Pos2::new(panel.right() - inset, rule_y),
            theme::tint(pal.gold, 60),
            1.0,
        );
        let list = Rect::from_min_max(
            Pos2::new(panel.left() + 12.0, rule_y + 12.0),
            Pos2::new(panel.right() - 12.0, panel.bottom() - 14.0),
        );
        if self.friends.is_empty() {
            self.empty_party(ui, list, pal);
            return;
        }
        let foot_y = panel.bottom() - 30.0;
        look::fade_line(
            &painter,
            Pos2::new(panel.left() + inset, foot_y - 22.0),
            Pos2::new(panel.right() - inset, foot_y - 22.0),
            theme::tint(pal.gold, 36),
            1.0,
        );
        painter.text(
            Pos2::new(panel.center().x, foot_y),
            Align2::CENTER_CENTER,
            "Anyone you share a table with lands here.",
            theme::ui_font(14.0),
            pal.faint,
        );
        let list = Rect::from_min_max(list.min, Pos2::new(list.right(), foot_y - 30.0));
        let friends = self.friends.clone();
        let now = if self.demo {
            shot_now()
        } else {
            super::unix_now()
        };
        let mut call = None;
        ui.scope_builder(egui::UiBuilder::new().max_rect(list), |ui| {
            egui::ScrollArea::vertical()
                .id_salt("party-list")
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 4.0;
                    for (i, f) in friends.iter().enumerate() {
                        let (row, _) = ui.allocate_exact_size(
                            Vec2::new(ui.available_width(), 70.0),
                            Sense::hover(),
                        );
                        let id = Id::new(("friend", i));
                        let hover = ui.rect_contains_pointer(row);
                        let hot = ui.ctx().animate_bool_with_time(
                            id.with("hot"),
                            hover,
                            if self.reduced { 0.0 } else { 0.12 },
                        );
                        let p = ui.painter();
                        if hot > 0.01 {
                            p.rect_filled(
                                row,
                                CornerRadius::same(14),
                                theme::tint(pal.panel_hi, (200.0 * hot) as u8),
                            );
                        }
                        let (sigil, ink) = friend_look(&f.name);
                        let c = Pos2::new(row.left() + 16.0 + 22.0, row.center().y);
                        look::medallion(p, c, 22.0, sigil, ink, pal);
                        let x = c.x + 22.0 + 16.0;
                        p.text(
                            Pos2::new(x, row.center().y - 10.0),
                            Align2::LEFT_CENTER,
                            &f.name,
                            theme::strong(17.5),
                            pal.text,
                        );
                        let seen = match f.seen {
                            Some(t) => format!("Played {}", state::ago(t, now)),
                            None => "In your party".to_string(),
                        };
                        p.text(
                            Pos2::new(x, row.center().y + 12.0),
                            Align2::LEFT_CENTER,
                            seen,
                            theme::ui_font(14.5),
                            pal.faint,
                        );
                        let b = Rect::from_min_size(
                            Pos2::new(row.right() - 104.0, row.center().y - 19.0),
                            Vec2::new(92.0, 38.0),
                        );
                        let tone = if hover {
                            Tone::Primary
                        } else {
                            Tone::Secondary
                        };
                        if look::button_at(ui, pal, b, id.with("join"), "Join", None, tone)
                            .clicked()
                        {
                            call = Some(f.name.clone());
                        }
                    }
                });
        });
        if let Some(name) = call {
            let go = self.flow.join_friend(&name);
            self.join(go);
        }
    }

    fn empty_party(&mut self, ui: &mut egui::Ui, list: Rect, pal: &Palette) {
        let painter = ui.painter().clone();
        let w = list.width() - 40.0;
        let steps = [
            ("Start a party", "We copy an invite for you."),
            ("Send it to a friend", "Any chat app will do."),
            ("Talk", "They paste it and pull up a chair."),
        ];
        let block = 150.0 + 40.0 + 30.0 + 44.0 + 28.0 + steps.len() as f32 * 58.0;
        let top = list.top() + ((list.height() - block) * 0.5).max(6.0);
        let c = Pos2::new(list.center().x, top + 70.0);
        look::ward(&painter, c, 38.0, pal, self.now, true);
        let disc = Rect::from_center_size(c, Vec2::splat(76.0));
        look::gradient_rect(
            &painter,
            disc,
            38.0,
            theme::mix(pal.panel_hi, pal.gold, 0.12),
            pal.panel,
        );
        painter.circle_stroke(
            c,
            38.0,
            look::pen(2.0, theme::mix(pal.gold_dim, pal.gold, 0.5)),
        );
        look::paint_icon(
            &painter,
            Rect::from_center_size(c, Vec2::splat(34.0)),
            Icon::People,
            pal.gold,
        );
        let mut y = top + 150.0 + 18.0;
        painter.text(
            Pos2::new(c.x, y),
            Align2::CENTER_TOP,
            "No one at the table yet",
            theme::display(22.0),
            pal.text,
        );
        y += 36.0;
        let r = look::para_centered(
            &painter,
            c.x,
            y,
            w.min(360.0),
            "Friends you play with land here, one click from a call.",
            theme::ui_font(15.5),
            pal.muted,
        );
        y = r.bottom() + 26.0;
        let steps_w = w.min(330.0);
        let x0 = c.x - steps_w * 0.5;
        for (i, (head, tail)) in steps.iter().enumerate() {
            let row_c = Pos2::new(x0 + 16.0, y + 20.0);
            painter.circle_filled(row_c, 15.0, theme::tint(pal.ember, 40));
            painter.circle_stroke(row_c, 15.0, look::pen(1.0, theme::tint(pal.ember_hi, 140)));
            painter.text(
                row_c,
                Align2::CENTER_CENTER,
                (i + 1).to_string(),
                theme::strong(15.0),
                pal.ember_hi,
            );
            painter.text(
                Pos2::new(x0 + 44.0, y + 10.0),
                Align2::LEFT_CENTER,
                *head,
                theme::strong(16.0),
                pal.text,
            );
            painter.text(
                Pos2::new(x0 + 44.0, y + 30.0),
                Align2::LEFT_CENTER,
                *tail,
                theme::ui_font(14.0),
                pal.faint,
            );
            y += 58.0;
        }
    }

    fn prompt_card(&mut self, ui: &mut egui::Ui, area: Rect, pal: &Palette) {
        let Some(prompt) = self.flow.prompt.clone() else {
            return;
        };
        let layer = egui::LayerId::new(egui::Order::Foreground, Id::new("prompt"));
        let painter = ui.painter().clone().with_layer_id(layer);
        let shown = theme::fade(self.now, self.prompt_at, 0.25, self.reduced);
        painter.rect_filled(
            area,
            CornerRadius::ZERO,
            Color32::from_black_alpha((150.0 * shown) as u8),
        );
        let size = Vec2::new(480.0, 372.0);
        let card =
            Rect::from_center_size(area.center() + Vec2::new(0.0, (1.0 - shown) * 14.0), size);
        let mut ui = ui.new_child(egui::UiBuilder::new().layer_id(layer).max_rect(area));
        let scrim = ui.interact(area, Id::new("prompt-scrim"), Sense::click());
        look::surface(&painter, card, pal, 26.0, 1.0);
        let from = prompt.from.clone().unwrap_or_else(|| "A friend".into());
        let (sigil, ink) = friend_look(&from);
        let c = Pos2::new(card.center().x, card.top() + 92.0);
        look::aura(
            &painter,
            c,
            42.0,
            0.55,
            ink,
            pal,
            (!self.reduced).then_some(self.now),
        );
        look::medallion(&painter, c, 42.0, sigil, ink, pal);
        painter.text(
            Pos2::new(card.center().x, c.y + 86.0),
            Align2::CENTER_CENTER,
            prompt.title(),
            theme::display(28.0),
            pal.text,
        );
        look::para_centered(
            &painter,
            card.center().x,
            c.y + 112.0,
            size.x - 80.0,
            "Pull up a chair? Your voice stays sealed end to end.",
            theme::ui_font(16.0),
            pal.muted,
        );
        let join = Rect::from_center_size(
            Pos2::new(card.center().x, card.bottom() - 84.0),
            Vec2::new(250.0, 54.0),
        );
        let joined = look::button_at(
            &mut ui,
            pal,
            join,
            Id::new("prompt-join"),
            "Join party",
            Some(Icon::Spark),
            Tone::Primary,
        )
        .clicked();
        let later = Rect::from_center_size(
            Pos2::new(card.center().x, card.bottom() - 34.0),
            Vec2::new(140.0, 34.0),
        );
        let dismissed = look::button_at(
            &mut ui,
            pal,
            later,
            Id::new("prompt-later"),
            "Not now",
            None,
            Tone::Ghost,
        )
        .clicked();
        if joined {
            if let Some(go) = self.flow.accept_prompt() {
                self.join(go);
            }
        } else if dismissed
            || (scrim.clicked()
                && !scrim
                    .interact_pointer_pos()
                    .is_some_and(|p| card.contains(p)))
        {
            self.flow.dismiss_prompt();
        }
    }

    pub(super) fn unlock_page(&mut self, ui: &mut egui::Ui, pal: &Palette) {
        let area = ui.max_rect();
        let painter = ui.painter().clone();
        let card = Rect::from_center_size(
            area.center() - Vec2::new(0.0, 20.0),
            Vec2::new(460.0, 380.0),
        );
        look::surface(&painter, card, pal, 26.0, 0.8);
        let c = Pos2::new(card.center().x, card.top() + 74.0);
        look::glow(&painter, c, 90.0, theme::tint(pal.glow, 50));
        let disc = Rect::from_center_size(c, Vec2::splat(80.0));
        look::gradient_rect(
            &painter,
            disc,
            40.0,
            theme::mix(pal.panel_hi, pal.gold, 0.12),
            pal.panel,
        );
        painter.circle_stroke(
            c,
            40.0,
            look::pen(2.0, theme::mix(pal.gold_dim, pal.gold, 0.5)),
        );
        look::paint_icon(
            &painter,
            Rect::from_center_size(c, Vec2::splat(36.0)),
            Icon::Lock,
            pal.gold,
        );
        painter.text(
            Pos2::new(c.x, c.y + 70.0),
            Align2::CENTER_CENTER,
            "Your keys are locked",
            theme::display(26.0),
            pal.text,
        );
        look::para_centered(
            &painter,
            c.x,
            c.y + 92.0,
            380.0,
            "This computer's identity has a passphrase. Enter it to open the door.",
            theme::ui_font(15.5),
            pal.muted,
        );
        let input = Rect::from_center_size(
            Pos2::new(c.x, card.bottom() - 112.0),
            Vec2::new(360.0, 46.0),
        );
        let resp = ui.put(
            input,
            egui::TextEdit::singleline(&mut self.passphrase)
                .password(true)
                .hint_text("Passphrase")
                .font(theme::strong(17.0))
                .margin(egui::Margin::symmetric(14, 11))
                .desired_width(input.width()),
        );
        let enter = resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
        let b =
            Rect::from_center_size(Pos2::new(c.x, card.bottom() - 50.0), Vec2::new(360.0, 48.0));
        if look::button_at(
            ui,
            pal,
            b,
            Id::new("unlock"),
            "Unlock",
            Some(Icon::Lock),
            Tone::Primary,
        )
        .clicked()
            || enter
        {
            self.unlock();
        }
    }
}

/// The clock the screenshots are drawn at, so "2 hours ago" stays put.
pub(super) fn shot_now() -> u64 {
    1_790_000_000
}
