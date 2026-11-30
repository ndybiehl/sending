//! The desktop window. Call state lives in [`crate::session`]; this file only
//! draws it and turns clicks into commands.

use crate::session::{Job, JobIntent, Session, Snapshot};
use crate::state::{self, GuiSettings, Planned, RelayEdit, ThemeChoice};
use sending::config::{write_private, Home};
use sending::hero::{Dice, Hero, OsDice};
use sending::table::{self, CallSettings};
use sending::{audio, portmap};
use sending_proto::identity::{Identity, Invite};
use sending_proto::{DEFAULT_PORT, PROTOCOL_VERSION};
use std::net::SocketAddrV4;
use std::sync::Arc;
use std::time::Duration;

use egui::{Color32, CornerRadius, RichText, Vec2};

const HINT: &str = "A party name, or a join line a friend sent you";

pub fn run() -> eframe::Result {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([980.0, 740.0])
            .with_min_inner_size([720.0, 560.0])
            .with_title("Sending"),
        persist_window: false,
        ..Default::default()
    };
    eframe::run_native(
        "Sending",
        options,
        Box::new(|cc| Ok(Box::new(App::new(cc)))),
    )
}

struct App {
    session: Session,
    home: Option<Home>,
    me: Option<Arc<Identity>>,
    created: bool,
    sealed: bool,
    passphrase: String,
    settings: GuiSettings,
    os_dark: bool,
    peer: String,
    relay: String,
    inputs: Vec<String>,
    outputs: Vec<String>,
    devices_loaded: bool,
    invite_line: String,
    banner: String,
    styled: bool,
    hold_talk: bool,
    talking: bool,
    arm_repaint: bool,
}

impl App {
    fn new(cc: &eframe::CreationContext<'_>) -> Self {
        install_style(&cc.egui_ctx);
        let os_dark = state::os_prefers_dark();
        let mut app = App {
            session: Session::spawn(),
            home: None,
            me: None,
            created: false,
            sealed: false,
            passphrase: String::new(),
            settings: GuiSettings::default(),
            os_dark,
            peer: String::new(),
            relay: String::new(),
            inputs: Vec::new(),
            outputs: Vec::new(),
            devices_loaded: false,
            invite_line: String::new(),
            banner: String::new(),
            styled: true,
            hold_talk: false,
            talking: false,
            arm_repaint: false,
        };
        match Home::new(None) {
            Ok(home) => {
                app.sealed = home.identity_is_sealed().unwrap_or(false);
                app.home = Some(home);
                if !app.sealed {
                    app.unlock();
                }
            }
            Err(e) => app.banner = e.to_string(),
        }
        app
    }

    fn unlock(&mut self) {
        let Some(home) = &self.home else {
            return;
        };
        let pass = zeroize::Zeroizing::new(std::mem::take(&mut self.passphrase));
        let mut spent = false;
        let result = if self.sealed {
            home.identity_with(&mut |_| {
                if spent {
                    anyhow::bail!("wrong passphrase");
                }
                spent = true;
                Ok(pass.clone())
            })
        } else {
            home.identity()
        };
        match result {
            Ok((id, created)) => {
                self.me = Some(Arc::new(id));
                self.created = created;
                self.sealed = false;
                self.load_saved();
                self.banner.clear();
            }
            Err(e) => self.banner = e.to_string(),
        }
    }

    fn load_saved(&mut self) {
        let Some(home) = &self.home else {
            return;
        };
        let path = home.dir.join("gui.txt");
        if let Ok(text) = std::fs::read_to_string(path) {
            self.settings = GuiSettings::parse(&text);
        }
        if let Ok(Some(relay)) = home.default_relay() {
            self.relay = relay;
        }
    }

    fn persist(&self) {
        let Some(home) = &self.home else {
            return;
        };
        let _ = write_private(&home.dir.join("gui.txt"), &self.settings.to_file());
    }

    fn commit_relay(&mut self) -> Result<(), String> {
        let edit = state::normalize_relay(&self.relay);
        let saved = {
            let Some(home) = self.home.as_ref() else {
                return Err("No config folder.".into());
            };
            match &edit {
                RelayEdit::Off => home.set_default_relay(None).map(|()| None),
                RelayEdit::Invalid(msg) => return Err((*msg).into()),
                RelayEdit::Host(host) => {
                    table::resolve(host, 7601)
                        .map_err(|e| format!("Can't find relay {host}: {e}"))?;
                    home.set_default_relay(Some(host))
                        .map(|()| Some(host.clone()))
                }
            }
        };
        match saved {
            Ok(None) => {
                self.relay.clear();
                Ok(())
            }
            Ok(Some(host)) => {
                self.relay = host;
                Ok(())
            }
            Err(e) => Err(e.to_string()),
        }
    }

    fn call_settings(&self) -> CallSettings {
        let mut settings = CallSettings::default();
        settings.ptt = self.settings.ptt;
        settings.input.clone_from(&self.settings.input);
        settings.output.clone_from(&self.settings.output);
        settings.denoise = self.settings.denoise;
        settings.echo_cancel = self.settings.echo_cancel;
        settings.start_muted = true;
        settings.start_deafened = false;
        settings.share_card = true;
        settings.open_router_port = true;
        settings.relay = self
            .home
            .as_ref()
            .and_then(|h| h.default_relay().ok().flatten());
        settings
    }

    fn launch(&mut self, intent: JobIntent) {
        let settings = self.call_settings();
        let prepared = self.home.as_ref().map(|home| {
            let (card, hero_name, have_hero, roll) = character(home);
            (home.dir.clone(), card, hero_name, have_hero, roll)
        });
        let Some((home_dir, card, hero_name, have_hero, roll)) = prepared else {
            return;
        };
        let Some(me) = self.me.clone() else {
            return;
        };
        self.session.begin(Job {
            home_dir,
            me,
            intent,
            settings,
            card,
            hero_name,
            have_hero,
            roll,
        });
        self.banner.clear();
        self.arm_repaint = true;
    }

    fn go(&mut self, call: bool) {
        if let Err(e) = self.commit_relay() {
            self.banner = e;
            return;
        }
        self.persist();
        match state::plan(&self.peer, call) {
            Err(e) => self.banner = e.into(),
            Ok(Planned::Call(who)) => self.launch(JobIntent::Call { who }),
            Ok(Planned::WaitAll) => self.launch(JobIntent::Wait { only: None }),
            Ok(Planned::WaitFor(name)) => self.launch(JobIntent::Wait { only: Some(name) }),
        }
    }

    fn create_invite(&mut self) {
        if let Err(e) = self.commit_relay() {
            self.banner = e;
            return;
        }
        let built = {
            let (Some(home), Some(me)) = (&self.home, &self.me) else {
                return;
            };
            let public = portmap::public_ip().map(|ip| SocketAddrV4::new(ip, DEFAULT_PORT));
            let addrs = table::invite_addresses(home, DEFAULT_PORT, public);
            let addr = if addrs.is_empty() {
                None
            } else {
                Some(addrs.join(","))
            };
            let empty = addrs.is_empty();
            match home.new_join_token(&me.public) {
                Ok(token) => {
                    let invite = Invite {
                        id: me.public,
                        addr,
                        token: Some(token),
                    };
                    Ok((format!("sending join '{}'", invite.encode()), empty))
                }
                Err(e) => Err(e.to_string()),
            }
        };
        match built {
            Ok((line, empty)) => {
                self.invite_line = line;
                self.banner = if empty {
                    "No network address yet. Set a relay, or try again on a network.".into()
                } else {
                    "Join line ready. It works once, and expires in 7 days.".into()
                };
            }
            Err(e) => self.banner = e,
        }
    }

    fn load_devices(&mut self) {
        if self.devices_loaded {
            return;
        }
        self.devices_loaded = true;
        match audio::list_devices() {
            Ok((inputs, outputs)) => {
                self.inputs = inputs;
                self.outputs = outputs;
            }
            Err(e) => self.banner = format!("Couldn't list audio devices: {e}"),
        }
    }

    fn sync_talk(&mut self, ctx: &egui::Context, snap: &Snapshot) {
        let space = snap.screen == crate::state::Screen::Live
            && snap.ptt
            && !ctx.wants_keyboard_input()
            && ctx.input(|i| i.key_down(egui::Key::Space));
        let on = snap.screen == crate::state::Screen::Live && snap.ptt && (self.hold_talk || space);
        if on != self.talking {
            self.talking = on;
            self.session.set_talk(on);
        }
    }
}

impl eframe::App for App {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        if !self.styled {
            install_style(ctx);
            self.styled = true;
        }
        let dark = match self.settings.theme {
            Some(ThemeChoice::Dark) => true,
            Some(ThemeChoice::Light) => false,
            None => self.os_dark,
        };
        ctx.set_visuals(visuals(dark));
        let snap = self.session.snapshot();
        if snap.screen != crate::state::Screen::Lobby || self.arm_repaint {
            ctx.request_repaint_after(Duration::from_millis(33));
        }
        if snap.screen != crate::state::Screen::Lobby {
            self.arm_repaint = false;
        }
        self.hold_talk = false;
        egui::CentralPanel::default().show(ctx, |ui| {
            egui::ScrollArea::vertical()
                .auto_shrink([false, false])
                .show(ui, |ui| match snap.screen {
                    crate::state::Screen::Lobby => self.lobby(ui),
                    crate::state::Screen::Waiting => self.waiting(ui, &snap),
                    crate::state::Screen::Live => self.live(ui, &snap, dark),
                    crate::state::Screen::Ended => self.ended(ui, &snap),
                });
        });
        self.sync_talk(ctx, &snap);
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        self.session.shutdown();
    }
}

impl App {
    fn lobby(&mut self, ui: &mut egui::Ui) {
        self.load_devices();
        self.banner_line(ui);
        ui.label(RichText::new("Sending").size(30.0).strong());
        if self.me.is_none() {
            if self.sealed {
                self.locked(ui);
            }
            self.footer(ui);
            return;
        }
        if self.created {
            ui.label("New identity on this computer. The terminal app uses the same one.");
        }
        if let Some(me) = &self.me {
            ui.label(format!("You: {}", me.public.short()));
        }
        ui.add_space(6.0);
        self.peer_row(ui);
        self.relay_row(ui);
        self.device_rows(ui);
        self.toggles(ui);
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            if wide_button(ui, "Wait").clicked() {
                self.go(false);
            }
            if wide_button(ui, "Call").clicked() {
                self.go(true);
            }
            if wide_button(ui, "Create invite").clicked() {
                self.create_invite();
            }
        });
        if !self.invite_line.is_empty() {
            self.invite_box(ui);
        }
        self.footer(ui);
    }

    fn locked(&mut self, ui: &mut egui::Ui) {
        ui.label("This identity is sealed. The passphrase is not saved.");
        let resp = ui.add(
            egui::TextEdit::singleline(&mut self.passphrase)
                .password(true)
                .hint_text("Passphrase")
                .desired_width(f32::INFINITY),
        );
        let enter = resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
        if wide_button(ui, "Unlock").clicked() || enter {
            self.unlock();
        }
    }

    fn peer_row(&mut self, ui: &mut egui::Ui) {
        ui.label("Who");
        ui.add(
            egui::TextEdit::singleline(&mut self.peer)
                .hint_text(HINT)
                .desired_width(f32::INFINITY),
        );
        let names: Vec<String> = self
            .home
            .as_ref()
            .and_then(|h| h.contacts().ok())
            .unwrap_or_default()
            .into_iter()
            .map(|c| c.name)
            .collect();
        if !names.is_empty() {
            ui.horizontal_wrapped(|ui| {
                ui.label("Party");
                for name in &names {
                    if ui.selectable_label(&self.peer == name, name).clicked() {
                        self.peer.clone_from(name);
                    }
                }
            });
        }
    }

    fn relay_row(&mut self, ui: &mut egui::Ui) {
        ui.label("Relay (blank is off)");
        let resp = ui.add(
            egui::TextEdit::singleline(&mut self.relay)
                .hint_text("relay.example.com:7601")
                .desired_width(f32::INFINITY),
        );
        if resp.lost_focus() {
            if let Err(e) = self.commit_relay() {
                self.banner = e;
            }
        }
    }

    fn device_rows(&mut self, ui: &mut egui::Ui) {
        let inputs = self.inputs.clone();
        let outputs = self.outputs.clone();
        ui.horizontal_wrapped(|ui| {
            if let Some(pick) = device_menu(ui, "Mic", &self.settings.input, &inputs) {
                self.settings.input = pick;
                self.persist();
            }
            if let Some(pick) = device_menu(ui, "Speaker", &self.settings.output, &outputs) {
                self.settings.output = pick;
                self.persist();
            }
            if ui.button("Refresh devices").clicked() {
                self.devices_loaded = false;
                self.load_devices();
            }
        });
    }

    fn toggles(&mut self, ui: &mut egui::Ui) {
        ui.horizontal_wrapped(|ui| {
            if ui
                .checkbox(&mut self.settings.ptt, "Hold to talk")
                .changed()
            {
                self.persist();
            }
            if ui
                .checkbox(&mut self.settings.denoise, "Reduce noise")
                .changed()
            {
                self.persist();
            }
            if ui
                .checkbox(&mut self.settings.echo_cancel, "Echo cancel")
                .changed()
            {
                self.persist();
            }
        });
        let system = self.settings.theme.is_none();
        let light = self.settings.theme == Some(ThemeChoice::Light);
        let dark = self.settings.theme == Some(ThemeChoice::Dark);
        ui.horizontal(|ui| {
            ui.label("Theme");
            if ui.selectable_label(system, "System").clicked() {
                self.settings.theme = None;
                self.persist();
            }
            if ui.selectable_label(light, "Light").clicked() {
                self.settings.theme = Some(ThemeChoice::Light);
                self.persist();
            }
            if ui.selectable_label(dark, "Dark").clicked() {
                self.settings.theme = Some(ThemeChoice::Dark);
                self.persist();
            }
        });
        if !self.settings.ptt {
            ui.label("Voice activated. The mic starts off until you unmute.");
        }
    }

    fn invite_box(&mut self, ui: &mut egui::Ui) {
        ui.add_space(8.0);
        ui.label("Join line (works once, for 7 days)");
        let mut shown = self.invite_line.clone();
        ui.add(
            egui::TextEdit::multiline(&mut shown)
                .font(egui::TextStyle::Monospace)
                .desired_rows(3)
                .desired_width(f32::INFINITY),
        );
        if ui.button("Copy").clicked() {
            copy_text(ui, &self.invite_line);
            self.banner = "Copied the join line.".into();
        }
    }

    fn waiting(&mut self, ui: &mut egui::Ui, snap: &Snapshot) {
        self.banner_line(ui);
        ui.add_space(24.0);
        ui.label(RichText::new(&snap.headline).size(48.0).strong());
        if !snap.detail.is_empty() {
            ui.label(RichText::new(&snap.detail).size(20.0));
        }
        ui.label(state::clock(snap.elapsed));
        if !snap.note.is_empty() {
            ui.label(&snap.note);
        }
        ui.add_space(16.0);
        if wide_button(ui, "Cancel").clicked() {
            self.session.cancel();
        }
        self.footer(ui);
    }

    fn live(&mut self, ui: &mut egui::Ui, snap: &Snapshot, dark: bool) {
        self.banner_line(ui);
        let color = headline_color(&snap.headline, dark);
        ui.label(
            RichText::new(&snap.headline)
                .size(56.0)
                .strong()
                .color(color),
        );
        if !snap.detail.is_empty() {
            ui.label(RichText::new(&snap.detail).size(20.0));
        }
        ui.add_space(10.0);
        meter(ui, mic_caption(snap), snap.mic, color);
        meter(ui, sound_caption(snap), snap.speaker, speaker_color(dark));
        if snap.show_people {
            ui.add_space(6.0);
            for person in &snap.people {
                let caption = if person.me {
                    format!("You  {}", mic_caption(snap))
                } else {
                    person.name.clone()
                };
                meter(ui, &caption, person.level, color);
            }
        }
        ui.add_space(12.0);
        ui.horizontal_wrapped(|ui| {
            let mute = if snap.muted { "Unmute" } else { "Mute" };
            if wide_button(ui, mute).clicked() {
                self.session.set_mute(!snap.muted);
            }
            let sound = if snap.deafened {
                "Sound on"
            } else {
                "Sound off"
            };
            if wide_button(ui, sound).clicked() {
                self.session.set_deafen(!snap.deafened);
            }
            if snap.ptt && talk_button(ui) {
                self.hold_talk = true;
            }
            if wide_button(ui, "Leave").clicked() {
                self.session.leave();
            }
        });
        if snap.ptt {
            ui.label("Hold the button, or hold Space, to talk.");
        }
        if !snap.note.is_empty() {
            ui.add_space(8.0);
            ui.label(&snap.note);
        }
        if !snap.safety.is_empty() {
            ui.add_space(8.0);
            ui.label("Safety number");
            ui.label(RichText::new(&snap.safety).monospace().size(15.0));
        }
        self.footer(ui);
    }

    fn ended(&mut self, ui: &mut egui::Ui, snap: &Snapshot) {
        self.banner_line(ui);
        ui.add_space(24.0);
        ui.label(
            RichText::new(&snap.headline)
                .size(48.0)
                .strong()
                .color(Color32::from_rgb(163, 59, 43)),
        );
        if !snap.detail.is_empty() {
            ui.label(RichText::new(&snap.detail).size(20.0));
        }
        ui.add_space(16.0);
        if wide_button(ui, "Back").clicked() {
            self.session.back_to_lobby();
        }
        self.footer(ui);
    }

    fn banner_line(&self, ui: &mut egui::Ui) {
        if !self.banner.is_empty() {
            ui.colored_label(Color32::from_rgb(163, 59, 43), &self.banner);
            ui.add_space(6.0);
        }
    }

    fn footer(&self, ui: &mut egui::Ui) {
        ui.add_space(18.0);
        ui.label(
            RichText::new(format!(
                "Sending {} · protocol {PROTOCOL_VERSION}",
                env!("CARGO_PKG_VERSION")
            ))
            .size(14.0)
            .weak(),
        );
    }
}

fn character(home: &Home) -> (String, String, bool, u32) {
    let Ok(Some(hero)) = Hero::load(&home.sheet_path()) else {
        return (String::new(), String::new(), false, 0);
    };
    if !hero.is_complete() {
        return (String::new(), hero.name, false, 0);
    }
    let roll = OsDice.roll(20);
    let card = hero.card(roll);
    let name = hero.name;
    (card, name, true, roll)
}

/// `Some(choice)` when the user picked one. `None` inside means the system default.
fn device_menu(
    ui: &mut egui::Ui,
    label: &str,
    current: &Option<String>,
    choices: &[String],
) -> Option<Option<String>> {
    let shown = current.as_deref().unwrap_or("System default");
    let mut picked = None;
    ui.menu_button(format!("{label}: {shown}"), |ui| {
        if ui.button("System default").clicked() {
            picked = Some(None);
            ui.close();
        }
        for name in choices {
            if ui.button(name).clicked() {
                picked = Some(Some(name.clone()));
                ui.close();
            }
        }
        if choices.is_empty() {
            ui.label("No devices yet");
        }
    });
    picked
}

fn copy_text(ui: &mut egui::Ui, text: &str) {
    let text = text.to_string();
    ui.ctx()
        .output_mut(|o| o.commands.push(egui::OutputCommand::CopyText(text)));
}

fn wide_button(ui: &mut egui::Ui, text: &str) -> egui::Response {
    ui.add(egui::Button::new(text).min_size(Vec2::new(150.0, 44.0)))
}

fn talk_button(ui: &mut egui::Ui) -> bool {
    ui.add(
        egui::Button::new("Hold to talk")
            .min_size(Vec2::new(180.0, 48.0))
            .sense(egui::Sense::click_and_drag()),
    )
    .is_pointer_button_down_on()
}

fn meter(ui: &mut egui::Ui, caption: &str, level: f32, color: Color32) {
    ui.label(caption);
    let width = ui.available_width().max(40.0);
    let (rect, _) = ui.allocate_exact_size(Vec2::new(width, 18.0), egui::Sense::hover());
    let track = ui.visuals().extreme_bg_color;
    let painter = ui.painter();
    painter.rect_filled(rect, CornerRadius::same(4), track);
    let mut fill = rect;
    fill.set_width((rect.width() * level.clamp(0.0, 1.0)).max(0.0));
    if fill.width() > 0.5 {
        painter.rect_filled(fill, CornerRadius::same(4), color);
    }
    ui.add_space(4.0);
}

fn mic_caption(snap: &Snapshot) -> &'static str {
    if snap.muted {
        "MIC OFF"
    } else if snap.headline == "SPEAKING" {
        "MIC LIVE"
    } else if snap.headline == "READY" {
        "MIC READY"
    } else {
        "MIC OPEN"
    }
}

fn sound_caption(snap: &Snapshot) -> &'static str {
    if snap.deafened {
        "SOUND OFF"
    } else {
        "SOUND ON"
    }
}

fn headline_color(word: &str, dark: bool) -> Color32 {
    match word {
        "SPEAKING" | "LIVE" => {
            if dark {
                Color32::from_rgb(125, 196, 150)
            } else {
                Color32::from_rgb(36, 110, 68)
            }
        }
        "READY" | "ATTUNING" | "CALLING" | "RECONNECTING" => {
            if dark {
                Color32::from_rgb(224, 163, 106)
            } else {
                Color32::from_rgb(150, 90, 32)
            }
        }
        "MIC OFF" | "SILENT" | "SOUND OFF" => Color32::from_rgb(196, 84, 64),
        _ => {
            if dark {
                Color32::from_rgb(243, 234, 219)
            } else {
                Color32::from_rgb(44, 36, 22)
            }
        }
    }
}

fn speaker_color(dark: bool) -> Color32 {
    if dark {
        Color32::from_rgb(224, 163, 106)
    } else {
        Color32::from_rgb(150, 90, 32)
    }
}

fn install_style(ctx: &egui::Context) {
    let mut style = (*ctx.style()).clone();
    style
        .text_styles
        .insert(egui::TextStyle::Heading, egui::FontId::proportional(30.0));
    style
        .text_styles
        .insert(egui::TextStyle::Body, egui::FontId::proportional(18.0));
    style
        .text_styles
        .insert(egui::TextStyle::Button, egui::FontId::proportional(18.0));
    style
        .text_styles
        .insert(egui::TextStyle::Small, egui::FontId::proportional(15.0));
    style
        .text_styles
        .insert(egui::TextStyle::Monospace, egui::FontId::monospace(16.0));
    style.spacing.button_padding = Vec2::new(14.0, 8.0);
    style.spacing.item_spacing = Vec2::new(10.0, 8.0);
    ctx.set_style(style);
}

fn visuals(dark: bool) -> egui::Visuals {
    let mut v = if dark {
        egui::Visuals::dark()
    } else {
        egui::Visuals::light()
    };
    if dark {
        v.panel_fill = Color32::from_rgb(28, 25, 21);
        v.window_fill = Color32::from_rgb(28, 25, 21);
        v.extreme_bg_color = Color32::from_rgb(20, 18, 16);
        v.faint_bg_color = Color32::from_rgb(42, 36, 30);
        v.override_text_color = Some(Color32::from_rgb(243, 234, 219));
        v.hyperlink_color = Color32::from_rgb(224, 163, 106);
        v.selection.bg_fill = Color32::from_rgb(138, 90, 50);
    } else {
        v.panel_fill = Color32::from_rgb(246, 241, 230);
        v.window_fill = Color32::from_rgb(246, 241, 230);
        v.extreme_bg_color = Color32::from_rgb(255, 251, 244);
        v.faint_bg_color = Color32::from_rgb(235, 227, 212);
        v.override_text_color = Some(Color32::from_rgb(44, 36, 22));
        v.hyperlink_color = Color32::from_rgb(139, 69, 19);
        v.selection.bg_fill = Color32::from_rgb(216, 196, 164);
    }
    let radius = CornerRadius::same(8);
    v.widgets.noninteractive.corner_radius = radius;
    v.widgets.inactive.corner_radius = radius;
    v.widgets.hovered.corner_radius = radius;
    v.widgets.active.corner_radius = radius;
    v.widgets.open.corner_radius = radius;
    v
}
