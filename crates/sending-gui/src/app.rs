//! The desktop window. Call state lives in [`crate::session`]; this module
//! holds the window's own state and the pieces every page shares. Each page
//! is drawn by a child module.

mod call;
mod home;
mod quest;
mod quest_play;
mod quest_ui;
mod settings;
mod sheet;
mod shots;

use crate::character::{self, Draft};
use crate::flow::{self, Flow, Friend, Go, Page};
use crate::hotkey::{self, GlobalKey};
use crate::look::{self, Icon};
use crate::session::{Job, Session, Snapshot};
use crate::state::{self, GuiSettings, Screen};
use crate::theme::{self, Palette};
use egui::{Align2, Id, Pos2, Rect, UiBuilder, Vec2};
use sending::config::{write_private, Home};
use sending::hero::{self, Class, Hero};
use sending::table::{self, CallSettings};
use sending::{audio, portmap};
use sending_proto::identity::{join_digest, Identity, Invite, JoinDigest};
use sending_proto::{DEFAULT_PORT, PROTOCOL_VERSION};
use std::net::SocketAddrV4;
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// Height of the bar across the top of every page.
const BAR: f32 = 64.0;

pub fn run() -> eframe::Result {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let shot = parse_shot_dir(&args);
    let link = flow::link_from_args(args.iter().cloned());
    let mut viewport = egui::ViewportBuilder::default()
        .with_inner_size(theme::WINDOW)
        .with_min_inner_size(theme::WINDOW_MIN)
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
        Box::new(move |cc| Ok(Box::new(App::new(cc, shot.clone(), link.clone())))),
    )
}

fn parse_shot_dir(args: &[String]) -> Option<PathBuf> {
    let mut it = args.iter();
    while let Some(arg) = it.next() {
        if arg == "--shots" {
            let Some(dir) = it.next() else {
                eprintln!("Usage: sending-gui [--shots DIR] [sending:INVITE]");
                std::process::exit(2);
            };
            return Some(PathBuf::from(dir));
        }
        if arg == "--help" || arg == "-h" {
            eprintln!(
                "Usage: sending-gui [--shots DIR] [sending:INVITE]\n\n\
                 sending:INVITE   open the window with that invite ready to join\n\
                 --shots DIR      write one PNG per major screen and exit"
            );
            std::process::exit(0);
        }
    }
    None
}

fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn login() -> Option<String> {
    std::env::var("USER")
        .or_else(|_| std::env::var("USERNAME"))
        .ok()
}

/// The hero as the window draws it. Read from disk only when it changes.
#[derive(Clone, Debug)]
struct MeView {
    name: String,
    line: String,
    level: u32,
    frac: f32,
    xp: String,
    sigil: u8,
    ink: [u8; 3],
    /// A finished sheet. Without one the home page offers to make it.
    made: bool,
    class: Option<Class>,
    race: Option<hero::Ancestry>,
}

impl MeView {
    fn blank() -> Self {
        MeView {
            name: String::new(),
            line: String::new(),
            level: 1,
            frac: 0.0,
            xp: String::new(),
            sigil: Class::Bard.index() as u8,
            ink: hero::class_ink(Class::Bard),
            made: false,
            class: None,
            race: None,
        }
    }

    fn of(hero: &Hero) -> Self {
        let level = hero.level();
        let floor = hero::xp_for_level(level);
        let ceil = hero::xp_for_level(level.saturating_add(1));
        let span = ceil.saturating_sub(floor).max(1);
        let frac = hero.xp.saturating_sub(floor) as f32 / span as f32;
        MeView {
            name: hero.name.clone(),
            line: format!("{} {}", hero.ancestry.name(), hero.class.name()),
            level,
            frac: frac.clamp(0.0, 1.0),
            xp: if level >= hero::MAX_LEVEL {
                format!("{} XP", hero.xp)
            } else {
                format!("{} / {ceil} XP", hero.xp)
            },
            sigil: hero.sigil,
            ink: hero.ink,
            made: hero.is_complete(),
            class: hero.is_complete().then_some(hero.class),
            race: hero.is_complete().then_some(hero.ancestry),
        }
    }
}

/// The invite "Start a party" made. Only its digest is on disk.
struct OpenInvite {
    digest: JoinDigest,
    /// The share line, once the addresses are known.
    line: Option<String>,
    /// No address was found. A relay can still carry it.
    empty: bool,
    copied_at: f64,
}

struct Minted {
    digest: JoinDigest,
    code: String,
    empty: bool,
}

struct Toast {
    text: String,
    warn: bool,
    at: f64,
}

#[derive(Clone)]
struct DiceShow {
    sides: u32,
    face: u32,
    started: f64,
    /// Whose roll it is, when it is not your own.
    who: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum TrayTab {
    Dice,
    Files,
    Quest,
    Journey,
}

struct ShotRun {
    dir: PathBuf,
    index: usize,
    /// When the current shot was staged; it is taken once things settle.
    since: f64,
    armed: bool,
    retries: u8,
    done: bool,
    frames: u16,
}

struct App {
    session: Session,
    home: Option<Home>,
    me: Option<Arc<Identity>>,
    sealed: bool,
    passphrase: String,
    settings: GuiSettings,
    relay: String,
    inputs: Vec<String>,
    outputs: Vec<String>,
    devices_loaded: bool,
    flow: Flow,
    draft: Draft,
    hero: MeView,
    friends: Vec<Friend>,
    contacts: Vec<String>,
    contacts_at: f64,
    invite: Option<OpenInvite>,
    invite_rx: Option<Receiver<Minted>>,
    toast: Option<Toast>,
    lock_open: bool,
    lock_anchor: Rect,
    advanced_open: bool,
    tech_open: bool,
    tray_open: bool,
    tray_tab: TrayTab,
    save_folder: String,
    hold_talk: bool,
    talking: bool,
    global_down: bool,
    last_chime: u64,
    last_chat: Option<String>,
    last_note: String,
    system_reduced: bool,
    reduced: bool,
    styled_for: Option<(bool, bool)>,
    now: f64,
    last_screen: Screen,
    screen_at: f64,
    page_at: f64,
    last_page: Page,
    prompt_at: f64,
    had_prompt: bool,
    paste_asked: bool,
    files_hovering: bool,
    dice: Option<DiceShow>,
    quest: quest::QuestState,
    arm_repaint: bool,
    demo: bool,
    force: Option<Snapshot>,
    shot: Option<ShotRun>,
    staged: Option<usize>,
}

impl App {
    fn new(cc: &eframe::CreationContext<'_>, shot: Option<PathBuf>, link: Option<String>) -> Self {
        let system_reduced = theme::prefers_reduced_motion();
        theme::install(&cc.egui_ctx, system_reduced);
        let demo = shot.is_some();
        let mut app = App {
            session: Session::spawn(),
            home: None,
            me: None,
            sealed: false,
            passphrase: String::new(),
            settings: GuiSettings::default(),
            relay: String::new(),
            inputs: Vec::new(),
            outputs: Vec::new(),
            devices_loaded: false,
            flow: Flow::default(),
            draft: Draft::fresh(),
            hero: MeView::blank(),
            friends: Vec::new(),
            contacts: Vec::new(),
            contacts_at: 0.0,
            invite: None,
            invite_rx: None,
            toast: None,
            lock_open: false,
            lock_anchor: Rect::NOTHING,
            advanced_open: false,
            tech_open: false,
            tray_open: false,
            tray_tab: TrayTab::Dice,
            save_folder: String::new(),
            hold_talk: false,
            talking: false,
            global_down: false,
            last_chime: 0,
            last_chat: None,
            last_note: String::new(),
            system_reduced,
            reduced: system_reduced,
            styled_for: None,
            now: 0.0,
            last_screen: Screen::Lobby,
            screen_at: 0.0,
            page_at: 0.0,
            last_page: Page::Home,
            prompt_at: 0.0,
            had_prompt: false,
            paste_asked: false,
            files_hovering: false,
            dice: None,
            quest: quest::QuestState::new(quest::Library::builtin()),
            arm_repaint: false,
            demo,
            force: None,
            shot: shot.map(|dir| ShotRun {
                dir,
                index: 0,
                since: 0.0,
                armed: false,
                retries: 0,
                done: false,
                frames: 0,
            }),
            staged: None,
        };
        if demo {
            shots::seed(&mut app);
            return app;
        }
        match Home::new(None) {
            Ok(home) => {
                app.sealed = home.identity_is_sealed().unwrap_or(false);
                app.home = Some(home);
                if !app.sealed {
                    app.unlock();
                }
            }
            Err(e) => app.say(e.to_string(), true),
        }
        if let Some(link) = link {
            let me = app.me.as_ref().map(|m| m.public);
            if let Some(miss) = app.flow.paste(&link, me.as_ref(), true) {
                app.say(miss.words(), true);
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
            Ok((id, _created)) => {
                self.me = Some(Arc::new(id));
                self.sealed = false;
                self.load_saved();
                self.refresh_hero();
                self.refresh_contacts();
            }
            Err(e) => {
                let text = e.to_string();
                let text = if text.contains("passphrase") {
                    "That passphrase didn't fit. Try again.".to_string()
                } else {
                    text
                };
                self.say(text, true);
            }
        }
    }

    fn load_saved(&mut self) {
        let Some(home) = &self.home else {
            return;
        };
        if let Ok(text) = std::fs::read_to_string(home.dir.join("gui.txt")) {
            self.settings = GuiSettings::parse(&text);
        }
        if let Ok(Some(relay)) = home.default_relay() {
            self.relay = relay;
        }
        if let Some(dir) = &self.settings.save_dir {
            self.save_folder.clone_from(dir);
        }
        if self.quest.table.role() == quest::Role::Idle {
            self.quest.lib = self.quest_library();
        }
    }

    fn refresh_hero(&mut self) {
        if self.demo {
            return;
        }
        let Some(home) = &self.home else {
            return;
        };
        match Hero::load(&home.sheet_path()) {
            Ok(Some(hero)) => {
                self.hero = MeView::of(&hero);
                self.draft = Draft::from_hero(&hero);
            }
            _ => {
                self.hero = MeView::blank();
                self.draft = Draft::fresh();
            }
        }
    }

    fn refresh_contacts(&mut self) {
        self.contacts_at = self.now;
        if self.demo {
            return;
        }
        let Some(home) = &self.home else {
            return;
        };
        self.contacts = home
            .contacts()
            .unwrap_or_default()
            .into_iter()
            .map(|c| c.name)
            .collect();
        self.friends = flow::friends(&self.contacts, &self.settings.recent);
    }

    fn persist(&self) {
        if self.demo {
            return;
        }
        let Some(home) = &self.home else {
            return;
        };
        let _ = write_private(&home.dir.join("gui.txt"), &self.settings.to_file());
    }

    fn say(&mut self, text: impl Into<String>, warn: bool) {
        self.toast = Some(Toast {
            text: text.into(),
            warn,
            at: self.now,
        });
    }

    fn unlocked(&self) -> bool {
        self.demo || self.me.is_some()
    }

    fn obsidian(&self) -> bool {
        theme::is_obsidian(self.settings.theme)
    }

    /// The name the table sees. Falls back to the login name before a
    /// character exists.
    fn shown_name(&self) -> String {
        if self.hero.name.is_empty() {
            flow::default_name(login().as_deref())
        } else {
            self.hero.name.clone()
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
        // Talk as soon as you sit down. The mic button is the first control
        // on the call screen, and M mutes.
        settings.start_muted = false;
        settings.start_deafened = false;
        settings.share_card = true;
        settings.open_router_port = true;
        settings.relay = self
            .home
            .as_ref()
            .and_then(|h| h.default_relay().ok().flatten());
        settings
    }

    /// Nobody has to make a character before a first call. Without one,
    /// a plain bard named after the login takes the seat; it can be edited
    /// later and keeps its XP.
    fn ensure_hero(&mut self) {
        if self.demo || self.hero.made {
            return;
        }
        let Some(home) = &self.home else {
            return;
        };
        let mut draft = Draft::fresh();
        draft.name = if self.hero.name.is_empty() {
            flow::default_name(login().as_deref())
        } else {
            self.hero.name.clone()
        };
        if character::save(home, &draft).is_ok() {
            self.refresh_hero();
        }
    }

    fn launch(&mut self, go: Go) {
        if self.demo {
            return;
        }
        self.ensure_hero();
        let settings = self.call_settings();
        let (Some(home), Some(me)) = (&self.home, self.me.clone()) else {
            return;
        };
        let seat = character::seated(home);
        self.session.begin(Job {
            home_dir: home.dir.clone(),
            me,
            intent: go.intent(),
            settings,
            card: seat.card,
            hero_name: seat.name,
            have_hero: seat.ready,
            roll: seat.roll,
            sigil: seat.sigil,
            ink: seat.ink,
            blurb: seat.blurb,
        });
        self.tray_open = false;
        self.tech_open = false;
        self.lock_open = false;
        self.arm_repaint = true;
    }

    fn start_party(&mut self, ctx: &egui::Context) {
        if self.demo {
            return;
        }
        self.ensure_hero();
        if self.invite_still_open() {
            self.copy_invite(ctx);
        } else if let Err(e) = self.mint_invite() {
            self.say(format!("Couldn't make an invite: {e}"), true);
            return;
        }
        let go = self.flow.start_party();
        self.launch(go);
    }

    fn join(&mut self, go: Go) {
        self.launch(go);
    }

    fn invite_still_open(&self) -> bool {
        let (Some(inv), Some(home), Some(me)) = (&self.invite, &self.home, &self.me) else {
            return false;
        };
        home.join_codes(&me.public)
            .map(|codes| codes.iter().any(|c| c.digest == inv.digest))
            .unwrap_or(false)
    }

    /// Write a one-time join code now; find this computer's addresses on
    /// a worker thread, because asking for the public address can take a
    /// few seconds.
    fn mint_invite(&mut self) -> Result<(), String> {
        let (Some(home), Some(me)) = (&self.home, &self.me) else {
            return Err("no identity yet".into());
        };
        let token = home.new_join_token(&me.public).map_err(|e| e.to_string())?;
        let digest = join_digest(&token);
        let dir = home.dir.clone();
        let id = me.public;
        let (tx, rx) = mpsc::channel();
        std::thread::Builder::new()
            .name("invite".into())
            .spawn(move || {
                let home = Home { dir };
                let public = portmap::public_ip().map(|ip| SocketAddrV4::new(ip, DEFAULT_PORT));
                let addrs = table::invite_addresses(&home, DEFAULT_PORT, public);
                let invite = Invite {
                    id,
                    addr: (!addrs.is_empty()).then(|| addrs.join(",")),
                    token: Some(token),
                };
                let _ = tx.send(Minted {
                    digest,
                    code: invite.encode(),
                    empty: addrs.is_empty(),
                });
            })
            .map_err(|e| e.to_string())?;
        self.invite = Some(OpenInvite {
            digest,
            line: None,
            empty: false,
            copied_at: -1.0,
        });
        self.invite_rx = Some(rx);
        Ok(())
    }

    /// Another invite for the open party: the old one may already be spent.
    fn new_invite(&mut self) {
        if self.demo {
            return;
        }
        match self.mint_invite() {
            Ok(()) => self.session.fresh_invite(),
            Err(e) => self.say(format!("Couldn't make an invite: {e}"), true),
        }
    }

    fn poll_invite(&mut self, ctx: &egui::Context) {
        let Some(rx) = &self.invite_rx else {
            return;
        };
        match rx.try_recv() {
            Ok(minted) => {
                self.invite_rx = None;
                let line = flow::share_line(&self.shown_name(), &minted.code);
                let mine = self
                    .invite
                    .as_mut()
                    .filter(|inv| inv.digest == minted.digest);
                if let Some(inv) = mine {
                    inv.line = Some(line);
                    inv.empty = minted.empty;
                    self.copy_invite(ctx);
                }
            }
            Err(TryRecvError::Empty) => {}
            Err(TryRecvError::Disconnected) => {
                self.invite_rx = None;
                self.say("Couldn't finish the invite. Try New invite.", true);
            }
        }
    }

    fn copy_invite(&mut self, ctx: &egui::Context) {
        let now = self.now;
        let Some(inv) = self.invite.as_mut() else {
            return;
        };
        let Some(line) = inv.line.clone() else {
            return;
        };
        ctx.copy_text(line);
        inv.copied_at = now;
        let empty = inv.empty;
        if empty {
            self.say(
                "Invite copied. No network found yet, so it only works through a relay.",
                true,
            );
        } else {
            self.say("Invite copied. Send it to a friend.", false);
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
            Err(e) => self.say(format!("Couldn't list audio devices: {e}"), true),
        }
    }

    fn sync_talk(&mut self, ctx: &egui::Context, snap: &Snapshot) {
        if self.demo {
            return;
        }
        let live = snap.screen == Screen::Live && snap.ptt;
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

    fn open_page(&mut self, page: Page) {
        if page == Page::Character {
            self.refresh_hero();
            if !self.hero.made && self.draft.name.is_empty() {
                self.draft.name = self.shown_name();
            }
        }
        if page == Page::Settings {
            self.load_devices();
        }
        self.flow.page = page;
        self.lock_open = false;
    }

    /// Bookkeeping when the screen changes, and while a call runs.
    fn track(&mut self, snap: &Snapshot) {
        if snap.screen != self.last_screen {
            self.last_screen = snap.screen;
            self.screen_at = self.now;
            self.flow.saw(snap.screen);
            self.lock_open = false;
            if matches!(snap.screen, Screen::Lobby | Screen::Ended) {
                self.refresh_hero();
                self.refresh_contacts();
                self.tray_open = false;
            }
            if snap.screen == Screen::Live {
                self.last_chat = snap.chat.last().cloned();
                self.last_note = snap.note.clone();
            }
        }
        if self.flow.page != self.last_page {
            self.last_page = self.flow.page;
            self.page_at = self.now;
        }
        let has_prompt = self.flow.prompt.is_some();
        if has_prompt && !self.had_prompt {
            self.prompt_at = self.now;
        }
        self.had_prompt = has_prompt;
        if snap.screen != Screen::Live || self.demo {
            return;
        }
        if self.now - self.contacts_at > 2.0 {
            self.refresh_contacts();
            let stamp = unix_now();
            let mut changed = false;
            let names = std::iter::once(snap.with.as_str())
                .chain(snap.faces.iter().filter(|f| !f.me).map(|f| f.name.as_str()));
            for name in names {
                if self.contacts.iter().any(|c| c == name) {
                    changed |= state::touch_recent(&mut self.settings.recent, name, stamp);
                }
            }
            if changed {
                self.persist();
                self.friends = flow::friends(&self.contacts, &self.settings.recent);
            }
        }
        let latest = snap.chat.last().cloned();
        if latest != self.last_chat {
            if let Some(line) = &latest {
                self.say(line.clone(), false);
            }
            self.last_chat = latest;
        }
        if snap.note != self.last_note {
            self.last_note = snap.note.clone();
            if !snap.note.is_empty() {
                self.say(snap.note.clone(), false);
            }
        }
    }

    /// Pasted text and dropped files.
    fn take_input(&mut self, ctx: &egui::Context, snap: &Snapshot) {
        let typing = ctx.wants_keyboard_input();
        let pasted: Vec<String> = ctx.input(|i| {
            i.events
                .iter()
                .filter_map(|e| match e {
                    egui::Event::Paste(s) => Some(s.clone()),
                    _ => None,
                })
                .collect()
        });
        let asked = std::mem::take(&mut self.paste_asked);
        if snap.screen == Screen::Lobby && self.unlocked() && (!typing || asked) {
            for text in pasted {
                let me = self.me.as_ref().map(|m| m.public);
                if let Some(miss) = self.flow.paste(&text, me.as_ref(), asked) {
                    self.say(miss.words(), true);
                }
            }
        }
        let (hovering, dropped) = ctx.input(|i| {
            (
                !i.raw.hovered_files.is_empty(),
                i.raw
                    .dropped_files
                    .iter()
                    .filter_map(|f| f.path.clone())
                    .collect::<Vec<_>>(),
            )
        });
        self.files_hovering = hovering;
        if !dropped.is_empty() {
            if snap.screen == Screen::Live {
                for path in dropped {
                    self.session.send_file(path);
                }
                self.tray_open = true;
                self.tray_tab = TrayTab::Files;
            } else {
                self.say("Join a party first, then drop a file to share it.", false);
            }
        }
    }
}

impl eframe::App for App {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.now = ctx.input(|i| i.time);
        self.reduced = self.system_reduced || self.settings.calm;
        let obsidian = self.obsidian();
        if self.styled_for != Some((obsidian, self.reduced)) {
            self.styled_for = Some((obsidian, self.reduced));
            ctx.set_visuals(theme::visuals(&theme::palette(obsidian)));
            ctx.style_mut(|s| theme::set_motion(s, self.reduced));
        }
        self.stage_shot(ctx);
        let pal = theme::palette(obsidian);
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
        self.poll_invite(ctx);
        self.track(&snap);
        self.quest_pump(&snap);
        self.take_input(ctx, &snap);
        if !self.demo {
            if let Some(roll) = &self.dice {
                if self.now - roll.started > 2.8 {
                    self.dice = None;
                }
            }
        }

        let fresh_page = self.now - self.page_at.max(self.screen_at).max(self.prompt_at) < 0.4;
        let toast_up = self.toast.as_ref().is_some_and(|t| self.now - t.at < 5.0);
        let busy = matches!(snap.screen, Screen::Waiting | Screen::Live);
        if busy
            || self.dice.is_some()
            || fresh_page
            || toast_up
            || self.arm_repaint
            || self.shot.is_some()
        {
            ctx.request_repaint_after(Duration::from_millis(16));
        } else if self.invite_rx.is_some() {
            ctx.request_repaint_after(Duration::from_millis(120));
        }
        if snap.screen != Screen::Lobby {
            self.arm_repaint = false;
        }
        self.hold_talk = false;

        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(pal.bg))
            .show(ctx, |ui| {
                let rect = ui.max_rect();
                let moving = busy && !self.reduced;
                look::backdrop(ui.painter(), rect, &pal, self.now, moving);
                let bar = Rect::from_min_size(rect.min, Vec2::new(rect.width(), BAR));
                let body = Rect::from_min_max(Pos2::new(rect.left(), bar.bottom()), rect.max);
                let since = match snap.screen {
                    Screen::Lobby => self.page_at.max(self.screen_at),
                    _ => self.screen_at,
                };
                let shown = theme::fade(self.now, since, 0.32, self.reduced);
                ui.scope_builder(
                    UiBuilder::new().max_rect(body.translate(Vec2::new(0.0, (1.0 - shown) * 10.0))),
                    |ui| {
                        ui.set_opacity(shown);
                        self.page(ui, &snap, &pal);
                    },
                );
                self.top_bar(ui, bar, &snap, &pal);
                if let Some(roll) = &self.dice {
                    look::dice_overlay(
                        ui.painter(),
                        rect,
                        &pal,
                        roll.sides,
                        roll.face,
                        (self.now - roll.started) as f32,
                        self.reduced,
                        roll.who.as_deref(),
                    );
                }
                if self.files_hovering && snap.screen == Screen::Live {
                    call::drop_hint(ui, rect, &pal);
                }
                self.toast_view(ui, rect, &snap, &pal);
            });
        if self.lock_open {
            self.lock_popover(ctx, &snap, &pal);
        }
        self.sync_talk(ctx, &snap);
        self.keys(ctx, &snap);
        self.capture(ctx);
    }

    fn raw_input_hook(&mut self, _ctx: &egui::Context, raw: &mut egui::RawInput) {
        // Screenshots show resting controls, wherever the X pointer sits.
        if self.demo {
            raw.events.retain(|e| {
                !matches!(
                    e,
                    egui::Event::PointerMoved(_)
                        | egui::Event::MouseMoved(_)
                        | egui::Event::PointerButton { .. }
                )
            });
            raw.events.push(egui::Event::PointerGone);
        }
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        self.session.shutdown();
    }
}

impl App {
    fn page(&mut self, ui: &mut egui::Ui, snap: &Snapshot, pal: &Palette) {
        match snap.screen {
            Screen::Lobby if !self.unlocked() => self.unlock_page(ui, pal),
            Screen::Lobby => match self.flow.page {
                Page::Home => self.home_page(ui, pal),
                Page::Character => self.sheet_page(ui, pal),
                Page::Settings => self.settings_page(ui, pal),
            },
            Screen::Waiting => self.waiting_page(ui, snap, pal),
            Screen::Live => self.live_page(ui, snap, pal),
            Screen::Ended => self.ended_page(ui, snap, pal),
        }
    }

    fn keys(&mut self, ctx: &egui::Context, snap: &Snapshot) {
        if ctx.wants_keyboard_input() || self.demo {
            return;
        }
        let (m, o, esc, enter) = ctx.input(|i| {
            (
                i.key_pressed(egui::Key::M),
                i.key_pressed(egui::Key::O),
                i.key_pressed(egui::Key::Escape),
                i.key_pressed(egui::Key::Enter),
            )
        });
        match snap.screen {
            Screen::Live => {
                if m {
                    self.session.set_mute(!snap.muted);
                }
                if o {
                    self.session.set_deafen(!snap.deafened);
                }
                if esc {
                    if self.lock_open {
                        self.lock_open = false;
                    } else {
                        self.tray_open = false;
                    }
                }
            }
            Screen::Lobby => {
                if self.flow.prompt.is_some() {
                    if enter {
                        if let Some(go) = self.flow.accept_prompt() {
                            self.join(go);
                        }
                    } else if esc {
                        self.flow.dismiss_prompt();
                    }
                } else if esc {
                    if self.lock_open {
                        self.lock_open = false;
                    } else if self.flow.page != Page::Home {
                        self.flow.page = Page::Home;
                    }
                }
            }
            Screen::Waiting | Screen::Ended => {
                if esc {
                    self.lock_open = false;
                }
            }
        }
    }

    fn top_bar(&mut self, ui: &mut egui::Ui, bar: Rect, snap: &Snapshot, pal: &Palette) {
        let pad = theme::scale(bar.width(), 28.0, 48.0);
        let painter = ui.painter().clone();
        let mid = bar.center().y;
        let mark =
            Rect::from_center_size(Pos2::new(bar.left() + pad + 10.0, mid), Vec2::splat(20.0));
        look::glow(&painter, mark.center(), 26.0, theme::tint(pal.ember, 70));
        look::paint_icon(&painter, mark, Icon::Spark, pal.ember_hi);
        painter.text(
            Pos2::new(mark.right() + 10.0, mid + 1.0),
            Align2::LEFT_CENTER,
            "SENDING",
            theme::display(19.0),
            pal.gold,
        );
        let mut right = bar.right() - pad;
        let lobby_home =
            snap.screen == Screen::Lobby && self.unlocked() && self.flow.page == Page::Home;
        if lobby_home {
            let gear = Rect::from_center_size(Pos2::new(right - 20.0, mid), Vec2::splat(40.0));
            if look::icon_button(ui, pal, gear, Id::new("gear"), Icon::Gear, "Settings").clicked() {
                self.open_page(Page::Settings);
            }
            right = gear.left() - 10.0;
        }
        if self.unlocked() {
            let label = "Sealed";
            let resp = look::lock_badge(ui, pal, Pos2::new(right, mid), label, self.lock_open)
                .on_hover_text("End-to-end encrypted. Click for details.");
            if resp.clicked() {
                self.lock_open = !self.lock_open;
            }
            self.lock_anchor = resp.rect;
        }
        if matches!(snap.screen, Screen::Live) {
            self.bar_title(&painter, bar, snap, pal);
        }
    }

    fn lock_popover(&mut self, ctx: &egui::Context, snap: &Snapshot, pal: &Palette) {
        let anchor = self.lock_anchor;
        let area = egui::Area::new(Id::new("lock-popover"))
            .order(egui::Order::Foreground)
            .fixed_pos(Pos2::new(anchor.right(), anchor.bottom() + 10.0))
            .pivot(Align2::RIGHT_TOP)
            .constrain(true)
            .show(ctx, |ui| {
                egui::Frame::popup(ui.style())
                    .inner_margin(egui::Margin::same(20))
                    .corner_radius(16)
                    .fill(pal.panel)
                    .show(ui, |ui| {
                        ui.set_width(340.0);
                        self.lock_details(ui, snap, pal);
                    });
            });
        let clicked_outside = ctx.input(|i| {
            i.pointer.any_pressed()
                && i.pointer
                    .interact_pos()
                    .is_some_and(|p| !area.response.rect.contains(p) && !anchor.contains(p))
        });
        if clicked_outside {
            self.lock_open = false;
        }
    }

    fn lock_details(&self, ui: &mut egui::Ui, snap: &Snapshot, pal: &Palette) {
        use egui::RichText;
        ui.horizontal(|ui| {
            let (rect, _) = ui.allocate_exact_size(Vec2::splat(26.0), egui::Sense::hover());
            look::paint_icon(ui.painter(), rect, Icon::Shield, pal.gold);
            ui.label(
                RichText::new("Sealed end to end")
                    .font(theme::display(19.0))
                    .color(pal.text),
            );
        });
        ui.add_space(4.0);
        ui.label(
            RichText::new(
                "Voice, chat, and files are encrypted between you and your friends. \
                 Nobody in between can listen in, not even a relay.",
            )
            .font(theme::ui_font(15.0))
            .color(pal.muted),
        );
        let row = |ui: &mut egui::Ui, k: &str, v: &str| {
            ui.add_space(6.0);
            ui.label(RichText::new(k).font(theme::strong(13.0)).color(pal.faint));
            ui.label(RichText::new(v).font(theme::mono(14.0)).color(pal.text));
        };
        if snap.screen == Screen::Live {
            let route = if snap.route.contains("RELAY") || snap.route.eq_ignore_ascii_case("relay")
            {
                "Through your relay. It passes sealed packets and can't read them."
            } else {
                "Straight between your computers."
            };
            ui.add_space(6.0);
            ui.label(
                RichText::new("Route")
                    .font(theme::strong(13.0))
                    .color(pal.faint),
            );
            ui.label(
                RichText::new(route)
                    .font(theme::ui_font(15.0))
                    .color(pal.text),
            );
            if !snap.safety.is_empty() {
                row(ui, "Safety number", &snap.safety);
                ui.label(
                    RichText::new(
                        "Read it aloud together. If it matches, nobody is in the middle.",
                    )
                    .font(theme::ui_font(13.5))
                    .color(pal.faint),
                );
            }
        }
        let id = if self.demo {
            "4F8A21C0".to_string()
        } else {
            self.me
                .as_ref()
                .map(|m| m.public.short())
                .unwrap_or_default()
        };
        if !id.is_empty() {
            row(ui, "Your ID", &id);
        }
        ui.add_space(8.0);
        ui.label(
            RichText::new(format!(
                "Sending {}  ·  protocol {PROTOCOL_VERSION}",
                env!("CARGO_PKG_VERSION")
            ))
            .font(theme::ui_font(13.0))
            .color(pal.faint),
        );
    }

    fn toast_view(&mut self, ui: &mut egui::Ui, rect: Rect, snap: &Snapshot, pal: &Palette) {
        let Some(toast) = &self.toast else {
            return;
        };
        let age = (self.now - toast.at) as f32;
        let life = if toast.warn { 6.5 } else { 4.5 };
        if age > life {
            self.toast = None;
            return;
        }
        let a = if self.reduced {
            1.0
        } else {
            theme::ease_out((age / 0.2).min(1.0))
                * (1.0 - ((age - (life - 0.4)) / 0.4).clamp(0.0, 1.0))
        };
        let mut painter = ui.painter().clone().with_layer_id(egui::LayerId::new(
            egui::Order::Foreground,
            Id::new("toast"),
        ));
        painter.set_opacity(a);
        let font = theme::strong(15.0);
        let max_w = (rect.width() - 120.0).min(640.0);
        let galley = painter.layout(toast.text.clone(), font, pal.text, max_w - 64.0);
        let size = Vec2::new(galley.size().x + 64.0, galley.size().y + 24.0);
        let lift = if snap.screen == Screen::Live {
            132.0
        } else {
            34.0
        };
        let center = Pos2::new(
            rect.center().x,
            rect.bottom() - lift - size.y * 0.5 + (1.0 - a) * 8.0,
        );
        let card = Rect::from_center_size(center, size);
        look::surface(&painter, card, pal, size.y.min(26.0), 0.6);
        let icon_rect = Rect::from_center_size(
            Pos2::new(card.left() + 24.0, card.center().y),
            Vec2::splat(18.0),
        );
        let (icon, color) = if toast.warn {
            (Icon::Shield, pal.danger)
        } else {
            (Icon::Check, pal.gold)
        };
        look::paint_icon(&painter, icon_rect, icon, color);
        painter.galley(
            Pos2::new(card.left() + 42.0, card.top() + 12.0),
            galley,
            pal.text,
        );
    }
}

/// Section label used across pages.
fn kicker(painter: &egui::Painter, pos: Pos2, text: &str, pal: &Palette) -> Rect {
    painter.text(pos, Align2::LEFT_TOP, text, theme::strong(13.0), pal.gold)
}

/// A friend's mark when all we have is their name.
fn friend_look(name: &str) -> (u8, [u8; 3]) {
    let sigil = hero::mark_for(name);
    let class = Class::ALL[sigil as usize % Class::ALL.len()];
    (sigil, hero::class_ink(class))
}

/// Text field with the window's padding and font.
fn field(
    ui: &mut egui::Ui,
    rect: Rect,
    text: &mut String,
    hint: &str,
    size: f32,
) -> egui::Response {
    ui.put(
        rect,
        egui::TextEdit::singleline(text)
            .hint_text(hint)
            .font(theme::strong(size))
            .margin(egui::Margin::symmetric(
                14,
                ((rect.height() - size * 1.3) * 0.5).max(4.0) as i8,
            ))
            .desired_width(rect.width()),
    )
}
