//! `--shots DIR`: draw every major screen from made-up data and save each
//! as a PNG. Touches no identity, network, or audio.

use super::quest::{GearFor, Role, Stage};
use super::{App, DiceShow, MeView, TrayTab};
use crate::flow::{Friend, Go, Page, Prompt};
use crate::quest::data::Library;
use crate::quest::engine::{scale, Act, FightState, Move, Phase, Run, Seat};
use crate::quest::kit::{Profile, NO_CHOICE};
use crate::quest::table::{Line, Table, Tone};
use crate::session::{Snapshot, Transfer};
use crate::state::{self, Screen};
use crate::theme;
use sending::hero::{self, Ancestry, Class};
use std::time::Duration;

/// Seconds a staged shot settles before it is taken: page fades, voice
/// glows, and hover heat all finish well inside this.
const SETTLE: f64 = 0.7;

fn demo_hero() -> MeView {
    MeView {
        name: "Thalia".into(),
        line: "Elf Wizard".into(),
        level: 4,
        frac: 0.62,
        xp: "848 / 1000 XP".into(),
        sigil: Class::Wizard.index() as u8,
        ink: hero::class_ink(Class::Wizard),
        made: true,
        class: Some(Class::Wizard),
        race: Some(hero::Ancestry::Elf),
    }
}

fn demo_friends() -> Vec<Friend> {
    let now = super::home::shot_now();
    let friend = |name: &str, ago: Option<u64>| Friend {
        name: name.into(),
        seen: ago.map(|a| now - a),
    };
    vec![
        friend("Mira", Some(2 * 3600)),
        friend("Torin", Some(26 * 3600)),
        friend("Vesper", Some(3 * 86_400)),
        friend("Orrin", Some(15 * 86_400)),
        friend("Kael", None),
    ]
}

fn face(name: &str, subtitle: &str, class: Class, meter: f32, me: bool) -> state::Face {
    state::Face {
        name: name.into(),
        subtitle: subtitle.into(),
        meter,
        me,
        sigil: class.index() as u8,
        ink: hero::class_ink(class),
    }
}

fn mock_call() -> Snapshot {
    Snapshot {
        screen: Screen::Live,
        with: "Mira".into(),
        hosting: true,
        ptt: false,
        echo: true,
        denoise: true,
        agc: true,
        elapsed: Duration::from_secs(42 * 60 + 17),
        route: "direct".into(),
        safety: "4821 9033 7712 0048".into(),
        faces: vec![
            face(
                "Thalia",
                "Elf Wizard 4 (Apprentice)",
                Class::Wizard,
                0.0,
                true,
            ),
            face(
                "Mira",
                "Half-Elf Bard 5 (Troubadour)",
                Class::Bard,
                0.86,
                false,
            ),
            face(
                "Torin",
                "Dwarf Fighter 3 (Recruit)",
                Class::Fighter,
                0.04,
                false,
            ),
            face("Vesper", "", Class::Rogue, 0.0, false),
            face(
                "Orrin",
                "Human Cleric 6 (Curate)",
                Class::Cleric,
                0.0,
                false,
            ),
        ],
        chat: vec![
            "Torin rolls 1d20: 9.".into(),
            "Mira rolls 1d20: 14.".into(),
            "Thalia rolls 1d8: 6.".into(),
        ],
        transfers: vec![Transfer {
            name: "dungeon-map.png".into(),
            outgoing: false,
            done: 0.64,
            words: "1.2 MB of 1.9 MB".into(),
        }],
        ..Default::default()
    }
}

pub(super) fn seed(app: &mut App) {
    app.hero = demo_hero();
    app.draft.name = "Thalia".into();
    app.draft.ancestry = Ancestry::ALL
        .into_iter()
        .find(|a| a.name() == "Elf")
        .unwrap_or(app.draft.ancestry);
    app.draft.class = Class::Wizard;
    app.draft.sigil = Class::Wizard.index() as u8;
    app.draft.ink = hero::class_ink(Class::Wizard);
    app.draft.editing = true;
    app.friends = demo_friends();
    app.contacts = app.friends.iter().map(|f| f.name.clone()).collect();
    app.inputs = vec!["MacBook Pro Microphone".into(), "Shure MV7".into()];
    app.outputs = vec!["MacBook Pro Speakers".into(), "AirPods Pro".into()];
    app.settings.input = Some("Shure MV7".into());
    app.devices_loaded = true;
    app.relay = "relay.example.com:7601".into();
    app.save_folder.clear();
}

/// The quest panel is tall, so its shots get a taller window.
fn shot_size(name: &str) -> [f32; 2] {
    if name.ends_with("900x600") {
        theme::WINDOW_MIN
    } else if name.starts_with("quest-") {
        [theme::WINDOW[0], 1000.0]
    } else {
        theme::WINDOW
    }
}

fn line(text: &str, tone: Tone) -> Line {
    Line {
        text: text.into(),
        tone,
    }
}

/// Four friends at the cave mouth.
fn quest_run(lib: &Library, id: &str) -> Option<Run> {
    let quest = lib.quest(id)?;
    let class = |name: &str| Class::ALL.into_iter().find(|c| c.name() == name);
    let race = |name: &str| Ancestry::ALL.into_iter().find(|a| a.name() == name);
    let seat = |id: u32, name: &str, c: &str, r: &str, level: u32, gear: u8| {
        Seat::new(id, Profile::new(name, class(c), race(r), level), gear)
    };
    let mut run = Run::new(
        0x51CA_DE01,
        quest,
        0x600D_5EED,
        seat(1, "Thalia", "Wizard", "Elf", 4, 1),
    );
    for s in [
        seat(2, "Torin", "Fighter", "Dwarf", 5, 0),
        seat(3, "Mira", "Rogue", "Halfling", 3, 2),
        seat(4, "Vesper", "Druid", "Human", 4, 0),
    ] {
        run.join(s).ok()?;
    }
    Some(run)
}

impl App {
    fn stage_quest(&mut self, name: &str) {
        self.quest.ui.stage = Stage::Menu;
        self.quest.ui.gear = 1;
        self.quest.ui.paid = None;
        self.quest.table = Table::new(1);
        let start = "goblin_cave";
        match name {
            "quest-menu" => return,
            "quest-gear" => {
                self.quest.ui.stage = Stage::Gear(GearFor::Start(start.into()));
                return;
            }
            _ => {}
        }
        let Some(mut run) = quest_run(&self.quest.lib, start) else {
            return;
        };
        let lines = match name {
            "quest-scene" => {
                run.phase = Phase::Scene {
                    scene: 1,
                    votes: vec![NO_CHOICE, 0, 0, 1],
                };
                run.steps = 1;
                vec![
                    line(
                        "Torin tries stealth: d20 14 +3 = 17 against 12. Success.",
                        Tone::Roll,
                    ),
                    line(
                        "You slip past the sentry, and the smell of cheese hits like a wall.",
                        Tone::Story,
                    ),
                ]
            }
            "quest-check" => {
                run.phase = Phase::Check {
                    scene: 1,
                    choice: 1,
                    roller: 0,
                };
                run.steps = 1;
                vec![line(
                    "The party chooses: Challenge the throne to a riddle contest.",
                    Tone::Plain,
                )]
            }
            "quest-fight" => {
                let monster = self.quest.lib.monster("goblin_boss");
                let hp = monster.map_or(30, |m| scale(m, 4, 4).hp * 6 / 10);
                run.seats[2].hp = 5;
                run.seats[1].hp -= 6;
                run.phase = Phase::Fight(Box::new(FightState {
                    monster: "goblin_boss".into(),
                    level: 4,
                    party: 4,
                    hp,
                    round: 2,
                    intent: 1,
                    target: 2,
                    ward: 0,
                    braced: false,
                    stunned: false,
                    acts: vec![
                        Act(0, 0),
                        Act::new(Move::Attack, 0),
                        Act(0, 0),
                        Act::new(Move::Defend, 0),
                    ],
                    from: (0, 3, true),
                }));
                run.steps = 2;
                vec![
                    line(
                        "Torin lands a CRITICAL hit with their warhammer (d20: 20) for 19!",
                        Tone::Good,
                    ),
                    line(
                        "Mira dodges, but the Goblin Boss clips her for 7.",
                        Tone::Bad,
                    ),
                ]
            }
            _ => {
                run.phase = Phase::Epilogue {
                    e: 0,
                    s: 3,
                    c: 1,
                    p: true,
                    d: false,
                };
                run.steps = 4;
                run.passed = 4;
                run.seats[0].n20 = 1;
                Vec::new()
            }
        };
        self.quest.table = Table::stage(1, run, Role::Host, lines);
    }

    fn shot_name(&self) -> Option<&'static str> {
        let shot = self.shot.as_ref()?;
        theme::SHOTS.get(shot.index).copied()
    }

    /// True while the settings shot of the open drawer is being staged.
    pub(super) fn shot_wants_advanced(&self) -> bool {
        self.shot_name() == Some("settings-advanced")
    }

    pub(super) fn stage_shot(&mut self, ctx: &egui::Context) {
        let Some(shot) = &self.shot else {
            return;
        };
        if self.staged == Some(shot.index) {
            return;
        }
        let index = shot.index;
        let Some(name) = theme::SHOTS.get(index).copied() else {
            return;
        };
        self.staged = Some(index);
        let now = self.now;
        if let Some(shot) = self.shot.as_mut() {
            shot.since = now;
        }
        let [w, h] = shot_size(name);
        ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(egui::vec2(w, h)));

        self.force = None;
        self.flow.page = Page::Home;
        self.flow.prompt = None;
        self.flow.last = None;
        self.flow.went_live = false;
        self.tray_open = false;
        self.tray_tab = TrayTab::Dice;
        self.advanced_open = false;
        self.lock_open = false;
        self.dice = None;
        self.toast = None;
        self.invite = None;
        self.hero = demo_hero();
        self.friends = demo_friends();
        match name {
            "home-empty" => {
                self.hero = MeView::blank();
                self.friends.clear();
            }
            "invite" => {
                self.flow.prompt = Some(Prompt {
                    code: "sending:demo".into(),
                    from: Some("Mira".into()),
                });
            }
            "character" => self.flow.page = Page::Character,
            "party-open" => {
                self.flow.last = Some(Go::Host);
                self.force = Some(Snapshot {
                    screen: Screen::Waiting,
                    elapsed: Duration::from_secs(42),
                    tech: "Listening on UDP 7600. Router port opened. Reachable at 192.168.1.20 and 203.0.113.7."
                        .into(),
                    ..Default::default()
                });
            }
            "joining" => {
                self.flow.last = Some(Go::Join("Mira".into()));
                self.force = Some(Snapshot {
                    screen: Screen::Waiting,
                    detail: "Opening a sealed line to Mira…".into(),
                    elapsed: Duration::from_secs(3),
                    ..Default::default()
                });
            }
            "call" | "call-900x600" => {
                self.flow.went_live = true;
                self.force = Some(mock_call());
            }
            "call-tray" => {
                self.flow.went_live = true;
                self.force = Some(mock_call());
                self.tray_open = true;
            }
            "dice" => {
                self.flow.went_live = true;
                self.force = Some(mock_call());
                self.dice = Some(DiceShow {
                    sides: 20,
                    face: 17,
                    started: now + SETTLE - 1.35,
                    who: None,
                });
            }
            name if name.starts_with("quest-") => {
                self.flow.went_live = true;
                self.force = Some(mock_call());
                self.tray_open = true;
                self.tray_tab = TrayTab::Quest;
                self.stage_quest(name);
            }
            "ended" => {
                self.flow.went_live = true;
                self.force = Some(Snapshot {
                    screen: Screen::Ended,
                    detail:
                        "You spent 42 minutes at the table with Mira, Torin, Vesper, and Orrin."
                            .into(),
                    note: "+430 XP".into(),
                    ..Default::default()
                });
            }
            "settings" => self.flow.page = Page::Settings,
            "settings-advanced" => {
                self.flow.page = Page::Settings;
                self.advanced_open = true;
            }
            _ => {}
        }
        let screen = self
            .force
            .as_ref()
            .map(|s| s.screen)
            .unwrap_or(Screen::Lobby);
        self.last_screen = screen;
        self.last_page = self.flow.page;
        self.had_prompt = self.flow.prompt.is_some();
        self.screen_at = -10.0;
        self.page_at = -10.0;
        self.prompt_at = -10.0;
    }

    pub(super) fn capture(&mut self, ctx: &egui::Context) {
        let now = self.now;
        let Some(shot) = &mut self.shot else {
            return;
        };
        shot.frames = shot.frames.saturating_add(1);
        if shot.done || shot.frames > 4000 {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            return;
        }
        let found = ctx.input(|i| {
            i.events.iter().find_map(|event| match event {
                egui::Event::Screenshot {
                    image, user_data, ..
                } => {
                    let name = user_data
                        .data
                        .as_ref()
                        .and_then(|data| data.downcast_ref::<String>())
                        .cloned()?;
                    Some((name, image.clone()))
                }
                _ => None,
            })
        });
        if let Some((name, image)) = found {
            let dark = crate::png::mean_luma(&image);
            if (dark < 8.0 || image.size[0] < 32) && shot.retries < 8 {
                shot.retries = shot.retries.saturating_add(1);
                shot.armed = false;
                shot.since = now;
            } else {
                let path = shot.dir.join(format!("{name}.png"));
                match crate::png::write(&path, &image) {
                    Ok(()) => eprintln!(
                        "shot {name} {}x{} luma {dark:.1}",
                        image.size[0], image.size[1]
                    ),
                    Err(err) => eprintln!("shot {name} failed: {err}"),
                }
                shot.index = shot.index.saturating_add(1);
                shot.armed = false;
                shot.retries = 0;
                self.staged = None;
                if shot.index >= theme::SHOTS.len() {
                    shot.done = true;
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                    return;
                }
            }
        }
        let shot = match self.shot.as_mut() {
            Some(s) => s,
            None => return,
        };
        let want = theme::SHOTS
            .get(shot.index)
            .map_or(theme::WINDOW, |n| shot_size(n));
        let size = ctx.content_rect().size();
        let sized = (size.x - want[0]).abs() < 1.5 && (size.y - want[1]).abs() < 1.5;
        if !sized {
            shot.since = now;
        }
        if !shot.armed && self.staged == Some(shot.index) && now - shot.since >= SETTLE {
            let name = theme::SHOTS[shot.index].to_string();
            ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot(egui::UserData::new(name)));
            shot.armed = true;
        }
        ctx.request_repaint();
    }
}
