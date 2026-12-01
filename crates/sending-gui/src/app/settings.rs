//! Settings: the few things worth changing up front, and an Advanced drawer
//! for the relay, audio cleanup, and the fine print.

use super::App;
use crate::flow::Page;
use crate::hotkey::{self, GlobalKey};
use crate::look::{self, Icon, Tone};
use crate::state::{self, RelayEdit, ThemeChoice};
use crate::theme::{self, Palette};
use egui::{Align2, Id, Painter, Pos2, Rect, Sense, Vec2};
use sending::table;
use sending_proto::PROTOCOL_VERSION;

const KEYS: [GlobalKey; 4] = [
    GlobalKey::Alt,
    GlobalKey::Ctrl,
    GlobalKey::Space,
    GlobalKey::F13,
];

/// Space a section header takes before its first control.
const HEAD: f32 = 62.0;
const SECTION_PAD: f32 = 24.0;
const SECTION_GAP: f32 = 18.0;

const VOICE_H: f32 =
    HEAD + 24.0 + 44.0 + 16.0 + 24.0 + 44.0 + 20.0 + 24.0 + 42.0 + 30.0 + SECTION_PAD;
const HERO_H: f32 = HEAD + 56.0 + SECTION_PAD;
const LOOK_H: f32 = HEAD + 24.0 + 42.0 + 14.0 + 56.0 + 6.0 + 56.0 + SECTION_PAD;
const FILES_H: f32 = HEAD + 46.0 + 30.0 + SECTION_PAD;
const DRAWER_H: f32 = 64.0;
const CLEAN_H: f32 = HEAD + 3.0 * 60.0 + SECTION_PAD - 8.0;
const RELAY_H: f32 = HEAD + 46.0 + 54.0 + 60.0 + 50.0 + SECTION_PAD;
const PRINT_H: f32 = HEAD + 3.0 * 48.0 + SECTION_PAD;

fn section(painter: &Painter, rect: Rect, pal: &Palette, icon: Icon, title: &str) -> Rect {
    look::surface(painter, rect, pal, 20.0, 0.0);
    let icon_rect = Rect::from_center_size(
        Pos2::new(rect.left() + SECTION_PAD + 10.0, rect.top() + 32.0),
        Vec2::splat(20.0),
    );
    look::paint_icon(painter, icon_rect, icon, pal.gold);
    painter.text(
        Pos2::new(icon_rect.right() + 12.0, icon_rect.center().y + 1.0),
        Align2::LEFT_CENTER,
        title,
        theme::display(19.0),
        pal.text,
    );
    Rect::from_min_max(
        Pos2::new(rect.left() + SECTION_PAD, rect.top() + HEAD),
        Pos2::new(rect.right() - SECTION_PAD, rect.bottom() - SECTION_PAD),
    )
}

fn label(painter: &Painter, pos: Pos2, text: &str, pal: &Palette) {
    painter.text(pos, Align2::LEFT_TOP, text, theme::strong(14.0), pal.muted);
}

impl App {
    pub(super) fn settings_page(&mut self, ui: &mut egui::Ui, pal: &Palette) {
        let area = ui.max_rect();
        let pad = theme::scale(area.width(), 30.0, 60.0);
        let head = Rect::from_min_max(
            Pos2::new(area.left() + pad, area.top() + 4.0),
            Pos2::new(area.right() - pad, area.top() + 56.0),
        );
        let painter = ui.painter().clone();
        let back = Rect::from_min_size(
            Pos2::new(head.left() - 10.0, head.top() + 4.0),
            Vec2::new(96.0, 40.0),
        );
        if look::button_at(
            ui,
            pal,
            back,
            Id::new("settings-back"),
            "Home",
            Some(Icon::Back),
            Tone::Ghost,
        )
        .clicked()
        {
            self.persist();
            self.open_page(Page::Home);
        }
        painter.text(
            Pos2::new(back.right() + 14.0, back.center().y),
            Align2::LEFT_CENTER,
            "Settings",
            theme::display(30.0),
            pal.text,
        );

        let body = Rect::from_min_max(Pos2::new(area.left(), head.bottom() + 8.0), area.max);
        let width = body.width() - 2.0 * pad;
        let two = width >= 720.0;
        let col_w = if two {
            (width - SECTION_GAP) * 0.5
        } else {
            width
        };
        let left_h = VOICE_H + SECTION_GAP + HERO_H;
        let right_h = LOOK_H + SECTION_GAP + FILES_H;
        let top_h = if two {
            left_h.max(right_h)
        } else {
            left_h + SECTION_GAP + right_h
        };
        let adv_h = if two {
            CLEAN_H.max(RELAY_H) + SECTION_GAP + PRINT_H
        } else {
            CLEAN_H + RELAY_H + PRINT_H + 2.0 * SECTION_GAP
        };
        let open = ui.ctx().animate_bool_with_time(
            Id::new("advanced-open"),
            self.advanced_open,
            if self.reduced { 0.0 } else { 0.22 },
        );
        let total = top_h + SECTION_GAP + DRAWER_H + open * (SECTION_GAP + adv_h) + pad * 0.7;

        let mut scroll = egui::ScrollArea::vertical()
            .id_salt("settings-scroll")
            .auto_shrink([false, false]);
        if self.shot_wants_advanced() {
            scroll = scroll.vertical_scroll_offset(top_h + SECTION_GAP - 8.0);
        }
        ui.scope_builder(egui::UiBuilder::new().max_rect(body), |ui| {
            scroll.show(ui, |ui| {
                let (space, _) =
                    ui.allocate_exact_size(Vec2::new(ui.available_width(), total), Sense::hover());
                let x0 = space.left() + pad;
                let y0 = space.top();
                let col = |i: usize, y: f32, h: f32| {
                    let x = if two {
                        x0 + i as f32 * (col_w + SECTION_GAP)
                    } else {
                        x0
                    };
                    Rect::from_min_size(Pos2::new(x, y), Vec2::new(col_w, h))
                };
                let (look_y, files_y) = if two {
                    (y0, y0 + LOOK_H + SECTION_GAP)
                } else {
                    let y = y0 + left_h + SECTION_GAP;
                    (y, y + LOOK_H + SECTION_GAP)
                };
                self.voice_section(ui, col(0, y0, VOICE_H), pal);
                self.hero_section(ui, col(0, y0 + VOICE_H + SECTION_GAP, HERO_H), pal);
                self.look_section(ui, col(1, look_y, LOOK_H), pal);
                self.files_section(ui, col(1, files_y, FILES_H), pal);

                let drawer = Rect::from_min_size(
                    Pos2::new(x0, y0 + top_h + SECTION_GAP),
                    Vec2::new(width, DRAWER_H),
                );
                if self.drawer(ui, drawer, open, pal) {
                    self.advanced_open = !self.advanced_open;
                    if self.advanced_open {
                        ui.scroll_to_rect(drawer.translate(Vec2::new(0.0, 200.0)), None);
                    }
                }
                if open > 0.01 {
                    let y = drawer.bottom() + SECTION_GAP;
                    ui.multiply_opacity(open);
                    let (relay_y, print_y) = if two {
                        (y, y + CLEAN_H.max(RELAY_H) + SECTION_GAP)
                    } else {
                        let r = y + CLEAN_H + SECTION_GAP;
                        (r, r + RELAY_H + SECTION_GAP)
                    };
                    self.cleanup_section(ui, col(0, y, CLEAN_H), pal);
                    self.relay_section(ui, col(1, relay_y, RELAY_H), pal);
                    let print =
                        Rect::from_min_size(Pos2::new(x0, print_y), Vec2::new(width, PRINT_H));
                    self.fine_print(ui, print, pal);
                }
            });
        });
    }

    fn voice_section(&mut self, ui: &mut egui::Ui, rect: Rect, pal: &Palette) {
        let painter = ui.painter().clone();
        let inner = section(&painter, rect, pal, Icon::Mic, "Voice");
        let mut y = inner.top();
        label(&painter, Pos2::new(inner.left(), y), "Microphone", pal);
        y += 24.0;
        let mic = Rect::from_min_size(Pos2::new(inner.left(), y), Vec2::new(inner.width(), 44.0));
        let inputs = self.inputs.clone();
        if let Some(pick) = device_combo(ui, mic, "mic", &self.settings.input, &inputs) {
            self.settings.input = pick;
            self.persist();
        }
        y += 44.0 + 16.0;
        label(&painter, Pos2::new(inner.left(), y), "Speakers", pal);
        y += 24.0;
        let out = Rect::from_min_size(Pos2::new(inner.left(), y), Vec2::new(inner.width(), 44.0));
        let outputs = self.outputs.clone();
        if let Some(pick) = device_combo(ui, out, "speakers", &self.settings.output, &outputs) {
            self.settings.output = pick;
            self.persist();
        }
        y += 44.0 + 20.0;
        label(&painter, Pos2::new(inner.left(), y), "How you talk", pal);
        y += 24.0;
        let seg = Rect::from_min_size(Pos2::new(inner.left(), y), Vec2::new(inner.width(), 42.0));
        let picked = look::segmented(
            ui,
            pal,
            seg,
            Id::new("talk-mode"),
            &["Open mic", "Push to talk"],
            self.settings.ptt as usize,
        );
        if let Some(i) = picked {
            self.settings.ptt = i == 1;
            self.persist();
        }
        y += 42.0 + 10.0;
        let hint = if self.settings.ptt {
            "Hold Space, or the talk button, to speak."
        } else {
            "Your mic is live whenever you aren't muted."
        };
        painter.text(
            Pos2::new(inner.left(), y),
            Align2::LEFT_TOP,
            hint,
            theme::ui_font(14.0),
            pal.faint,
        );
    }

    fn hero_section(&mut self, ui: &mut egui::Ui, rect: Rect, pal: &Palette) {
        let painter = ui.painter().clone();
        let inner = section(&painter, rect, pal, Icon::Star, "Character");
        let c = Pos2::new(inner.left() + 24.0, inner.top() + 24.0);
        look::medallion(&painter, c, 24.0, self.hero.sigil, self.hero.ink, pal);
        let x = c.x + 40.0;
        painter.text(
            Pos2::new(x, c.y - 10.0),
            Align2::LEFT_CENTER,
            self.shown_name(),
            theme::strong(17.0),
            pal.text,
        );
        let line = if self.hero.made {
            format!("{}  ·  Level {}", self.hero.line, self.hero.level)
        } else {
            "No sheet yet. You'll sit in as a bard.".to_string()
        };
        painter.text(
            Pos2::new(x, c.y + 12.0),
            Align2::LEFT_CENTER,
            line,
            theme::ui_font(14.0),
            pal.faint,
        );
        let b = Rect::from_min_size(
            Pos2::new(inner.right() - 96.0, c.y - 19.0),
            Vec2::new(96.0, 38.0),
        );
        if look::button_at(
            ui,
            pal,
            b,
            Id::new("settings-hero"),
            "Edit",
            Some(Icon::Edit),
            Tone::Secondary,
        )
        .clicked()
        {
            self.persist();
            self.open_page(Page::Character);
        }
    }

    fn look_section(&mut self, ui: &mut egui::Ui, rect: Rect, pal: &Palette) {
        let painter = ui.painter().clone();
        let inner = section(&painter, rect, pal, Icon::Spark, "Look and feel");
        let mut y = inner.top();
        label(&painter, Pos2::new(inner.left(), y), "Theme", pal);
        y += 24.0;
        let seg = Rect::from_min_size(Pos2::new(inner.left(), y), Vec2::new(inner.width(), 42.0));
        let current = if self.obsidian() { 0 } else { 1 };
        if let Some(i) = look::segmented(
            ui,
            pal,
            seg,
            Id::new("theme"),
            &["Obsidian", "Parchment"],
            current,
        ) {
            self.settings.theme = if i == 0 {
                None
            } else {
                Some(ThemeChoice::Light)
            };
            self.persist();
        }
        y += 42.0 + 14.0;
        let row = Rect::from_min_size(Pos2::new(inner.left(), y), Vec2::new(inner.width(), 56.0));
        let detail = if self.system_reduced {
            "Your system already asks for less motion."
        } else {
            "Fewer moving lights and softer fades."
        };
        if look::switch(
            ui,
            pal,
            row,
            Id::new("calm"),
            &mut self.settings.calm,
            "Calm the window",
            detail,
        )
        .changed()
        {
            self.persist();
        }
        y += 56.0 + 6.0;
        let row = Rect::from_min_size(Pos2::new(inner.left(), y), Vec2::new(inner.width(), 56.0));
        if look::switch(
            ui,
            pal,
            row,
            Id::new("cues"),
            &mut self.settings.cues,
            "Sound cues",
            "Soft tones for rolls, levels, and files.",
        )
        .changed()
        {
            self.persist();
        }
    }

    fn files_section(&mut self, ui: &mut egui::Ui, rect: Rect, pal: &Palette) {
        let painter = ui.painter().clone();
        let inner = section(&painter, rect, pal, Icon::Folder, "Files");
        let input = Rect::from_min_size(inner.min, Vec2::new(inner.width(), 46.0));
        let resp = super::field(ui, input, &mut self.save_folder, "Downloads", 16.0);
        if resp.changed() {
            let typed = self.save_folder.trim();
            self.settings.save_dir = (!typed.is_empty()).then(|| typed.to_string());
        }
        if resp.lost_focus() {
            self.persist();
        }
        let typed = self.save_folder.trim();
        let missing = !typed.is_empty() && !sending::transfer::clean_typed_path(typed).is_dir();
        let (hint, color) = if missing {
            ("That folder doesn't exist yet.", pal.danger)
        } else {
            (
                "Where accepted files land. Empty means Downloads.",
                pal.faint,
            )
        };
        painter.text(
            Pos2::new(inner.left(), input.bottom() + 10.0),
            Align2::LEFT_TOP,
            hint,
            theme::ui_font(14.0),
            color,
        );
    }

    /// The Advanced header. True when it was clicked.
    fn drawer(&self, ui: &mut egui::Ui, rect: Rect, open: f32, pal: &Palette) -> bool {
        let id = Id::new("advanced-drawer");
        let resp = ui
            .interact(rect, id, Sense::click())
            .on_hover_cursor(egui::CursorIcon::PointingHand);
        let hot = ui.ctx().animate_bool_with_time(
            id.with("hot"),
            resp.hovered(),
            if self.reduced { 0.0 } else { 0.12 },
        );
        let painter = ui.painter();
        look::surface(painter, rect, pal, 20.0, hot * 0.5);
        let icon = Rect::from_center_size(
            Pos2::new(rect.left() + SECTION_PAD + 10.0, rect.center().y),
            Vec2::splat(20.0),
        );
        look::paint_icon(painter, icon, Icon::Gear, pal.gold);
        painter.text(
            Pos2::new(icon.right() + 12.0, rect.center().y + 1.0),
            Align2::LEFT_CENTER,
            "Advanced",
            theme::display(19.0),
            pal.text,
        );
        let tw = look::measure(painter, "Advanced", theme::display(19.0)).x;
        if rect.width() > 560.0 {
            painter.text(
                Pos2::new(icon.right() + 28.0 + tw, rect.center().y + 1.0),
                Align2::LEFT_CENTER,
                "Relay, audio cleanup, and the fine print",
                theme::ui_font(14.5),
                pal.faint,
            );
        }
        let chev = Rect::from_center_size(
            Pos2::new(rect.right() - SECTION_PAD - 10.0, rect.center().y),
            Vec2::splat(20.0),
        );
        let angle = std::f32::consts::FRAC_PI_2 * open;
        paint_turned_chevron(painter, chev, angle, theme::mix(pal.muted, pal.gold, hot));
        resp.clicked()
    }

    fn cleanup_section(&mut self, ui: &mut egui::Ui, rect: Rect, pal: &Palette) {
        let painter = ui.painter().clone();
        let inner = section(&painter, rect, pal, Icon::Headphones, "Audio cleanup");
        let rows: [(&str, &str, u8); 3] = [
            ("Echo cancel", "Keeps your speakers out of your mic.", 0),
            ("Noise suppression", "Softens fans, keys, and hum.", 1),
            ("Auto gain", "Lifts a quiet microphone.", 2),
        ];
        let mut changed = false;
        for (i, (name, detail, which)) in rows.into_iter().enumerate() {
            let row = Rect::from_min_size(
                Pos2::new(inner.left(), inner.top() + i as f32 * 60.0),
                Vec2::new(inner.width(), 56.0),
            );
            let value = match which {
                0 => &mut self.settings.echo_cancel,
                1 => &mut self.settings.denoise,
                _ => &mut self.settings.agc,
            };
            changed |=
                look::switch(ui, pal, row, Id::new(("cleanup", i)), value, name, detail).changed();
        }
        if changed {
            self.persist();
        }
    }

    fn relay_section(&mut self, ui: &mut egui::Ui, rect: Rect, pal: &Palette) {
        let painter = ui.painter().clone();
        let inner = section(&painter, rect, pal, Icon::Shield, "Relay and keys");
        let save_w = 92.0;
        let input = Rect::from_min_size(inner.min, Vec2::new(inner.width() - save_w - 10.0, 46.0));
        let resp = super::field(ui, input, &mut self.relay, "relay.example.com", 16.0);
        let enter = resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
        let save = Rect::from_min_size(
            Pos2::new(input.right() + 10.0, input.top() + 2.0),
            Vec2::new(save_w, 42.0),
        );
        if look::button_at(
            ui,
            pal,
            save,
            Id::new("relay-save"),
            "Save",
            None,
            Tone::Secondary,
        )
        .clicked()
            || enter
        {
            match self.commit_relay() {
                Ok(true) => self.say("Relay saved. New invites will carry it.", false),
                Ok(false) => self.say("Relay off. Calls go straight between computers.", false),
                Err(e) => self.say(e, true),
            }
        }
        look::para(
            &painter,
            Pos2::new(inner.left(), input.bottom() + 10.0),
            inner.width(),
            "For friends behind strict networks. It carries sealed packets and can't read them.",
            theme::ui_font(14.0),
            pal.faint,
        );
        let mut y = input.bottom() + 54.0;
        let row = Rect::from_min_size(Pos2::new(inner.left(), y), Vec2::new(inner.width(), 56.0));
        let detail = if hotkey::available() {
            "Push to talk works while another app is in front."
        } else {
            "Not available on this system yet."
        };
        if look::switch(
            ui,
            pal,
            row,
            Id::new("global-ptt"),
            &mut self.settings.global_ptt,
            "Talk from any app",
            detail,
        )
        .changed()
        {
            self.persist();
        }
        y += 60.0;
        let key = GlobalKey::parse(&self.settings.global_key);
        let current = KEYS.iter().position(|k| *k == key).unwrap_or(0);
        let labels: Vec<&str> = KEYS.iter().map(|k| k.label()).collect();
        let seg = Rect::from_min_size(Pos2::new(inner.left(), y), Vec2::new(inner.width(), 40.0));
        let dim = !self.settings.global_ptt;
        let picked = ui
            .scope(|ui| {
                if dim {
                    ui.multiply_opacity(0.45);
                }
                look::segmented(ui, pal, seg, Id::new("global-key"), &labels, current)
            })
            .inner;
        if let Some(i) = picked {
            self.settings.global_key = KEYS[i].as_str().to_string();
            self.persist();
        }
    }

    fn fine_print(&self, ui: &mut egui::Ui, rect: Rect, pal: &Palette) {
        let painter = ui.painter().clone();
        let inner = section(&painter, rect, pal, Icon::Lock, "The fine print");
        let id = if self.demo {
            "4f8a21c0 9be3d5a1 c27f0e44 18ad6b93".to_string()
        } else {
            self.me
                .as_ref()
                .map(|m| m.public.to_string())
                .unwrap_or_default()
        };
        let folder = if self.demo {
            "~/.config/sending".to_string()
        } else {
            self.home
                .as_ref()
                .map(|h| h.dir.display().to_string())
                .unwrap_or_default()
        };
        let rows = [
            ("Your ID", id),
            (
                "Version",
                format!(
                    "Sending {}, protocol {PROTOCOL_VERSION}",
                    env!("CARGO_PKG_VERSION")
                ),
            ),
            ("Keys and settings", folder),
        ];
        for (i, (k, v)) in rows.iter().enumerate() {
            let y = inner.top() + i as f32 * 48.0;
            painter.text(
                Pos2::new(inner.left(), y),
                Align2::LEFT_TOP,
                *k,
                theme::strong(13.5),
                pal.faint,
            );
            let v = look::text(
                &painter,
                Pos2::new(inner.left(), y + 19.0),
                Align2::LEFT_TOP,
                v,
                theme::mono(14.5),
                pal.text,
            );
            if i == 0 && !self.demo {
                let r = Rect::from_min_size(
                    Pos2::new(v.right() + 8.0, v.center().y - 15.0),
                    Vec2::splat(30.0),
                );
                if look::icon_button(ui, pal, r, Id::new("copy-id"), Icon::Copy, "Copy").clicked() {
                    ui.ctx().copy_text(rows[0].1.clone());
                }
            }
        }
        painter.text(
            Pos2::new(inner.right(), inner.top()),
            Align2::RIGHT_TOP,
            "Safety numbers live in the lock during a call.",
            theme::ui_font(13.5),
            pal.faint,
        );
    }

    /// Save the relay box. True when a relay is on.
    fn commit_relay(&mut self) -> Result<bool, String> {
        if self.demo {
            return Ok(!self.relay.trim().is_empty());
        }
        let Some(home) = self.home.as_ref() else {
            return Err("No config folder yet.".into());
        };
        match state::normalize_relay(&self.relay) {
            RelayEdit::Off => {
                home.set_default_relay(None).map_err(|e| e.to_string())?;
                self.relay.clear();
                Ok(false)
            }
            RelayEdit::Invalid(msg) => Err(msg.into()),
            RelayEdit::Host(host) => {
                table::resolve(&host, 7601).map_err(|e| format!("Can't find relay {host}: {e}"))?;
                home.set_default_relay(Some(&host))
                    .map_err(|e| e.to_string())?;
                self.relay = host;
                Ok(true)
            }
        }
    }
}

fn device_combo(
    ui: &mut egui::Ui,
    rect: Rect,
    id: &str,
    current: &Option<String>,
    choices: &[String],
) -> Option<Option<String>> {
    let shown = current.as_deref().unwrap_or("System default").to_string();
    let mut picked = None;
    ui.scope_builder(egui::UiBuilder::new().max_rect(rect), |ui| {
        ui.spacing_mut().interact_size.y = rect.height();
        ui.spacing_mut().button_padding = egui::vec2(14.0, 12.0);
        egui::ComboBox::from_id_salt(id)
            .selected_text(egui::RichText::new(shown).font(theme::strong(15.5)))
            .width(rect.width())
            .height(300.0)
            .truncate()
            .show_ui(ui, |ui| {
                let font = theme::strong(15.0);
                if ui
                    .selectable_label(
                        current.is_none(),
                        egui::RichText::new("System default").font(font.clone()),
                    )
                    .clicked()
                {
                    picked = Some(None);
                }
                for name in choices {
                    let on = current.as_deref() == Some(name.as_str());
                    if ui
                        .selectable_label(on, egui::RichText::new(name).font(font.clone()))
                        .clicked()
                    {
                        picked = Some(Some(name.clone()));
                    }
                }
                if choices.is_empty() {
                    ui.label("No other devices found");
                }
            });
    });
    picked
}

fn paint_turned_chevron(painter: &Painter, rect: Rect, angle: f32, color: egui::Color32) {
    let c = rect.center();
    let s = rect.width() / 24.0;
    let (sin, cos) = angle.sin_cos();
    let turn = |x: f32, y: f32| c + Vec2::new(x * cos - y * sin, x * sin + y * cos) * s;
    painter.line(
        vec![turn(-3.0, -6.0), turn(3.0, 0.0), turn(-3.0, 6.0)],
        look::pen(2.2 * s, color),
    );
}
