//! Everything after "Start a party" or "Join": the open door, the table,
//! and the goodbye.

use super::{friend_look, App, DiceShow, TrayTab, BAR};
use crate::flow::{self, Go, Page};
use crate::look::{self, Icon, Round, Seat, Tone};
use crate::session::Snapshot;
use crate::theme::{self, Palette};
use egui::{Align2, Color32, CornerRadius, Id, Painter, Pos2, Rect, StrokeKind, Vec2};
use sending::cue::Cue;
use sending::hero::{self, Dice, OsDice};

const DOCK_H: f32 = 92.0;
const DICE: [u32; 6] = [4, 6, 8, 10, 12, 100];

/// "Elf Bard 5 (Troubadour)" is drawn as "Elf Bard" and level 5.
fn subtitle_parts(subtitle: &str) -> (String, u32) {
    let head = subtitle.split('(').next().unwrap_or("").trim();
    let mut words: Vec<&str> = head.split_whitespace().collect();
    let level = match words.last().and_then(|w| w.parse::<u32>().ok()) {
        Some(n) => {
            words.pop();
            n
        }
        None => 0,
    };
    (words.join(" "), level)
}

fn clock(secs: u64) -> String {
    let (h, m, s) = (secs / 3600, (secs / 60) % 60, secs % 60);
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m}:{s:02}")
    }
}

fn fmt_size(bytes: u64) -> String {
    const K: f64 = 1024.0;
    let b = bytes as f64;
    if b < K {
        format!("{bytes} B")
    } else if b < K * K {
        format!("{:.0} KB", b / K)
    } else if b < K * K * K {
        format!("{:.1} MB", b / K / K)
    } else {
        format!("{:.2} GB", b / K / K / K)
    }
}

fn ring_disc(painter: &Painter, c: Pos2, r: f32, icon: Icon, pal: &Palette) {
    let disc = Rect::from_center_size(c, Vec2::splat(r * 2.0));
    look::gradient_rect(
        painter,
        disc,
        r,
        theme::mix(pal.panel_hi, pal.gold, 0.12),
        pal.panel,
    );
    painter.circle_stroke(
        c,
        r,
        look::pen(2.0, theme::mix(pal.gold_dim, pal.gold, 0.5)),
    );
    look::paint_icon(
        painter,
        Rect::from_center_size(c, Vec2::splat(r * 0.9)),
        icon,
        pal.gold,
    );
}

impl App {
    // ------------------------------------------------------------ waiting

    pub(super) fn waiting_page(&mut self, ui: &mut egui::Ui, snap: &Snapshot, pal: &Palette) {
        match self.flow.last.clone() {
            Some(Go::Join(who)) => self.dialing(ui, snap, &who, pal),
            _ => self.door_open(ui, snap, pal),
        }
    }

    fn door_open(&mut self, ui: &mut egui::Ui, snap: &Snapshot, pal: &Palette) {
        let area = ui.max_rect();
        let painter = ui.painter().clone();
        let tall = ((area.height() - 520.0) / 300.0).clamp(0.0, 1.0);
        let r = 44.0 + 14.0 * tall;
        let c = Pos2::new(area.center().x, area.top() + 70.0 + 50.0 * tall + r);
        look::ward(&painter, c, r, pal, self.now, self.reduced);
        look::medallion(&painter, c, r, self.hero.sigil, self.hero.ink, pal);
        let mut y = c.y + r * 1.6 + 22.0;
        painter.text(
            Pos2::new(c.x, y),
            Align2::CENTER_TOP,
            "Your party is open",
            theme::display(32.0 + 6.0 * tall),
            pal.text,
        );
        y += 50.0 + 6.0 * tall;
        let sub = look::para_centered(
            &painter,
            c.x,
            y,
            540.0,
            "Send the invite to a friend. They'll show up here when they arrive.",
            theme::ui_font(16.5),
            pal.muted,
        );
        y = sub.bottom() + 22.0 + 8.0 * tall;

        let card = Rect::from_center_size(
            Pos2::new(c.x, y + 40.0),
            Vec2::new(area.width().min(600.0) - 40.0, 80.0),
        );
        look::surface(&painter, card, pal, 20.0, 0.4);
        let icon = Rect::from_center_size(
            Pos2::new(card.left() + 36.0, card.center().y),
            Vec2::splat(24.0),
        );
        look::glow(&painter, icon.center(), 30.0, theme::tint(pal.ember, 60));
        look::paint_icon(&painter, icon, Icon::Spark, pal.ember_hi);
        let pending =
            self.invite_rx.is_some() || self.invite.as_ref().is_none_or(|i| i.line.is_none());
        let copied = self.invite.as_ref().map(|i| i.copied_at).unwrap_or(-1.0);
        let fresh_copy = copied >= 0.0 && self.now - copied < 6.0;
        let (head, tail) = if self.demo {
            (
                "Invite copied",
                "Paste it to a friend. It works once, for 7 days.",
            )
        } else if pending {
            (
                "Making your invite…",
                "Finding the ways in to this computer.",
            )
        } else if fresh_copy {
            (
                "Invite copied",
                "Paste it to a friend. It works once, for 7 days.",
            )
        } else {
            ("Your invite is ready", "It works once, for 7 days.")
        };
        let tx = icon.right() + 18.0;
        painter.text(
            Pos2::new(tx, card.center().y - 11.0),
            Align2::LEFT_CENTER,
            head,
            theme::strong(17.0),
            pal.text,
        );
        painter.text(
            Pos2::new(tx, card.center().y + 12.0),
            Align2::LEFT_CENTER,
            tail,
            theme::ui_font(14.5),
            pal.faint,
        );
        let copy_w = 104.0;
        let new_w = look::button_width(&painter, "New", true, 40.0);
        let copy = Rect::from_min_size(
            Pos2::new(card.right() - 18.0 - copy_w, card.center().y - 20.0),
            Vec2::new(copy_w, 40.0),
        );
        let fresh = Rect::from_min_size(
            Pos2::new(copy.left() - 8.0 - new_w, copy.top()),
            Vec2::new(new_w, 40.0),
        );
        let copy_icon = if fresh_copy || self.demo {
            Icon::Check
        } else {
            Icon::Copy
        };
        if look::button_at(
            ui,
            pal,
            copy,
            Id::new("invite-copy"),
            "Copy",
            Some(copy_icon),
            Tone::Secondary,
        )
        .clicked()
            && !pending
        {
            let ctx = ui.ctx().clone();
            self.copy_invite(&ctx);
        }
        if look::button_at(
            ui,
            pal,
            fresh,
            Id::new("invite-new"),
            "New",
            Some(Icon::Spark),
            Tone::Ghost,
        )
        .on_hover_text("Make another invite. Use it for a second friend.")
        .clicked()
        {
            self.new_invite();
        }
        y = card.bottom() + 20.0;
        let open_for = clock(snap.elapsed.as_secs());
        painter.text(
            Pos2::new(c.x, y),
            Align2::CENTER_TOP,
            format!("Open for {open_for}"),
            theme::ui_font(14.5),
            pal.faint,
        );
        y += 26.0;
        if !snap.note.is_empty() {
            let r = look::para_centered(
                &painter,
                c.x,
                y,
                520.0,
                &snap.note,
                theme::ui_font(14.5),
                pal.gold,
            );
            y = r.bottom() + 8.0;
        }
        self.tech_toggle(ui, snap, Pos2::new(c.x, y), pal);
        let close =
            Rect::from_center_size(Pos2::new(c.x, area.bottom() - 44.0), Vec2::new(200.0, 44.0));
        if look::button_at(
            ui,
            pal,
            close,
            Id::new("close-party"),
            "Close the party",
            Some(Icon::Close),
            Tone::Secondary,
        )
        .clicked()
        {
            self.session.cancel();
        }
    }

    fn dialing(&mut self, ui: &mut egui::Ui, snap: &Snapshot, who: &str, pal: &Palette) {
        let area = ui.max_rect();
        let painter = ui.painter().clone();
        let named = !who.contains(':') && !who.is_empty();
        let (sigil, ink) = friend_look(if named { who } else { "friend" });
        let r = 56.0;
        let c = Pos2::new(area.center().x, area.top() + area.height() * 0.34);
        look::ward(&painter, c, r, pal, self.now, self.reduced);
        look::medallion(&painter, c, r, sigil, ink, pal);
        let title = if named {
            format!("Calling {who}")
        } else {
            "Knocking on the door".to_string()
        };
        let mut y = c.y + r * 1.6 + 24.0;
        painter.text(
            Pos2::new(c.x, y),
            Align2::CENTER_TOP,
            title,
            theme::display(34.0),
            pal.text,
        );
        y += 52.0;
        let detail = if snap.detail.is_empty() {
            "Opening a sealed line…"
        } else {
            snap.detail.as_str()
        };
        let r2 = look::para_centered(
            &painter,
            c.x,
            y,
            480.0,
            detail,
            theme::ui_font(16.5),
            pal.muted,
        );
        y = r2.bottom() + 12.0;
        painter.text(
            Pos2::new(c.x, y),
            Align2::CENTER_TOP,
            clock(snap.elapsed.as_secs()),
            theme::ui_font(14.5),
            pal.faint,
        );
        y += 26.0;
        if !snap.note.is_empty() {
            let r = look::para_centered(
                &painter,
                c.x,
                y,
                520.0,
                &snap.note,
                theme::ui_font(14.5),
                pal.gold,
            );
            y = r.bottom() + 8.0;
        }
        self.tech_toggle(ui, snap, Pos2::new(c.x, y), pal);
        let cancel =
            Rect::from_center_size(Pos2::new(c.x, area.bottom() - 44.0), Vec2::new(160.0, 44.0));
        if look::button_at(
            ui,
            pal,
            cancel,
            Id::new("cancel-call"),
            "Cancel",
            Some(Icon::Close),
            Tone::Secondary,
        )
        .clicked()
        {
            self.session.cancel();
        }
    }

    fn tech_toggle(&mut self, ui: &mut egui::Ui, snap: &Snapshot, top: Pos2, pal: &Palette) {
        if snap.tech.is_empty() {
            return;
        }
        let label = if self.tech_open {
            "Hide details"
        } else {
            "Connection details"
        };
        let w = look::button_width(ui.painter(), label, true, 32.0);
        let b = Rect::from_min_size(Pos2::new(top.x - w * 0.5, top.y), Vec2::new(w, 32.0));
        let icon = if self.tech_open {
            Icon::Close
        } else {
            Icon::Chevron
        };
        if look::button_at(ui, pal, b, Id::new("tech"), label, Some(icon), Tone::Ghost).clicked() {
            self.tech_open = !self.tech_open;
        }
        if self.tech_open {
            look::para_centered(
                ui.painter(),
                top.x,
                b.bottom() + 8.0,
                560.0,
                &snap.tech,
                theme::mono(13.0),
                pal.faint,
            );
        }
    }

    // ------------------------------------------------------------ live

    pub(super) fn live_page(&mut self, ui: &mut egui::Ui, snap: &Snapshot, pal: &Palette) {
        let area = ui.max_rect();
        let pad = theme::scale(area.width(), 24.0, 48.0);
        let dock = Rect::from_min_max(Pos2::new(area.left(), area.bottom() - DOCK_H), area.max);
        let quest = self.tray_tab == TrayTab::Quest;
        let tray_w = (if quest { 430.0_f32 } else { 360.0 }).min(area.width() - 2.0 * pad);
        let side = self.tray_open && area.width() >= 1100.0;
        let stage_right = if side {
            area.right() - pad - tray_w - 20.0
        } else {
            area.right() - pad
        };
        let stage = Rect::from_min_max(
            Pos2::new(area.left() + pad, area.top() + 12.0),
            Pos2::new(stage_right, dock.top() - 8.0),
        );
        self.stage(ui, stage, snap, pal);
        self.dock(ui, dock, snap, pal);
        if self.tray_open {
            let h = (area.height() - DOCK_H - 28.0).min(if quest { 860.0 } else { 470.0 });
            let tray = Rect::from_min_size(
                Pos2::new(area.right() - pad - tray_w, dock.top() - 8.0 - h),
                Vec2::new(tray_w, h),
            );
            self.tray(ui, tray, snap, pal);
        }
        if snap.offer.is_some() {
            self.offer_card(
                ui,
                Rect::from_min_max(area.min, Pos2::new(stage_right, area.bottom())),
                snap,
                pal,
            );
        }
    }

    fn stage(&mut self, ui: &mut egui::Ui, stage: Rect, snap: &Snapshot, pal: &Palette) {
        let painter = ui.painter().clone();
        let n = snap.faces.len().max(1);
        let gap = 16.0;
        let (cols, [cw, ch]) = flow::party_grid(n, stage.width(), stage.height(), gap);
        let cols = cols.max(1);
        let rows = n.div_ceil(cols);
        let grid_h = rows as f32 * ch + (rows as f32 - 1.0) * gap;
        let top = stage.center().y - grid_h * 0.5;
        for (i, face) in snap.faces.iter().enumerate() {
            let row = i / cols;
            let in_row = if row + 1 == rows {
                n - row * cols
            } else {
                cols
            };
            let row_w = in_row as f32 * cw + (in_row as f32 - 1.0) * gap;
            let col = i % cols;
            let x = stage.center().x - row_w * 0.5 + col as f32 * (cw + gap);
            let rect = Rect::from_min_size(
                Pos2::new(x, top + row as f32 * (ch + gap)),
                Vec2::new(cw, ch),
            );
            let voice = ui.ctx().animate_value_with_time(
                Id::new(("voice", i, &face.name)),
                face.meter,
                0.12,
            );
            let (line, level) = if face.me {
                (self.hero.line.clone(), self.hero.level)
            } else {
                subtitle_parts(&face.subtitle)
            };
            let muted = face.me && snap.muted;
            let seat = Seat {
                name: &face.name,
                line: &line,
                level,
                sigil: face.sigil,
                ink: face.ink,
                voice: if face.me && snap.ptt && !self.talking && !self.demo {
                    0.0
                } else {
                    voice
                },
                me: face.me,
                muted,
                joining: false,
            };
            look::seat_card(&painter, pal, rect, &seat, self.now, self.reduced);
        }
    }

    fn dock(&mut self, ui: &mut egui::Ui, dock: Rect, snap: &Snapshot, pal: &Palette) {
        let r = 27.0;
        let spacing = 18.0;
        let hold_w = if snap.ptt { 168.0 } else { 0.0 };
        let count = 4.0;
        let width = count * r * 2.0
            + (count - 1.0) * spacing
            + 2.0 * 18.0
            + if snap.ptt { hold_w + spacing } else { 0.0 }
            + 18.0;
        let pill = Rect::from_center_size(
            Pos2::new(dock.center().x, dock.center().y - 6.0),
            Vec2::new(width, r * 2.0 + 20.0),
        );
        let painter = ui.painter().clone();
        look::surface(&painter, pill, pal, pill.height() * 0.5, 0.8);
        let mut x = pill.left() + 18.0;
        if snap.ptt {
            let hold = Rect::from_min_size(
                Pos2::new(x, pill.center().y - r),
                Vec2::new(hold_w, r * 2.0),
            );
            let talking = self.talking || (self.demo && !snap.muted);
            let tone = if talking {
                Tone::Primary
            } else {
                Tone::Secondary
            };
            let resp = look::button_at(
                ui,
                pal,
                hold,
                Id::new("hold-talk"),
                "Hold to talk",
                Some(Icon::Hold),
                tone,
            )
            .on_hover_text("Or hold Space");
            if resp.is_pointer_button_down_on() {
                self.hold_talk = true;
            }
            x = hold.right() + spacing;
        }
        let center = |x: &mut f32| {
            let c = Pos2::new(*x + r, pill.center().y);
            *x += 2.0 * r + spacing;
            c
        };
        let mic_state = if snap.muted { Round::Off } else { Round::Plain };
        let mic_icon = if snap.muted { Icon::MicOff } else { Icon::Mic };
        let tip = if snap.muted { "Unmute (M)" } else { "Mute (M)" };
        if look::round_button(
            ui,
            pal,
            center(&mut x),
            r,
            Id::new("mic"),
            mic_icon,
            mic_state,
        )
        .on_hover_text(tip)
        .clicked()
        {
            self.session.set_mute(!snap.muted);
        }
        let deaf_state = if snap.deafened {
            Round::Off
        } else {
            Round::Plain
        };
        let deaf_icon = if snap.deafened {
            Icon::HeadphonesOff
        } else {
            Icon::Headphones
        };
        let tip = if snap.deafened {
            "Turn sound back on (O)"
        } else {
            "Deafen (O)"
        };
        if look::round_button(
            ui,
            pal,
            center(&mut x),
            r,
            Id::new("deafen"),
            deaf_icon,
            deaf_state,
        )
        .on_hover_text(tip)
        .clicked()
        {
            self.session.set_deafen(!snap.deafened);
        }
        if look::round_button(
            ui,
            pal,
            center(&mut x),
            r,
            Id::new("leave"),
            Icon::Leave,
            Round::Leave,
        )
        .on_hover_text("Leave the table")
        .clicked()
        {
            self.session.leave();
        }
        let tray_c = Pos2::new(x + 18.0 + r * 0.82, pill.center().y);
        painter.line_segment(
            [
                Pos2::new(x + 4.0, pill.center().y - 18.0),
                Pos2::new(x + 4.0, pill.center().y + 18.0),
            ],
            look::pen(1.0, theme::tint(pal.gold, 50)),
        );
        let state = if self.tray_open {
            Round::Lit
        } else {
            Round::Plain
        };
        if look::round_button(
            ui,
            pal,
            tray_c,
            r * 0.82,
            Id::new("satchel"),
            Icon::Satchel,
            state,
        )
        .on_hover_text("Dice, files, and your journey")
        .clicked()
        {
            self.tray_open = !self.tray_open;
        }
    }

    pub(super) fn bar_title(&self, painter: &Painter, bar: Rect, snap: &Snapshot, pal: &Palette) {
        let others: Vec<&str> = snap
            .faces
            .iter()
            .filter(|f| !f.me)
            .map(|f| f.name.as_str())
            .collect();
        let title = match others.len() {
            0 => "At the table".to_string(),
            1 => format!("At the table with {}", others[0]),
            n => format!("{} at the table", n + 1),
        };
        let font = theme::strong(16.5);
        let tw = look::measure(painter, &title, font.clone()).x;
        let time = clock(snap.elapsed.as_secs());
        let x = bar.center().x - (tw + 70.0) * 0.5;
        look::glow(
            painter,
            Pos2::new(x - 14.0, bar.center().y),
            12.0,
            theme::tint(pal.ok, 90),
        );
        painter.circle_filled(Pos2::new(x - 14.0, bar.center().y), 4.5, pal.ok);
        painter.text(
            Pos2::new(x, bar.center().y),
            Align2::LEFT_CENTER,
            title,
            font,
            pal.text,
        );
        look::chip(
            painter,
            Pos2::new(x + tw + 12.0, bar.center().y),
            &time,
            pal.muted,
            pal,
        );
    }

    // ------------------------------------------------------------ tray

    fn tray(&mut self, ui: &mut egui::Ui, tray: Rect, snap: &Snapshot, pal: &Palette) {
        let painter = ui.painter().clone();
        look::surface(&painter, tray, pal, 22.0, 1.0);
        let inner = tray.shrink(20.0);
        let tabs = Rect::from_min_size(inner.min, Vec2::new(inner.width() - 46.0, 40.0));
        let current = match self.tray_tab {
            TrayTab::Dice => 0,
            TrayTab::Files => 1,
            TrayTab::Quest => 2,
            TrayTab::Journey => 3,
        };
        if let Some(i) = look::segmented(
            ui,
            pal,
            tabs,
            Id::new("tray-tabs"),
            &["Dice", "Files", "Quest", "Journey"],
            current,
        ) {
            self.tray_tab = [
                TrayTab::Dice,
                TrayTab::Files,
                TrayTab::Quest,
                TrayTab::Journey,
            ][i];
        }
        let close = Rect::from_min_size(
            Pos2::new(inner.right() - 38.0, inner.top() + 1.0),
            Vec2::splat(38.0),
        );
        if look::icon_button(
            ui,
            pal,
            close,
            Id::new("tray-close"),
            Icon::Close,
            "Close (Esc)",
        )
        .clicked()
        {
            self.tray_open = false;
        }
        let footer_h = if snap.hosting && self.tray_tab != TrayTab::Quest {
            56.0
        } else {
            0.0
        };
        let body = Rect::from_min_max(
            Pos2::new(inner.left(), tabs.bottom() + 18.0),
            Pos2::new(inner.right(), inner.bottom() - footer_h),
        );
        match self.tray_tab {
            TrayTab::Dice => self.dice_tab(ui, body, snap, pal),
            TrayTab::Files => self.files_tab(ui, body, snap, pal),
            TrayTab::Quest => self.quest_tab(ui, body, pal),
            TrayTab::Journey => self.journey_tab(&painter, body, pal),
        }
        if footer_h > 0.0 {
            let b = Rect::from_min_max(Pos2::new(inner.left(), inner.bottom() - 44.0), inner.max);
            if look::button_at(
                ui,
                pal,
                b,
                Id::new("tray-invite"),
                "Invite another friend",
                Some(Icon::People),
                Tone::Secondary,
            )
            .clicked()
            {
                self.new_invite();
            }
        }
    }

    fn dice_tab(&mut self, ui: &mut egui::Ui, body: Rect, snap: &Snapshot, pal: &Palette) {
        let painter = ui.painter().clone();
        let big = Rect::from_min_size(body.min, Vec2::new(body.width(), 54.0));
        if look::button_at(
            ui,
            pal,
            big,
            Id::new("roll-d20"),
            "Roll a d20",
            Some(Icon::Dice),
            Tone::Primary,
        )
        .clicked()
        {
            self.roll(20);
        }
        let gap = 8.0;
        let w = (body.width() - 2.0 * gap) / 3.0;
        for (i, sides) in DICE.into_iter().enumerate() {
            let r = Rect::from_min_size(
                Pos2::new(
                    body.left() + (i % 3) as f32 * (w + gap),
                    big.bottom() + 12.0 + (i / 3) as f32 * (44.0 + gap),
                ),
                Vec2::new(w, 44.0),
            );
            if look::button_at(
                ui,
                pal,
                r,
                Id::new(("roll", sides)),
                &format!("d{sides}"),
                None,
                Tone::Secondary,
            )
            .clicked()
            {
                self.roll(sides);
            }
        }
        let mut y = big.bottom() + 12.0 + 2.0 * 44.0 + gap + 22.0;
        super::kicker(&painter, Pos2::new(body.left(), y), "RECENT ROLLS", pal);
        y += 24.0;
        let rolls: Vec<&String> = snap
            .chat
            .iter()
            .rev()
            .filter(|l| l.contains(" rolls "))
            .take(4)
            .collect();
        if rolls.is_empty() {
            painter.text(
                Pos2::new(body.left(), y),
                Align2::LEFT_TOP,
                "Everyone sees what you roll.",
                theme::ui_font(14.5),
                pal.faint,
            );
        }
        for line in rolls {
            if y + 20.0 > body.bottom() {
                break;
            }
            let r = look::text(
                &painter,
                Pos2::new(body.left() + 26.0, y),
                Align2::LEFT_TOP,
                line,
                theme::ui_font(14.5),
                pal.muted,
            );
            look::paint_icon(
                &painter,
                Rect::from_center_size(
                    Pos2::new(body.left() + 9.0, r.center().y),
                    Vec2::splat(16.0),
                ),
                Icon::Dice,
                pal.gold_dim,
            );
            y += 24.0;
        }
    }

    fn files_tab(&mut self, ui: &mut egui::Ui, body: Rect, snap: &Snapshot, pal: &Palette) {
        let painter = ui.painter().clone();
        let zone_h = if snap.transfers.is_empty() {
            body.height().min(190.0)
        } else {
            96.0
        };
        let zone = Rect::from_min_size(body.min, Vec2::new(body.width(), zone_h));
        look::well(&painter, zone, pal, 16.0);
        dashed_round(&painter, zone.shrink(6.0), 12.0, theme::tint(pal.gold, 70));
        let big = zone_h > 120.0;
        let icon_c = if big {
            Pos2::new(zone.center().x, zone.center().y - 22.0)
        } else {
            Pos2::new(zone.left() + 44.0, zone.center().y)
        };
        look::paint_icon(
            &painter,
            Rect::from_center_size(icon_c, Vec2::splat(if big { 34.0 } else { 26.0 })),
            Icon::Folder,
            pal.gold,
        );
        let (head, tail) = (
            "Drop a file on the window",
            "Everyone at the table can take a copy.",
        );
        if big {
            painter.text(
                Pos2::new(zone.center().x, zone.center().y + 18.0),
                Align2::CENTER_CENTER,
                head,
                theme::strong(15.5),
                pal.text,
            );
            painter.text(
                Pos2::new(zone.center().x, zone.center().y + 40.0),
                Align2::CENTER_CENTER,
                tail,
                theme::ui_font(14.0),
                pal.faint,
            );
        } else {
            painter.text(
                Pos2::new(icon_c.x + 30.0, zone.center().y - 10.0),
                Align2::LEFT_CENTER,
                head,
                theme::strong(15.0),
                pal.text,
            );
            painter.text(
                Pos2::new(icon_c.x + 30.0, zone.center().y + 11.0),
                Align2::LEFT_CENTER,
                tail,
                theme::ui_font(13.5),
                pal.faint,
            );
        }
        let mut y = zone.bottom() + 16.0;
        for t in &snap.transfers {
            if y + 54.0 > body.bottom() {
                break;
            }
            let arrow = if t.outgoing {
                Icon::Leave
            } else {
                Icon::Folder
            };
            look::paint_icon(
                &painter,
                Rect::from_center_size(Pos2::new(body.left() + 10.0, y + 11.0), Vec2::splat(18.0)),
                arrow,
                pal.gold,
            );
            let name = look::fit(
                &painter,
                &t.name,
                body.width() - 30.0,
                15.0,
                12.0,
                theme::strong,
            );
            painter.text(
                Pos2::new(body.left() + 30.0, y + 11.0),
                Align2::LEFT_CENTER,
                &t.name,
                theme::strong(name),
                pal.text,
            );
            painter.text(
                Pos2::new(body.left() + 30.0, y + 32.0),
                Align2::LEFT_CENTER,
                &t.words,
                theme::ui_font(13.5),
                pal.faint,
            );
            let bar = Rect::from_min_size(
                Pos2::new(body.left() + 30.0, y + 46.0),
                Vec2::new(body.width() - 30.0, 5.0),
            );
            look::xp_bar(&painter, bar, t.done, pal);
            y += 62.0;
        }
    }

    fn journey_tab(&self, painter: &Painter, body: Rect, pal: &Palette) {
        let c = Pos2::new(body.left() + 34.0, body.top() + 34.0);
        look::medallion(painter, c, 34.0, self.hero.sigil, self.hero.ink, pal);
        painter.text(
            Pos2::new(c.x + 50.0, c.y - 12.0),
            Align2::LEFT_CENTER,
            self.shown_name(),
            theme::display(20.0),
            pal.text,
        );
        let line = if self.hero.line.is_empty() {
            format!("Level {}", self.hero.level)
        } else {
            format!("{}  ·  Level {}", self.hero.line, self.hero.level)
        };
        painter.text(
            Pos2::new(c.x + 50.0, c.y + 13.0),
            Align2::LEFT_CENTER,
            line,
            theme::ui_font(14.5),
            pal.muted,
        );
        let bar = Rect::from_min_size(
            Pos2::new(body.left(), c.y + 62.0),
            Vec2::new(body.width(), 10.0),
        );
        look::xp_bar(painter, bar, self.hero.frac, pal);
        painter.text(
            Pos2::new(bar.left(), bar.bottom() + 10.0),
            Align2::LEFT_TOP,
            "Toward the next level",
            theme::ui_font(13.5),
            pal.faint,
        );
        painter.text(
            Pos2::new(bar.right(), bar.bottom() + 10.0),
            Align2::RIGHT_TOP,
            &self.hero.xp,
            theme::strong(13.5),
            pal.gold,
        );
        look::para(
            painter,
            Pos2::new(body.left(), bar.bottom() + 44.0),
            body.width(),
            "Every call earns XP, more the longer you stay. A natural 20 as you sit down earns a bonus.",
            theme::ui_font(14.5),
            pal.muted,
        );
    }

    fn roll(&mut self, sides: u32) {
        let face = OsDice.roll(sides);
        if !self.demo {
            if self.settings.cues {
                sending::cue::play(Cue::Dice);
            }
            self.session
                .say(hero::roll_line(&self.shown_name(), sides, face));
        }
        self.dice = Some(DiceShow {
            sides,
            face,
            started: self.now,
            who: None,
        });
    }

    fn offer_card(&mut self, ui: &mut egui::Ui, room: Rect, snap: &Snapshot, pal: &Palette) {
        let Some(offer) = &snap.offer else {
            return;
        };
        let (leg, id) = (offer.leg, offer.id);
        let w = room.width().min(560.0) - 32.0;
        let card = Rect::from_center_size(
            Pos2::new(room.center().x, room.top() + 46.0),
            Vec2::new(w, 76.0),
        );
        let painter = ui.painter().clone();
        look::surface(&painter, card, pal, 20.0, 1.0);
        let icon = Rect::from_center_size(
            Pos2::new(card.left() + 34.0, card.center().y),
            Vec2::splat(24.0),
        );
        look::paint_icon(&painter, icon, Icon::File, pal.gold);
        let take_w = 92.0;
        let no_w = look::button_width(&painter, "No thanks", false, 38.0);
        let text_w = card.width() - 70.0 - take_w - no_w - 36.0;
        let size = look::fit(&painter, &offer.name, text_w, 16.0, 12.0, theme::strong);
        painter.text(
            Pos2::new(icon.right() + 16.0, card.center().y - 11.0),
            Align2::LEFT_CENTER,
            &offer.name,
            theme::strong(size),
            pal.text,
        );
        painter.text(
            Pos2::new(icon.right() + 16.0, card.center().y + 12.0),
            Align2::LEFT_CENTER,
            format!("A file for you  ·  {}", fmt_size(offer.size)),
            theme::ui_font(14.0),
            pal.faint,
        );
        let take = Rect::from_min_size(
            Pos2::new(card.right() - 18.0 - take_w, card.center().y - 19.0),
            Vec2::new(take_w, 38.0),
        );
        let no = Rect::from_min_size(
            Pos2::new(take.left() - 8.0 - no_w, take.top()),
            Vec2::new(no_w, 38.0),
        );
        if look::button_at(
            ui,
            pal,
            take,
            Id::new("offer-take"),
            "Take",
            None,
            Tone::Primary,
        )
        .clicked()
        {
            self.take_file(leg, id);
        }
        if look::button_at(
            ui,
            pal,
            no,
            Id::new("offer-no"),
            "No thanks",
            None,
            Tone::Ghost,
        )
        .clicked()
            && !self.demo
        {
            self.session.decline_offer(leg, id);
        }
    }

    fn take_file(&mut self, leg: u8, id: u32) {
        if self.demo {
            return;
        }
        let typed = self.save_folder.trim().to_string();
        let path = if typed.is_empty() {
            sending::transfer::default_save_dir()
        } else {
            sending::transfer::clean_typed_path(&typed)
        };
        if !path.is_dir() {
            self.say(
                "Your save folder doesn't exist yet. Pick another in Settings.",
                true,
            );
            return;
        }
        self.session.set_save_dir(path);
        self.session.accept_offer(leg, id);
        self.tray_open = true;
        self.tray_tab = TrayTab::Files;
    }

    // ------------------------------------------------------------ ended

    pub(super) fn ended_page(&mut self, ui: &mut egui::Ui, snap: &Snapshot, pal: &Palette) {
        let area = ui.max_rect();
        let painter = ui.painter().clone();
        let retry = self.flow.retry();
        let failed = !self.flow.went_live;
        let r = 54.0;
        let c = Pos2::new(area.center().x, area.top() + area.height() * 0.3);
        if failed {
            look::glow(&painter, c, r * 2.6, theme::tint(pal.glow, 40));
            ring_disc(&painter, c, r, Icon::Shield, pal);
        } else {
            look::aura(
                &painter,
                c,
                r,
                if snap.note.is_empty() { 0.2 } else { 0.7 },
                self.hero.ink,
                pal,
                (!self.reduced).then_some(self.now),
            );
            look::medallion(&painter, c, r, self.hero.sigil, self.hero.ink, pal);
        }
        let title = if failed {
            "Couldn't connect"
        } else {
            "Until next time"
        };
        let mut y = c.y + r + 34.0;
        painter.text(
            Pos2::new(c.x, y),
            Align2::CENTER_TOP,
            title,
            theme::display(36.0),
            pal.text,
        );
        y += 54.0;
        if !snap.detail.is_empty() {
            let rr = look::para_centered(
                &painter,
                c.x,
                y,
                520.0,
                &snap.detail,
                theme::ui_font(16.5),
                pal.muted,
            );
            y = rr.bottom() + 16.0;
        }
        if !snap.note.is_empty() {
            let font = theme::display(20.0);
            let tw = look::measure(&painter, &snap.note, font.clone()).x;
            let pill = Rect::from_center_size(Pos2::new(c.x, y + 22.0), Vec2::new(tw + 64.0, 44.0));
            look::shadow(&painter, pill, 22.0, 24.0, 0.0, theme::tint(pal.ember, 60));
            look::gradient_rect(
                &painter,
                pill,
                22.0,
                theme::mix(pal.panel_hi, pal.gold, 0.18),
                pal.panel,
            );
            painter.rect_stroke(
                pill,
                CornerRadius::same(22),
                look::pen(1.0, theme::tint(pal.gold, 140)),
                StrokeKind::Inside,
            );
            look::paint_icon(
                &painter,
                Rect::from_center_size(
                    Pos2::new(pill.left() + 26.0, pill.center().y),
                    Vec2::splat(18.0),
                ),
                Icon::Star,
                pal.gold,
            );
            painter.text(
                Pos2::new(pill.left() + 44.0, pill.center().y),
                Align2::LEFT_CENTER,
                &snap.note,
                font,
                pal.gold,
            );
            y = pill.bottom() + 16.0;
        }
        y += 18.0;
        let w = 200.0;
        let size = Vec2::new(w, 52.0);
        let (home_rect, home_tone) = match &retry {
            Some(go) => {
                let again = Rect::from_min_size(Pos2::new(c.x - w - 6.0, y), size);
                if look::button_at(
                    ui,
                    pal,
                    again,
                    Id::new("retry"),
                    "Try again",
                    Some(Icon::Spark),
                    Tone::Primary,
                )
                .clicked()
                {
                    self.session.back_to_lobby();
                    self.join(go.clone());
                }
                (
                    Rect::from_min_size(Pos2::new(c.x + 6.0, y), size),
                    Tone::Secondary,
                )
            }
            None => (
                Rect::from_min_size(Pos2::new(c.x - w * 0.5, y), size),
                Tone::Primary,
            ),
        };
        if look::button_at(
            ui,
            pal,
            home_rect,
            Id::new("back-home"),
            "Back home",
            None,
            home_tone,
        )
        .clicked()
        {
            self.session.back_to_lobby();
            self.flow.page = Page::Home;
        }
    }
}

/// The "drop it here" veil over the call while a file hovers the window.
pub(super) fn drop_hint(ui: &mut egui::Ui, rect: Rect, pal: &Palette) {
    let layer = egui::LayerId::new(egui::Order::Foreground, Id::new("drop-hint"));
    let painter = ui.painter().clone().with_layer_id(layer);
    painter.rect_filled(rect, CornerRadius::ZERO, Color32::from_black_alpha(150));
    let zone = rect.shrink2(Vec2::new(40.0, BAR * 0.5 + 30.0));
    dashed_round(&painter, zone, 26.0, theme::tint(pal.gold, 180));
    let c = zone.center();
    look::glow(&painter, c, 140.0, theme::tint(pal.ember, 60));
    look::paint_icon(
        &painter,
        Rect::from_center_size(c - Vec2::new(0.0, 30.0), Vec2::splat(52.0)),
        Icon::Folder,
        pal.gold,
    );
    painter.text(
        c + Vec2::new(0.0, 30.0),
        Align2::CENTER_CENTER,
        "Drop to share with the table",
        theme::display(26.0),
        pal.text,
    );
}

fn dashed_round(painter: &Painter, rect: Rect, radius: f32, color: Color32) {
    let points: Vec<Pos2> = look::rounded_outline(rect, radius)
        .into_iter()
        .map(|(p, _)| p)
        .collect();
    if points.len() < 2 {
        return;
    }
    let mut closed = points.clone();
    closed.push(points[0]);
    let shapes = egui::Shape::dashed_line(&closed, look::pen(1.5, color), 8.0, 6.0);
    painter.extend(shapes);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_card_subtitle_splits_into_words_and_a_level() {
        assert_eq!(
            subtitle_parts("Elf Bard 5 (Troubadour)"),
            ("Elf Bard".into(), 5)
        );
        assert_eq!(
            subtitle_parts("Half-Orc Fighter 12"),
            ("Half-Orc Fighter".into(), 12)
        );
        assert_eq!(subtitle_parts(""), (String::new(), 0));
        assert_eq!(subtitle_parts("Wanderer"), ("Wanderer".into(), 0));
    }

    #[test]
    fn clocks_and_sizes_read_plainly() {
        assert_eq!(clock(5), "0:05");
        assert_eq!(clock(12 * 60 + 34), "12:34");
        assert_eq!(clock(3600 + 61), "1:01:01");
        assert_eq!(fmt_size(900), "900 B");
        assert_eq!(fmt_size(2048), "2 KB");
        assert_eq!(fmt_size(5 * 1024 * 1024 + 300_000), "5.3 MB");
    }
}
