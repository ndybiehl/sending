//! The desktop window. Call state lives in [`crate::session`]; this file only
//! draws it and turns clicks into commands.

use crate::character::{self, Draft};
use crate::hotkey::{self, GlobalKey};
use crate::look::{self, Mark, Portrait};
use crate::session::{Job, JobIntent, Session, Snapshot};
use crate::state::{self, GuiSettings, Planned, RelayEdit};
use crate::theme::{self, Palette};
use sending::config::{write_private, Home};
use sending::cue::Cue;
use sending::hero::{self, Ancestry, Class, Dice, Hero, OsDice};
use sending::table::{self, CallSettings};
use sending::{audio, portmap};
use sending_proto::identity::{Identity, Invite};
use sending_proto::{DEFAULT_PORT, PROTOCOL_VERSION};
use std::net::SocketAddrV4;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use egui::{Color32, RichText, Vec2};

const HINT: &str = "A party name, or a join line a friend sent you";

pub fn run() -> eframe::Result {
    let shot = parse_shot_dir();
    let mut viewport = egui::ViewportBuilder::default()
        .with_inner_size(if shot.is_some() {
            [1280.0, 800.0]
        } else {
            [1180.0, 800.0]
        })
        .with_min_inner_size([880.0, 640.0])
        .with_title("Sending");
    if shot.is_some() {
        viewport = viewport.with_always_on_top();
    }
    let options = eframe::NativeOptions {
        viewport,
        persist_window: false,
        ..Default::default()
    };
    eframe::run_native(
        "Sending",
        options,
        Box::new(move |cc| Ok(Box::new(App::new(cc, shot.clone())))),
    )
}

fn parse_shot_dir() -> Option<PathBuf> {
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        if arg == "--shots" {
            let Some(dir) = args.next() else {
                eprintln!("Usage: sending-gui --shots DIR");
                std::process::exit(2);
            };
            return Some(PathBuf::from(dir));
        }
        if arg == "--help" || arg == "-h" {
            eprintln!(
                "Usage: sending-gui [--shots DIR]\n\n--shots writes one PNG per major screen and exits."
            );
            std::process::exit(0);
        }
    }
    None
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Desk {
    Tavern,
    Settings,
    Hero,
}

#[derive(Clone, Copy)]
struct DiceShow {
    sides: u32,
    face: u32,
    started: f64,
}

struct ShotRun {
    dir: PathBuf,
    index: usize,
    warm: u8,
    armed: bool,
    retries: u8,
    done: bool,
    frames: u16,
}

struct App {
    session: Session,
    home: Option<Home>,
    me: Option<Arc<Identity>>,
    created: bool,
    sealed: bool,
    passphrase: String,
    settings: GuiSettings,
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
    draft: Draft,
    desk: Desk,
    step: u8,
    step_at: f64,
    have_hero: bool,
    save_folder: String,
    global_down: bool,
    last_chime: u64,
    reduced: bool,
    dice: Option<DiceShow>,
    dice_open: bool,
    demo: bool,
    force: Option<Snapshot>,
    demo_names: Vec<String>,
    shot: Option<ShotRun>,
    staged: Option<usize>,
}

impl App {
    fn new(cc: &eframe::CreationContext<'_>, shot: Option<PathBuf>) -> Self {
        let reduced = theme::prefers_reduced_motion();
        theme::install(&cc.egui_ctx, reduced);
        let demo = shot.is_some();
        let mut app = App {
            session: Session::spawn(),
            home: None,
            me: None,
            created: false,
            sealed: false,
            passphrase: String::new(),
            settings: GuiSettings::default(),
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
            draft: Draft::fresh(),
            desk: Desk::Tavern,
            step: 0,
            step_at: -1.0,
            have_hero: false,
            save_folder: String::new(),
            global_down: false,
            last_chime: 0,
            reduced,
            dice: None,
            dice_open: false,
            demo,
            force: None,
            demo_names: Vec::new(),
            shot: shot.map(|dir| ShotRun {
                dir,
                index: 0,
                warm: 0,
                armed: false,
                retries: 0,
                done: false,
                frames: 0,
            }),
            staged: None,
        };
        if demo {
            app.demo_names = vec![
                "Mira's circle".into(),
                "The North Gate".into(),
                "Torin".into(),
            ];
            app.relay = "hearth.example.com:7601".into();
            app.inputs = vec!["Tavern microphone".into()];
            app.outputs = vec!["Hall speakers".into()];
            app.settings.input = Some("Tavern microphone".into());
            app.settings.output = Some("Hall speakers".into());
            app.devices_loaded = true;
            app.have_hero = true;
            app.draft.name = "Thalia".into();
            app.draft.class = Class::Wizard;
            app.draft.sigil = Class::Wizard.index() as u8;
            app.draft.ink = hero::class_ink(Class::Wizard);
        } else {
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
                self.refresh_hero();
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

    fn refresh_hero(&mut self) {
        let Some(home) = &self.home else {
            return;
        };
        let seat = character::seated(home);
        self.have_hero = seat.ready;
        self.desk = if seat.ready { Desk::Tavern } else { Desk::Hero };
        self.draft = match Hero::load(&home.sheet_path()) {
            Ok(Some(hero)) => Draft::from_hero(&hero),
            _ => Draft::fresh(),
        };
        if let Some(dir) = &self.settings.save_dir {
            self.save_folder.clone_from(dir);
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
        settings.agc = self.settings.agc;
        if let Some(dir) = &self.settings.save_dir {
            let path = sending::transfer::clean_typed_path(dir);
            if path.is_dir() {
                settings.save_dir = Some(path);
            }
        }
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
            let seat = character::seated(home);
            (home.dir.clone(), seat)
        });
        let Some((home_dir, seat)) = prepared else {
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
            card: seat.card,
            hero_name: seat.name,
            have_hero: seat.ready,
            roll: seat.roll,
            sigil: seat.sigil,
            ink: seat.ink,
            blurb: seat.blurb,
        });
        self.banner.clear();
        self.arm_repaint = true;
    }

    fn go(&mut self, call: bool) {
        if self.demo {
            return;
        }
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
        if self.demo {
            return;
        }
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
        if self.devices_loaded || self.demo {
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
        if self.demo {
            return;
        }
        let live = snap.screen == crate::state::Screen::Live && snap.ptt;
        let typing = ctx.wants_keyboard_input();
        self.global_down = false;
        if live && self.settings.global_ptt && !typing {
            self.global_down = hotkey::down(GlobalKey::parse(&self.settings.global_key));
        }
        let space = live && !typing && ctx.input(|i| i.key_down(egui::Key::Space));
        let on = live && (self.hold_talk || space || self.global_down);
        if on != self.talking {
            self.talking = on;
            self.session.set_talk(on);
        }
    }

    fn obsidian(&self) -> bool {
        theme::is_obsidian(self.settings.theme)
    }
}

impl eframe::App for App {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        if !self.styled {
            theme::install(ctx, self.reduced);
            self.styled = true;
        }
        self.stage_shot(ctx);
        let pal = theme::palette(self.obsidian());
        ctx.set_visuals(theme::visuals(&pal));
        let mut snap = self.session.snapshot();
        if let Some(forced) = &self.force {
            snap = forced.clone();
        }
        if !self.demo && snap.chime != self.last_chime {
            let up = snap.chime > self.last_chime;
            self.last_chime = snap.chime;
            if up && self.settings.cues {
                sending::cue::play(snap.chime_kind);
            }
        }
        let now = ctx.input(|i| i.time);
        if !self.demo {
            if let Some(roll) = self.dice {
                if now - roll.started > 2.8 {
                    self.dice = None;
                }
            }
        }
        let moving = snap.screen == state::Screen::Live
            || self.dice.is_some()
            || self.shot.is_some()
            || (self.desk == Desk::Hero && self.step_at >= 0.0 && now - self.step_at < 0.45);
        if moving || snap.screen != state::Screen::Lobby || self.arm_repaint {
            ctx.request_repaint_after(Duration::from_millis(16));
        }
        if snap.screen != state::Screen::Lobby {
            self.arm_repaint = false;
        }
        self.hold_talk = false;
        let frame = egui::Frame::new().inner_margin(22.0).fill(pal.bg);
        egui::CentralPanel::default().frame(frame).show(ctx, |ui| {
            look::backdrop(
                ui.painter(),
                ui.max_rect(),
                &pal,
                if moving && !self.reduced {
                    theme::pulse(now, false)
                } else {
                    0.0
                },
            );
            let screen = snap.screen;
            let unlocked = self.demo || self.me.is_some();
            match screen {
                state::Screen::Lobby if self.desk == Desk::Hero && unlocked => {
                    self.hero_page(ui, &pal)
                }
                state::Screen::Lobby if self.desk == Desk::Settings && unlocked => {
                    self.settings_page(ui, &pal)
                }
                state::Screen::Lobby => self.lobby(ui, &pal),
                state::Screen::Waiting => self.waiting(ui, &snap, &pal),
                state::Screen::Live => self.live(ui, &snap, &pal),
                state::Screen::Ended => self.ended(ui, &snap, &pal),
            }
            if let Some(roll) = self.dice {
                look::dice_overlay(
                    ui,
                    &pal,
                    roll.sides,
                    roll.face,
                    (now - roll.started) as f32,
                    self.reduced,
                );
            }
        });
        self.sync_talk(ctx, &snap);
        if snap.screen == state::Screen::Live && !ctx.wants_keyboard_input() && !self.demo {
            if ctx.input(|i| i.key_pressed(egui::Key::M)) {
                self.session.set_mute(!snap.muted);
            }
            if ctx.input(|i| i.key_pressed(egui::Key::O)) {
                self.session.set_deafen(!snap.deafened);
            }
        }
        self.capture(ctx);
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        self.session.shutdown();
    }
}

impl App {
    fn lobby(&mut self, ui: &mut egui::Ui, pal: &Palette) {
        self.load_devices();
        self.banner_line(ui, pal);
        self.masthead(ui, pal, "The circle is open");
        ui.add_space(6.0);
        look::heading(ui, "Enter the tavern", 42.0, pal.text);
        ui.label(
            RichText::new("Pull up a chair. Voice in this room is sealed end to end.")
                .color(pal.muted)
                .font(theme::ui_font(17.0)),
        );
        if let Some(line) = self.you_line() {
            ui.label(
                RichText::new(line)
                    .color(pal.gold)
                    .font(theme::ui_font(14.0)),
            );
        }
        if self.created {
            ui.label("New identity on this computer. The terminal app uses the same one.");
        }
        if self.me.is_none() && !self.demo {
            if self.sealed {
                self.locked(ui, pal);
            }
            self.footer(ui, pal);
            return;
        }
        ui.add_space(12.0);
        let wide = ui.available_width() >= 860.0;
        if wide {
            ui.horizontal_top(|ui| {
                let left = (ui.available_width() - 16.0) * 0.56;
                ui.vertical(|ui| {
                    ui.set_width(left);
                    self.circle_list(ui, pal);
                });
                ui.add_space(16.0);
                ui.vertical(|ui| {
                    self.join_column(ui, pal);
                });
            });
        } else {
            self.join_column(ui, pal);
            ui.add_space(8.0);
            self.circle_list(ui, pal);
        }
        self.footer(ui, pal);
    }

    fn you_line(&self) -> Option<String> {
        if self.demo {
            return Some("You: 4f8a · 21c0".into());
        }
        self.me
            .as_ref()
            .map(|me| format!("You: {}", me.public.short()))
    }

    fn circle_list(&mut self, ui: &mut egui::Ui, pal: &Palette) {
        ui.label(
            RichText::new("CIRCLES")
                .font(theme::display(14.0))
                .color(pal.gold),
        );
        let names = self.party_names();
        let open = self.peer.trim().is_empty();
        if look::banner(
            ui,
            pal,
            "Open hearth",
            "Wait for anyone who knows the way",
            open,
        )
        .clicked()
        {
            self.peer.clear();
        }
        if names.is_empty() {
            ui.label(
                RichText::new("No known circles yet. Paste a join line, or wait by the fire.")
                    .color(pal.muted),
            );
        }
        for name in &names {
            let selected = self.peer == *name;
            if look::banner(ui, pal, name, "A known circle", selected).clicked() {
                self.peer.clone_from(name);
            }
        }
        ui.add_space(8.0);
        let relay = if self.relay.trim().is_empty() {
            "No relay. Calls go direct.".to_string()
        } else {
            format!("Relay hearth · {}", self.relay.trim())
        };
        ui.label(
            RichText::new(relay)
                .color(pal.muted)
                .font(theme::ui_font(14.0)),
        );
    }

    fn party_names(&self) -> Vec<String> {
        if self.demo {
            return self.demo_names.clone();
        }
        self.home
            .as_ref()
            .and_then(|h| h.contacts().ok())
            .unwrap_or_default()
            .into_iter()
            .map(|c| c.name)
            .collect()
    }

    fn join_column(&mut self, ui: &mut egui::Ui, pal: &Palette) {
        ui.label(
            RichText::new("JOIN")
                .font(theme::display(14.0))
                .color(pal.gold),
        );
        let resp = ui.add(
            egui::TextEdit::singleline(&mut self.peer)
                .hint_text(HINT)
                .desired_width(f32::INFINITY),
        );
        let enter = resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
        ui.add_space(4.0);
        ui.label(RichText::new("Relay (blank is off)").color(pal.muted));
        let relay = ui.add(
            egui::TextEdit::singleline(&mut self.relay)
                .hint_text("relay.example.com:7601")
                .desired_width(f32::INFINITY),
        );
        if relay.lost_focus() && !self.demo {
            if let Err(e) = self.commit_relay() {
                self.banner = e;
            }
        }
        ui.add_space(8.0);
        ui.horizontal_wrapped(|ui| {
            if look::command(ui, pal, "Call", "Enter", true).clicked() || enter {
                self.go(true);
            }
            if look::command(ui, pal, "Wait", "Wait by the fire", false).clicked() {
                self.go(false);
            }
        });
        ui.horizontal_wrapped(|ui| {
            if look::command(ui, pal, "Create invite", "One use, seven days", false).clicked() {
                self.create_invite();
            }
            if look::command(
                ui,
                pal,
                "Character",
                "Name, ancestry, class, sigil, color",
                false,
            )
            .clicked()
            {
                self.open_character();
            }
            if look::command(ui, pal, "Settings", "Devices, ward theme, keys", false).clicked() {
                self.desk = Desk::Settings;
            }
        });
        ui.label(
            RichText::new("Enter calls the name in the box.")
                .color(pal.gold_dim)
                .font(theme::ui_font(13.0)),
        );
        if !self.invite_line.is_empty() {
            self.invite_box(ui, pal);
        }
    }

    fn locked(&mut self, ui: &mut egui::Ui, pal: &Palette) {
        ui.add_space(18.0);
        look::heading(ui, "The chest is sealed", 32.0, pal.text);
        ui.label("This identity is sealed. The passphrase is not saved.");
        let resp = ui.add(
            egui::TextEdit::singleline(&mut self.passphrase)
                .password(true)
                .hint_text("Passphrase")
                .desired_width(f32::INFINITY),
        );
        let enter = resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
        if look::command(ui, pal, "Unlock", "", true).clicked() || enter {
            self.unlock();
        }
    }

    fn invite_box(&mut self, ui: &mut egui::Ui, pal: &Palette) {
        ui.add_space(8.0);
        ui.label(
            RichText::new("Join line (works once, for 7 days)")
                .color(pal.gold)
                .font(theme::display(16.0)),
        );
        let mut shown = self.invite_line.clone();
        ui.add(
            egui::TextEdit::multiline(&mut shown)
                .font(egui::TextStyle::Monospace)
                .desired_rows(3)
                .desired_width(f32::INFINITY),
        );
        if look::command(ui, pal, "Copy", "Copy the join line", false).clicked() {
            copy_text(ui, &self.invite_line);
            self.banner = "Copied the join line.".into();
        }
    }

    fn settings_page(&mut self, ui: &mut egui::Ui, pal: &Palette) {
        self.load_devices();
        self.banner_line(ui, pal);
        self.masthead(ui, pal, "The back room");
        ui.add_space(4.0);
        look::heading(ui, "Settings", 36.0, pal.text);
        let room = (ui.available_height() - 88.0).clamp(220.0, 480.0);
        let (scroll_rect, _) =
            ui.allocate_exact_size(Vec2::new(ui.available_width(), room), egui::Sense::hover());
        ui.scope_builder(egui::UiBuilder::new().max_rect(scroll_rect), |ui| {
            egui::ScrollArea::vertical()
                .id_salt("settings")
                .auto_shrink([false, false])
                .show(ui, |ui| {
                ui.label(
                    RichText::new("THEME")
                        .font(theme::display(14.0))
                        .color(pal.gold),
                );
                let obsidian = self.obsidian();
                if look::banner(
                    ui,
                    pal,
                    "Obsidian",
                    "Charcoal, gold, and ember. The default war-room.",
                    obsidian,
                )
                .clicked()
                    && !obsidian
                {
                    self.settings.theme = Some(state::ThemeChoice::Dark);
                    self.persist();
                }
                if look::banner(
                    ui,
                    pal,
                    "Parchment",
                    "A lighter page, if you want it. Not the default.",
                    !obsidian,
                )
                .clicked()
                    && obsidian
                {
                    self.settings.theme = Some(state::ThemeChoice::Light);
                    self.persist();
                }
                ui.add_space(8.0);
                self.device_rows(ui);
                ui.add_space(8.0);
                ui.label(
                    RichText::new("RUNES")
                        .font(theme::display(14.0))
                        .color(pal.gold),
                );
                ui.label(
                    RichText::new("These are on unless you douse them. A lit rune is the feature, not a warning.")
                        .color(pal.muted),
                );
                self.rune_row(ui, pal, false);
                ui.add_space(6.0);
                if toggle_line(ui, pal, &mut self.settings.cues, "Sound cues").changed() {
                    self.persist();
                }
                let was = self.settings.global_ptt;
                if toggle_line(ui, pal, &mut self.settings.global_ptt, "Global push-to-talk").changed()
                {
                    if self.settings.global_ptt && !was && !hotkey::available() {
                        self.banner =
                            "This session can't see a global key. Hold Space in the window.".into();
                    }
                    self.persist();
                }
                ui.label(
                    RichText::new(
                        "Off until you turn it on. It reads whether the key is held, even when another app is in front, and it does not take the key. It does not ask macOS for Accessibility or Input Monitoring. If the system hides that read, hold Space in this window. On Linux it needs X11 or XWayland.",
                    )
                    .color(pal.muted)
                    .font(theme::ui_font(14.0)),
                );
                ui.horizontal_wrapped(|ui| {
                    ui.label("Global key");
                    for key in [GlobalKey::Alt, GlobalKey::Ctrl, GlobalKey::Space, GlobalKey::F13] {
                        let on = GlobalKey::parse(&self.settings.global_key) == key;
                        if ui.selectable_label(on, key.label()).clicked() {
                            self.settings.global_key = key.as_str().into();
                            self.persist();
                        }
                    }
                });
                ui.label("Save folder for incoming files (blank uses Downloads)");
                let resp = ui.add(
                    egui::TextEdit::singleline(&mut self.save_folder)
                        .hint_text("~/Downloads")
                        .desired_width(f32::INFINITY),
                );
                if resp.lost_focus() {
                    self.commit_folder();
                }
            });
        });
        ui.add_space(12.0);
        if look::command(ui, pal, "Back to the tavern", "", false).clicked() {
            self.desk = Desk::Tavern;
        }
        self.footer(ui, pal);
    }

    fn commit_folder(&mut self) {
        let trimmed = self.save_folder.trim();
        if trimmed.is_empty() {
            self.settings.save_dir = None;
        } else {
            let path = sending::transfer::clean_typed_path(trimmed);
            if path.is_dir() {
                self.settings.save_dir = Some(self.save_folder.trim().to_string());
                self.banner.clear();
            } else {
                self.banner = "That folder does not exist yet.".into();
            }
        }
        self.persist();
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

    fn rune_row(&mut self, ui: &mut egui::Ui, pal: &Palette, live: bool) {
        ui.horizontal_wrapped(|ui| {
            if look::icon_button(
                ui,
                pal,
                Mark::Echo,
                "Echo",
                self.settings.echo_cancel,
                "Echo cancel. Douses the speaker coming back through the mic.",
            )
            .clicked()
            {
                self.settings.echo_cancel = !self.settings.echo_cancel;
                self.persist();
                if live {
                    self.session.set_echo(self.settings.echo_cancel);
                }
            }
            if look::icon_button(
                ui,
                pal,
                Mark::Noise,
                "Noise",
                self.settings.denoise,
                "Noise suppression. Softens the room behind your voice.",
            )
            .clicked()
            {
                self.settings.denoise = !self.settings.denoise;
                self.persist();
                if live {
                    self.session.set_denoise(self.settings.denoise);
                }
            }
            if look::icon_button(
                ui,
                pal,
                Mark::Gain,
                "Gain",
                self.settings.agc,
                "Auto gain. Lifts a quiet microphone.",
            )
            .clicked()
            {
                self.settings.agc = !self.settings.agc;
                self.persist();
                if live {
                    self.session.set_agc(self.settings.agc);
                }
            }
            if look::icon_button(
                ui,
                pal,
                Mark::Talk,
                "Push",
                self.settings.ptt,
                "Push to talk. When lit, hold Space or the talk button.",
            )
            .clicked()
            {
                self.settings.ptt = !self.settings.ptt;
                self.persist();
                if live {
                    self.session.set_ptt(self.settings.ptt);
                }
            }
        });
    }

    fn waiting(&mut self, ui: &mut egui::Ui, snap: &Snapshot, pal: &Palette) {
        self.banner_line(ui, pal);
        self.masthead(ui, pal, "Hold the circle");
        ui.add_space(28.0);
        let now = ui.input(|i| i.time);
        let (rect, _) =
            ui.allocate_exact_size(Vec2::new(ui.available_width(), 120.0), egui::Sense::hover());
        look::ward(
            ui.painter(),
            rect.center(),
            36.0 + if self.reduced {
                0.0
            } else {
                theme::pulse(now, false) * 4.0
            },
            pal,
            theme::pulse(now, self.reduced),
        );
        let big = if snap.flavor.is_empty() {
            snap.headline.as_str()
        } else {
            snap.flavor.as_str()
        };
        look::heading(ui, big, 48.0, pal.gold);
        if snap.flavor != snap.headline && !snap.headline.is_empty() {
            ui.label(RichText::new(&snap.headline).color(pal.muted).size(14.0));
        }
        if !snap.detail.is_empty() {
            ui.label(RichText::new(&snap.detail).size(20.0));
        }
        ui.label(
            RichText::new(state::clock(snap.elapsed))
                .font(theme::display(20.0))
                .color(pal.text),
        );
        if !snap.note.is_empty() {
            ui.label(&snap.note);
        }
        ui.add_space(16.0);
        if look::command(ui, pal, "Cancel", "", false).clicked() {
            self.session.cancel();
        }
        self.footer(ui, pal);
    }

    fn live(&mut self, ui: &mut egui::Ui, snap: &Snapshot, pal: &Palette) {
        self.banner_line(ui, pal);
        let clock = state::clock(snap.elapsed);
        self.masthead(ui, pal, &clock);
        let big = if snap.flavor.is_empty() {
            snap.headline.as_str()
        } else {
            snap.flavor.as_str()
        };
        ui.horizontal(|ui| {
            look::heading(ui, big, 36.0, flavor_color(big, pal));
            if !snap.headline.is_empty() && snap.headline != big {
                ui.label(RichText::new(&snap.headline).color(pal.muted).size(14.0));
            }
        });
        if !snap.detail.is_empty() {
            ui.label(RichText::new(&snap.detail).color(pal.muted));
        }
        if !snap.safety.is_empty() {
            ui.label(
                RichText::new(format!("Safety number  {}", snap.safety))
                    .font(theme::mono(14.0))
                    .color(pal.gold),
            );
        }
        if let Some(offer) = snap.offer.clone() {
            ui.add_space(6.0);
            self.offer_panel(ui, pal, &offer);
        }
        let now = ui.input(|i| i.time);
        let (mine, others) = split_party(snap);
        ui.add_space(4.0);
        ui.horizontal_wrapped(|ui| {
            ui.set_min_width(ui.available_width());
            for face in &others {
                let (line, title, level) = theme::split_blurb(&face.subtitle);
                let status = theme::banner_for(false, face.meter, false, face.subtitle.is_empty());
                look::portrait(
                    ui,
                    pal,
                    &Portrait {
                        name: &face.name,
                        line: &line,
                        title: &title,
                        level,
                        sigil: face.sigil,
                        ink: face.ink,
                        meter: face.meter,
                        status,
                    },
                    now,
                    self.reduced,
                );
            }
        });
        if !snap.transfers.is_empty() {
            for line in &snap.transfers {
                ui.label(RichText::new(line).color(pal.muted));
            }
        }
        ui.add_space(4.0);
        if let Some(face) = mine {
            let (xp_level, xp_frac, xp_label) = self.xp_readout();
            let (line, title, parsed) = theme::split_blurb(&face.subtitle);
            let level = if self.demo {
                xp_level
            } else {
                parsed.max(xp_level)
            };
            let status = if snap.muted {
                "Silenced"
            } else if snap.flavor == "Attuning" {
                "Attuning"
            } else {
                theme::banner_for(true, face.meter, false, false)
            };
            look::hud(
                ui,
                pal,
                &Portrait {
                    name: &face.name,
                    line: &line,
                    title: &title,
                    level,
                    sigil: face.sigil,
                    ink: face.ink,
                    meter: face.meter,
                    status,
                },
                xp_frac,
                &xp_label,
                now,
                self.reduced,
            );
        }
        ui.add_space(6.0);
        if self.dice_open {
            ui.horizontal_wrapped(|ui| {
                for sides in [4u32, 6, 8, 10, 12, 20, 100] {
                    let label = format!("d{sides}");
                    if look::command(ui, pal, &label, "Roll and send", sides == 20).clicked() {
                        self.roll(sides, now);
                        self.dice_open = false;
                    }
                }
            });
        }
        ui.horizontal_wrapped(|ui| {
            let (mic_mark, mic_word) = if snap.muted {
                (Mark::MicOff, "Muted")
            } else {
                (Mark::Mic, "Mic")
            };
            if look::icon_button(
                ui,
                pal,
                mic_mark,
                mic_word,
                snap.muted,
                "Mute the microphone.  M",
            )
            .clicked()
            {
                self.session.set_mute(!snap.muted);
            }
            let (ear_mark, ear_word) = if snap.deafened {
                (Mark::Deaf, "Deaf")
            } else {
                (Mark::Hear, "Hear")
            };
            if look::icon_button(
                ui,
                pal,
                ear_mark,
                ear_word,
                snap.deafened,
                "Deafen. Silence the room.  O",
            )
            .clicked()
            {
                self.session.set_deafen(!snap.deafened);
            }
            self.call_runes(ui, pal, snap);
            if look::icon_button(
                ui,
                pal,
                Mark::Dice,
                "Roll",
                self.dice_open,
                "Open the dice.",
            )
            .clicked()
            {
                self.dice_open = !self.dice_open;
            }
            if look::icon_button(ui, pal, Mark::Leave, "Leave", false, "Leave the circle.")
                .clicked()
            {
                self.session.leave();
            }
            if snap.ptt && look::hold_talk(ui, pal) {
                self.hold_talk = true;
            }
        });
        let hint = if snap.ptt {
            let extra = if self.settings.global_ptt {
                format!(
                    " Global key: {}.",
                    GlobalKey::parse(&self.settings.global_key).label()
                )
            } else {
                String::new()
            };
            format!("M mute · O deafen · Space or Hold to talk.{extra}")
        } else {
            "M mute · O deafen · Voice activated. The mic starts off until you unmute.".into()
        };
        ui.label(
            RichText::new(hint)
                .color(pal.gold_dim)
                .font(theme::ui_font(13.0)),
        );
        if !snap.chat.is_empty() {
            ui.add_space(6.0);
            ui.label(
                RichText::new("TABLE")
                    .font(theme::display(14.0))
                    .color(pal.gold),
            );
            for line in snap.chat.iter().rev().take(4).rev() {
                ui.label(line);
            }
        }
        if !snap.note.is_empty() {
            ui.add_space(6.0);
            ui.label(&snap.note);
        }
        self.footer(ui, pal);
    }

    fn call_runes(&mut self, ui: &mut egui::Ui, pal: &Palette, snap: &Snapshot) {
        // The live switches are the call's, and they are written back so the
        // next call opens the same way.
        if look::icon_button(ui, pal, Mark::Echo, "Echo", snap.echo, "Echo cancel.").clicked() {
            self.settings.echo_cancel = !snap.echo;
            self.persist();
            self.session.set_echo(self.settings.echo_cancel);
        }
        if look::icon_button(
            ui,
            pal,
            Mark::Noise,
            "Noise",
            snap.denoise,
            "Noise suppression.",
        )
        .clicked()
        {
            self.settings.denoise = !snap.denoise;
            self.persist();
            self.session.set_denoise(self.settings.denoise);
        }
        if look::icon_button(ui, pal, Mark::Gain, "Gain", snap.agc, "Auto gain.").clicked() {
            self.settings.agc = !snap.agc;
            self.persist();
            self.session.set_agc(self.settings.agc);
        }
    }

    fn ended(&mut self, ui: &mut egui::Ui, snap: &Snapshot, pal: &Palette) {
        self.banner_line(ui, pal);
        self.masthead(ui, pal, "The circle closes");
        ui.add_space(24.0);
        let big = if snap.flavor.is_empty() {
            snap.headline.as_str()
        } else {
            snap.flavor.as_str()
        };
        look::heading(ui, big, 42.0, pal.danger);
        if !snap.detail.is_empty() {
            ui.label(RichText::new(&snap.detail).size(20.0));
        }
        if !snap.note.is_empty() {
            ui.add_space(8.0);
            ui.label(
                RichText::new(&snap.note)
                    .font(theme::display(22.0))
                    .color(pal.gold),
            );
        }
        ui.add_space(16.0);
        if look::command(ui, pal, "Back to the tavern", "", true).clicked() {
            self.session.back_to_lobby();
        }
        self.footer(ui, pal);
    }

    fn open_character(&mut self) {
        if let Some(home) = &self.home {
            if let Ok(Some(hero)) = Hero::load(&home.sheet_path()) {
                self.draft = Draft::from_hero(&hero);
            }
        }
        self.step = 0;
        self.step_at = -1.0;
        self.desk = Desk::Hero;
    }

    fn commit_character(&mut self) {
        if self.demo {
            self.desk = Desk::Tavern;
            return;
        }
        let Some(dir) = self.home.as_ref().map(|h| h.dir.clone()) else {
            return;
        };
        let home = Home { dir };
        match character::save(&home, &self.draft) {
            Ok(hero) => {
                self.banner = format!("Saved {}. {}", hero.name, hero.blurb());
                self.draft = Draft::from_hero(&hero);
                self.have_hero = true;
                self.desk = Desk::Tavern;
            }
            Err(e) => self.banner = e,
        }
    }

    fn hero_page(&mut self, ui: &mut egui::Ui, pal: &Palette) {
        self.banner_line(ui, pal);
        self.masthead(ui, pal, "The forging");
        let title = if self.draft.editing {
            "Revise your hero"
        } else {
            "Forge your hero"
        };
        look::heading(ui, title, 36.0, pal.text);
        ui.label(
            RichText::new(
                "Friends see your name, ancestry, class, and level. The sigil and the color stay here.",
            )
            .color(pal.muted),
        );
        ui.add_space(6.0);
        look::step_pips(ui, pal, self.step as usize);
        ui.add_space(8.0);
        let now = ui.input(|i| i.time);
        if self.step_at < 0.0 {
            self.step_at = now;
        }
        let fade = theme::fade(now, self.step_at, 0.28, self.reduced);
        let wide = ui.available_width() >= 980.0;
        if wide {
            ui.horizontal_top(|ui| {
                let left = ui.available_width() - 340.0;
                ui.vertical(|ui| {
                    ui.set_width(left.max(420.0));
                    self.hero_body(ui, pal, fade);
                });
                ui.add_space(16.0);
                ui.vertical(|ui| {
                    ui.set_min_width(300.0);
                    self.hero_preview(ui, pal);
                });
            });
        } else {
            self.hero_preview(ui, pal);
            ui.add_space(8.0);
            self.hero_body(ui, pal, fade);
        }
    }

    fn hero_preview(&self, ui: &mut egui::Ui, pal: &Palette) {
        look::preview_card(
            ui,
            pal,
            &self.draft.name,
            self.draft.ancestry.name(),
            self.draft.class.name(),
            self.draft.sigil,
            self.draft.ink,
        );
    }

    fn hero_body(&mut self, ui: &mut egui::Ui, pal: &Palette, fade: f32) {
        let slide = (1.0 - fade) * 28.0;
        ui.set_opacity(fade);
        // A plain horizontal() starts only one button tall, and a scroll area
        // will not grow past that. Take the real column height instead.
        let room = (ui.available_height() - 108.0).clamp(240.0, 640.0);
        let width = ui.available_width();
        egui::ScrollArea::vertical()
            .id_salt("hero-step")
            .max_height(room)
            .auto_shrink([false, true])
            .show(ui, |ui| {
                ui.set_min_width((width - 12.0).max(280.0));
                ui.add_space(slide);
                match self.step {
                    0 => self.step_name(ui, pal),
                    1 => self.step_ancestry(ui, pal),
                    2 => self.step_class(ui, pal),
                    3 => self.step_sigil(ui, pal),
                    _ => self.step_color(ui, pal),
                }
                ui.add_space(16.0);
            });
        ui.set_opacity(1.0);
        if self.step > 0 && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
            let now = ui.input(|i| i.time);
            self.next_step(now);
        }
        ui.add_space(8.0);
        let now = ui.input(|i| i.time);
        let last = self.step >= 4;
        ui.horizontal_wrapped(|ui| {
            if (self.step > 0 || self.have_hero)
                && look::command(ui, pal, "Back", "", false).clicked()
            {
                self.prev_step(now);
            }
            let label = if last { "Take your seat" } else { "Next" };
            if look::command(ui, pal, label, "Enter", true).clicked() {
                self.next_step(now);
            }
        });
        ui.label(
            RichText::new("Enter continues.")
                .color(pal.gold_dim)
                .font(theme::ui_font(13.0)),
        );
        self.footer(ui, pal);
    }

    fn step_name(&mut self, ui: &mut egui::Ui, pal: &Palette) {
        look::heading(ui, "What do they call you?", 28.0, pal.text);
        ui.add_space(8.0);
        let resp = ui.add(
            egui::TextEdit::singleline(&mut self.draft.name)
                .desired_width(f32::min(520.0, ui.available_width()))
                .font(theme::display(28.0)),
        );
        if resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
            let now = ui.input(|i| i.time);
            self.next_step(now);
        }
    }

    fn step_ancestry(&mut self, ui: &mut egui::Ui, pal: &Palette) {
        look::heading(ui, "Choose an ancestry", 28.0, pal.text);
        ui.add_space(8.0);
        ui.horizontal_wrapped(|ui| {
            for ancestry in Ancestry::ALL {
                let on = self.draft.ancestry == ancestry;
                if look::ancestry_card(ui, pal, ancestry.name(), ancestry.blurb(), on).clicked() {
                    self.draft.ancestry = ancestry;
                }
            }
        });
    }

    fn step_class(&mut self, ui: &mut egui::Ui, pal: &Palette) {
        look::heading(ui, "Choose a class", 28.0, pal.text);
        ui.add_space(8.0);
        ui.horizontal_wrapped(|ui| {
            for class in Class::ALL {
                let on = self.draft.class == class;
                let ink = hero::class_ink(class);
                let resp = look::class_card(
                    ui,
                    pal,
                    class.name(),
                    class.blurb(),
                    class.index() as u8,
                    ink,
                    on,
                );
                if on && self.demo {
                    ui.scroll_to_rect_animation(
                        resp.rect,
                        Some(egui::Align::Center),
                        egui::style::ScrollAnimation::none(),
                    );
                }
                if resp.clicked() {
                    self.pick_class(class);
                }
            }
        });
    }

    fn pick_class(&mut self, class: Class) {
        if self.draft.class == class {
            return;
        }
        if self.draft.sigil == self.draft.class.index() as u8 {
            self.draft.sigil = class.index() as u8;
        }
        self.draft.class = class;
        self.draft.ink = hero::class_ink(class);
    }

    fn step_sigil(&mut self, ui: &mut egui::Ui, pal: &Palette) {
        look::heading(ui, "Cut a sigil", 28.0, pal.text);
        ui.label(
            RichText::new("A mark for your card. It never leaves this computer.").color(pal.muted),
        );
        let ink = Color32::from_rgb(self.draft.ink[0], self.draft.ink[1], self.draft.ink[2]);
        ui.horizontal_wrapped(|ui| {
            for kind in 0..hero::SIGIL_COUNT {
                let on = self.draft.sigil == kind;
                if look::sigil_cell(ui, pal, kind, ink, on).clicked() {
                    self.draft.sigil = kind;
                }
            }
        });
    }

    fn step_color(&mut self, ui: &mut egui::Ui, pal: &Palette) {
        look::heading(ui, "Choose a color", 28.0, pal.text);
        ui.label(
            RichText::new("Ink for the sigil. Friends still only see the words on your card.")
                .color(pal.muted),
        );
        ui.horizontal_wrapped(|ui| {
            for class in Class::ALL {
                let rgb = hero::class_ink(class);
                let on = self.draft.ink == rgb;
                if look::ink_swatch(ui, pal, rgb, class.name(), on).clicked() {
                    self.draft.ink = rgb;
                }
            }
        });
    }

    fn next_step(&mut self, now: f64) {
        if self.step == 0 && hero::clean_name(&self.draft.name).is_empty() {
            self.banner = "Every hero needs a name.".into();
            return;
        }
        if self.step >= 4 {
            self.commit_character();
            return;
        }
        self.step += 1;
        self.step_at = now;
        self.banner.clear();
    }

    fn prev_step(&mut self, now: f64) {
        if self.step == 0 {
            if self.have_hero {
                self.desk = Desk::Tavern;
            }
            return;
        }
        self.step -= 1;
        self.step_at = now;
    }

    fn offer_panel(&mut self, ui: &mut egui::Ui, pal: &Palette, offer: &state::Offer) {
        let leg = offer.leg;
        let id = offer.id;
        ui.label(
            RichText::new(format!(
                "Incoming file: {} ({})",
                offer.name,
                sending::transfer::human_size(offer.size)
            ))
            .font(theme::display(18.0))
            .color(pal.gold),
        );
        ui.label("Save folder");
        ui.add(
            egui::TextEdit::singleline(&mut self.save_folder)
                .hint_text("~/Downloads")
                .desired_width(f32::INFINITY),
        );
        ui.horizontal(|ui| {
            if look::command(ui, pal, "Accept", "", true).clicked() {
                self.take_file(leg, id);
            }
            if look::command(ui, pal, "Decline", "", false).clicked() {
                self.session.decline_offer(leg, id);
            }
        });
    }

    fn take_file(&mut self, leg: u8, id: u32) {
        let path = if self.save_folder.trim().is_empty() {
            sending::transfer::default_save_dir()
        } else {
            sending::transfer::clean_typed_path(&self.save_folder)
        };
        if !path.is_dir() {
            self.banner = "That folder does not exist yet.".into();
            return;
        }
        if !self.save_folder.trim().is_empty() {
            self.settings.save_dir = Some(self.save_folder.trim().to_string());
            self.persist();
        }
        self.session.set_save_dir(path);
        self.session.accept_offer(leg, id);
        self.banner.clear();
    }

    fn roll(&mut self, sides: u32, now: f64) {
        let face = OsDice.roll(sides);
        let who = self.draft.name.clone();
        if self.settings.cues && !self.demo {
            sending::cue::play(Cue::Dice);
        }
        if !self.demo {
            self.session.say(hero::roll_line(&who, sides, face));
        }
        self.dice = Some(DiceShow {
            sides,
            face,
            started: now,
        });
    }

    fn xp_readout(&self) -> (u32, f32, String) {
        if self.demo {
            return (4, 0.62, "Level 4  ·  848 / 1000 XP".into());
        }
        let Some(home) = &self.home else {
            return (1, 0.0, "Level 1".into());
        };
        let Ok(Some(hero)) = Hero::load(&home.sheet_path()) else {
            return (1, 0.0, "Level 1".into());
        };
        let level = hero.level();
        let floor = hero::xp_for_level(level);
        let ceil = hero::xp_for_level(level.saturating_add(1));
        let span = ceil.saturating_sub(floor).max(1);
        let into_level = hero.xp.saturating_sub(floor);
        let frac = into_level as f32 / span as f32;
        (
            level,
            frac,
            format!("Level {level}  ·  {} / {ceil} XP", hero.xp),
        )
    }

    fn banner_line(&self, ui: &mut egui::Ui, pal: &Palette) {
        if !self.banner.is_empty() {
            ui.label(
                RichText::new(format!("Notice: {}", self.banner))
                    .color(pal.danger)
                    .font(theme::ui_font(16.0)),
            );
            ui.add_space(6.0);
        }
    }

    fn masthead(&self, ui: &mut egui::Ui, pal: &Palette, kicker: &str) {
        let now = ui.input(|i| i.time);
        ui.horizontal(|ui| {
            look::heading(ui, "Sending", 26.0, pal.gold);
            ui.label(
                RichText::new(kicker)
                    .color(pal.muted)
                    .font(theme::ui_font(14.0)),
            );
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let (word, tip) = if self.demo || self.me.is_some() {
                    (
                        "Ward sealed",
                        "Encrypted. The ward is locked. Voice and files stay sealed end to end.",
                    )
                } else if self.sealed {
                    (
                        "Ward locked",
                        "This identity is sealed. Unlock it with the passphrase.",
                    )
                } else {
                    ("Ward dark", "No identity on this computer yet.")
                };
                ui.label(
                    RichText::new(word)
                        .color(pal.gold)
                        .font(theme::ui_font(15.0)),
                );
                let (rect, resp) = ui.allocate_exact_size(Vec2::splat(36.0), egui::Sense::hover());
                look::ward(
                    ui.painter(),
                    rect.center(),
                    14.0,
                    pal,
                    theme::pulse(now, self.reduced),
                );
                resp.on_hover_text(tip);
            });
        });
    }

    fn footer(&self, ui: &mut egui::Ui, pal: &Palette) {
        ui.add_space(14.0);
        ui.label(
            RichText::new(format!(
                "Sending {}  ·  protocol {PROTOCOL_VERSION}",
                env!("CARGO_PKG_VERSION")
            ))
            .color(pal.gold_dim)
            .font(theme::ui_font(13.0)),
        );
    }

    fn stage_shot(&mut self, ctx: &egui::Context) {
        let Some(index) = self.shot.as_ref().map(|s| s.index) else {
            return;
        };
        if self.shot.as_ref().is_some_and(|s| s.done) {
            return;
        }
        if self.staged == Some(index) {
            return;
        }
        let now = ctx.input(|i| i.time);
        self.force = None;
        self.dice = None;
        self.dice_open = false;
        self.banner.clear();
        self.desk = Desk::Tavern;
        self.draft.ancestry = Ancestry::Human;
        self.draft.class = Class::Bard;
        self.draft.sigil = 1;
        self.draft.ink = hero::class_ink(Class::Bard);
        self.draft.name = "Thalia".into();
        self.draft.editing = false;
        match theme::SHOTS.get(index).copied().unwrap_or("lobby") {
            "create-name" => {
                self.desk = Desk::Hero;
                self.step = 0;
                self.draft.name.clear();
                self.step_at = now - 10.0;
            }
            "create-ancestry" => {
                self.desk = Desk::Hero;
                self.step = 1;
                self.draft.ancestry = Ancestry::Elf;
                self.step_at = now - 10.0;
            }
            "create-class" => {
                self.desk = Desk::Hero;
                self.step = 2;
                self.draft.ancestry = Ancestry::Elf;
                self.pick_class(Class::Wizard);
                self.step_at = now - 10.0;
            }
            "create-sigil" => {
                self.desk = Desk::Hero;
                self.step = 3;
                self.draft.ancestry = Ancestry::Elf;
                self.pick_class(Class::Wizard);
                self.draft.sigil = 2;
                self.step_at = now - 10.0;
            }
            "create-color" => {
                self.desk = Desk::Hero;
                self.step = 4;
                self.draft.ancestry = Ancestry::Elf;
                self.pick_class(Class::Wizard);
                self.draft.sigil = 2;
                self.step_at = now - 10.0;
            }
            "call" => self.force = Some(mock_call()),
            "dice" => {
                self.force = Some(mock_call());
                self.dice = Some(DiceShow {
                    sides: 20,
                    face: 20,
                    started: now - 5.0,
                });
            }
            "settings" => self.desk = Desk::Settings,
            _ => {}
        }
        self.staged = Some(index);
    }

    fn capture(&mut self, ctx: &egui::Context) {
        let Some(shot) = &mut self.shot else {
            return;
        };
        shot.frames = shot.frames.saturating_add(1);
        if shot.done || shot.frames > 500 {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            return;
        }
        let found = ctx.input(|i| {
            i.events.iter().find_map(|event| {
                if let egui::Event::Screenshot {
                    image, user_data, ..
                } = event
                {
                    let name = user_data
                        .data
                        .as_ref()
                        .and_then(|data| data.downcast_ref::<String>())
                        .cloned()?;
                    Some((name, image.clone()))
                } else {
                    None
                }
            })
        });
        if let Some((name, image)) = found {
            let dark = crate::png::mean_luma(&image);
            let retry = (dark < 8.0 || image.size[0] < 32) && shot.retries < 8;
            if retry {
                shot.retries = shot.retries.saturating_add(1);
                shot.armed = false;
                shot.warm = 0;
            } else {
                let path = shot.dir.join(format!("{name}.png"));
                if let Err(err) = crate::png::write(&path, &image) {
                    eprintln!("shot {name} failed: {err}");
                } else {
                    eprintln!(
                        "shot {name} {}x{} luma {dark:.1}",
                        image.size[0], image.size[1]
                    );
                }
                shot.index = shot.index.saturating_add(1);
                shot.warm = 0;
                shot.armed = false;
                shot.retries = 0;
                self.staged = None;
                if shot.index >= theme::SHOTS.len() {
                    shot.done = true;
                }
            }
        }
        let shot = self.shot.as_mut().unwrap();
        if shot.done {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            return;
        }
        if shot.warm < 5 {
            shot.warm = shot.warm.saturating_add(1);
        } else if !shot.armed {
            let name = theme::SHOTS
                .get(shot.index)
                .copied()
                .unwrap_or("lobby")
                .to_string();
            ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot(egui::UserData::new(name)));
            shot.armed = true;
        }
        ctx.request_repaint();
    }
}

fn split_party(snap: &Snapshot) -> (Option<state::Face>, Vec<state::Face>) {
    let mut mine = None;
    let mut others = Vec::new();
    for face in &snap.faces {
        if face.me && mine.is_none() {
            mine = Some(face.clone());
        } else {
            others.push(face.clone());
        }
    }
    (mine, others)
}

fn mock_call() -> Snapshot {
    Snapshot {
        screen: state::Screen::Live,
        headline: "MIC OFF".into(),
        flavor: "Silenced".into(),
        detail: "Four at the table".into(),
        muted: true,
        ptt: true,
        echo: true,
        denoise: true,
        agc: true,
        elapsed: Duration::from_secs(12 * 60 + 34),
        route: "direct".into(),
        safety: "4821 9033 7712 0048".into(),
        speaker: 0.72,
        faces: vec![
            state::Face {
                name: "Thalia".into(),
                subtitle: "Human Wizard 4 (Apprentice)".into(),
                meter: 0.0,
                me: true,
                sigil: Class::Wizard.index() as u8,
                ink: hero::class_ink(Class::Wizard),
            },
            state::Face {
                name: "Mira".into(),
                subtitle: "Elf Bard 5 (Troubadour)".into(),
                meter: 0.86,
                me: false,
                sigil: Class::Bard.index() as u8,
                ink: hero::class_ink(Class::Bard),
            },
            state::Face {
                name: "Torin".into(),
                subtitle: "Dwarf Fighter 3 (Recruit)".into(),
                meter: 0.08,
                me: false,
                sigil: Class::Fighter.index() as u8,
                ink: hero::class_ink(Class::Fighter),
            },
            state::Face {
                name: "Vesper".into(),
                subtitle: String::new(),
                meter: 0.0,
                me: false,
                sigil: Class::Rogue.index() as u8,
                ink: hero::class_ink(Class::Rogue),
            },
        ],
        chat: vec!["Mira rolls 1d20: 14.".into()],
        ..Default::default()
    }
}

fn flavor_color(word: &str, pal: &Palette) -> Color32 {
    match word {
        "Casting" | "In the circle" | "LIVE" | "SPEAKING" => pal.ok,
        "Silenced" | "Muffled" | "MIC OFF" | "SOUND OFF" | "SILENT" => pal.danger,
        "Ready" | "Attuning" | "Calling" | "Reconnecting" | "READY" | "ATTUNING" | "CALLING"
        | "RECONNECTING" => pal.gold,
        _ => pal.text,
    }
}

fn toggle_line(ui: &mut egui::Ui, pal: &Palette, value: &mut bool, label: &str) -> egui::Response {
    let resp = ui.checkbox(value, label);
    if *value {
        ui.painter().circle_filled(
            resp.rect.left_center() + Vec2::new(8.0, 0.0),
            0.0,
            pal.ember,
        );
    }
    resp
}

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
