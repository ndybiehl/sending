//! The Quest tab: pick a quest, pick gear, then play it with whoever is on
//! the call. The rules live in [`crate::quest`]; this file moves messages
//! between that table and the call, and draws the choosing screens.

use super::quest_play;
use super::quest_ui::{self, CardText, Page};
use super::{App, DiceShow, TrayTab};
use crate::character::{self, Paid};
use crate::look::{self, Tone};
pub(super) use crate::quest::data::Library;
use crate::quest::engine::{Action, Seat};
use crate::quest::kit::{gear_index, gear_list, kit, Passive, Profile, Sheet};
use crate::quest::rng::fresh_seed;
pub(super) use crate::quest::table::Role;
use crate::quest::table::{Line, Table};
use crate::quest::wire::Hello;
use crate::state::Screen;
use crate::theme::{self, Palette};
use egui::{Id, Rect, ScrollArea, UiBuilder, Vec2};
use sending::cue::Cue;

/// What a hero is about to join or start.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum GearFor {
    Start(String),
    Join(u32),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Stage {
    Menu,
    Gear(GearFor),
}

/// What a click asked for. The tab applies it once drawing is done.
pub(super) enum Do {
    Pick(GearFor),
    Gear(u8),
    Go(GearFor),
    Back,
    Act(Action),
    Leave,
    Close,
    ClearNotice,
}

/// State that belongs to the window, not to the game.
pub(super) struct QuestUi {
    pub stage: Stage,
    pub gear: u8,
    /// A fight move waiting for a target.
    pub aiming: Option<crate::quest::engine::Move>,
    /// Call on the class talent for the next roll.
    pub talent: bool,
    pub paid: Option<Paid>,
    /// When "leave" was first tapped; a second tap soon after means it.
    pub sure: Option<f64>,
    told: Vec<u32>,
}

pub(super) struct QuestState {
    pub lib: Library,
    pub table: Table,
    pub ui: QuestUi,
}

impl QuestState {
    pub fn new(lib: Library) -> Self {
        let me = (fresh_seed() as u32) | 1;
        QuestState {
            lib,
            table: Table::new(me),
            ui: QuestUi {
                stage: Stage::Menu,
                gear: 0,
                aiming: None,
                talent: false,
                paid: None,
                sure: None,
                told: Vec::new(),
            },
        }
    }
}

/// What every quest screen is drawn from.
pub(super) struct Cx<'a> {
    pub lib: &'a Library,
    pub run: &'a crate::quest::engine::Run,
    pub me: Option<usize>,
    pub leader: bool,
    pub lines: &'a [Line],
    pub pal: &'a Palette,
    pub now: f64,
    pub made: bool,
}

impl App {
    pub(super) fn quest_library(&self) -> Library {
        let mut lib = Library::builtin();
        if let Some(home) = &self.home {
            let _ = lib.add_folder(&home.dir.join("quests"));
        }
        lib
    }

    fn quest_hello(&self, gear: u8) -> Hello {
        let profile = Profile::new(
            &self.shown_name(),
            self.hero.class,
            self.hero.race,
            self.hero.level,
        );
        let gear = gear.min(gear_list(profile.class()).len().saturating_sub(1) as u8);
        Hello { profile, gear }
    }

    fn remembered_gear(&self) -> u8 {
        let class = self.hero.class;
        self.settings
            .quest_gear
            .as_deref()
            .map_or(0, |key| gear_index(class, key))
    }

    /// Move quest messages between the table and the call. Runs every frame.
    pub(super) fn quest_pump(&mut self, snap: &crate::session::Snapshot) {
        if self.demo {
            return;
        }
        let now = self.now;
        let inbox = self.session.take_game();
        if snap.screen != Screen::Live {
            if self.quest.table.role() != Role::Idle {
                let reward = self.quest.table.leave(&self.quest.lib, now);
                self.quest_pay(reward.map(|r| r.xp));
            }
            let _ = self.quest.table.take_outbox();
            return;
        }
        for text in inbox {
            self.quest.table.receive(&self.quest.lib, now, &text);
        }
        self.quest.table.tick(&self.quest.lib, now);
        for text in self.quest.table.take_outbox() {
            self.session.send_game(text);
        }
        self.quest_dice();
        if let Some(reward) = self.quest.table.take_reward() {
            self.quest_pay(Some(reward.xp));
        }
        self.quest_invites();
    }

    fn quest_dice(&mut self) {
        let rolls = self.quest.table.take_rolls();
        let mine = self.quest.table.my_seat();
        for roll in rolls {
            let me = mine == Some(usize::from(roll.seat));
            if !(me || roll.check) {
                continue;
            }
            let who = if me {
                None
            } else {
                self.quest
                    .table
                    .run()
                    .and_then(|r| r.seats.get(usize::from(roll.seat)))
                    .map(|s| s.profile.name.clone())
            };
            self.dice = Some(DiceShow {
                sides: 20,
                face: u32::from(roll.die),
                started: self.now,
                who,
            });
        }
    }

    fn quest_pay(&mut self, xp: Option<u32>) {
        let Some(xp) = xp.filter(|x| *x > 0) else {
            return;
        };
        let paid = self.home.as_ref().and_then(|h| character::award_xp(h, xp));
        match paid {
            Some(p) => {
                self.refresh_hero();
                let leveled = p.new_level > p.old_level;
                let text = if leveled {
                    format!("Quest done. +{xp} XP. Level {}!", p.new_level)
                } else {
                    format!("Quest done. +{xp} XP.")
                };
                self.say(text, false);
                if self.settings.cues {
                    sending::cue::play(if leveled { Cue::Level } else { Cue::Dice });
                }
                self.quest.ui.paid = Some(p);
            }
            None => self.quest.ui.paid = None,
        }
    }

    fn quest_invites(&mut self) {
        if self.quest.table.role() != Role::Idle {
            return;
        }
        let fresh = self
            .quest
            .table
            .invites()
            .iter()
            .find(|i| i.playable && !self.quest.ui.told.contains(&i.game))
            .cloned();
        if let Some(inv) = fresh {
            self.quest.ui.told.push(inv.game);
            self.say(
                format!(
                    "{} is starting {}. Open the Quest tab to join.",
                    inv.leader, inv.title
                ),
                false,
            );
            self.tray_open = true;
            self.tray_tab = TrayTab::Quest;
            self.quest.ui.stage = Stage::Menu;
            if self.settings.cues {
                sending::cue::play(Cue::Offer);
            }
        }
    }

    pub(super) fn quest_tab(&mut self, ui: &mut egui::Ui, body: Rect, pal: &Palette) {
        let run = self.quest.table.run().cloned();
        let lines: Vec<Line> = self.quest.table.journal().cloned().collect();
        let invites = self.quest.table.invites().to_vec();
        let notice = self.quest.table.notice().to_string();
        let role = self.quest.table.role();
        let me = self.quest.table.my_seat();
        let leader = self.quest.table.is_leader();
        let now = self.now;
        let joining = self.quest.table.joining();
        let stage = self.quest.ui.stage.clone();
        let hello = self.quest_hello(self.quest.ui.gear);
        let made = self.hero.made;
        let key = quest_play::scroll_key(run.as_ref(), &stage, role);
        let mut out: Option<Do> = None;
        let lib = &self.quest.lib;
        let qui = &mut self.quest.ui;
        ui.scope_builder(UiBuilder::new().max_rect(body), |ui| {
            ScrollArea::vertical()
                .id_salt(("quest-scroll", key))
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    let mut page = Page::begin(ui);
                    if !notice.is_empty() {
                        out = out
                            .take()
                            .or(quest_play::notice(ui, &mut page, &notice, pal));
                    }
                    let picked = match (&run, role) {
                        (Some(run), role) if role != Role::Idle => {
                            let cx = Cx {
                                lib,
                                run,
                                me,
                                leader,
                                lines: &lines,
                                pal,
                                now,
                                made,
                            };
                            quest_play::play(ui, &mut page, &cx, qui)
                        }
                        (None, role) if role != Role::Idle => {
                            quest_play::taking_a_seat(ui, &mut page, joining, pal)
                        }
                        _ => match &stage {
                            Stage::Menu => menu(ui, &mut page, lib, &invites, made, pal),
                            Stage::Gear(target) => gear_screen(
                                ui, &mut page, lib, &hello, qui.gear, target, &invites, pal,
                            ),
                        },
                    };
                    out = out.take().or(picked);
                    page.finish(ui);
                });
        });
        if let Some(todo) = out {
            self.quest_do(todo);
        }
    }

    fn quest_do(&mut self, todo: Do) {
        let now = self.now;
        match todo {
            Do::Pick(target) => {
                self.quest.ui.gear = self.remembered_gear();
                self.quest.ui.stage = Stage::Gear(target);
            }
            Do::Gear(i) => {
                self.quest.ui.gear = i;
                let class = self.hero.class;
                if let Some(g) = gear_list(class).get(usize::from(i)) {
                    self.settings.quest_gear = Some(g.key.to_string());
                    self.persist();
                }
            }
            Do::Back => self.quest.ui.stage = Stage::Menu,
            Do::Go(target) => {
                let hello = self.quest_hello(self.quest.ui.gear);
                let ok = match target {
                    GearFor::Start(id) => {
                        self.quest
                            .table
                            .start(&self.quest.lib, &id, hello, fresh_seed(), now)
                    }
                    GearFor::Join(game) => self.quest.table.accept(now, game, hello),
                };
                if ok {
                    self.quest.ui.paid = None;
                    self.quest.ui.aiming = None;
                    self.quest.ui.talent = false;
                } else {
                    self.say("That quest is no longer open.", true);
                    self.quest.ui.stage = Stage::Menu;
                }
            }
            Do::Act(action) => {
                self.quest.ui.aiming = None;
                self.quest.ui.talent = false;
                if let Err(why) = self.quest.table.act(&self.quest.lib, now, action) {
                    self.say(format!("Not now ({why:?})."), true);
                }
            }
            Do::Leave | Do::Close => {
                self.quest.ui.sure = None;
                let reward = self.quest.table.leave(&self.quest.lib, now);
                self.quest_pay(reward.map(|r| r.xp));
                self.quest.ui.stage = Stage::Menu;
                self.quest.ui.aiming = None;
            }
            Do::ClearNotice => self.quest.table.clear_notice(),
        }
    }
}

fn menu(
    ui: &mut egui::Ui,
    page: &mut Page,
    lib: &Library,
    invites: &[crate::quest::table::Invite],
    made: bool,
    pal: &Palette,
) -> Option<Do> {
    let mut out = None;
    page.kicker("Quest", pal);
    page.title("A short adventure", 24.0, pal);
    page.text(
        "A Dungeon Master that lives in this app tells the story. Everyone on the call is the party. \
         About 10 to 20 minutes.",
        theme::ui_font(14.0),
        pal.muted,
    );
    page.gap(12.0);
    if !made {
        page.text(
            "No hero yet, so you will play a plain adventurer. Make one on the home page to bring \
             your class, race and level.",
            theme::ui_font(13.0),
            pal.faint,
        );
        page.gap(10.0);
    }
    if !invites.is_empty() {
        page.kicker("Open at this table", pal);
        for inv in invites {
            let party = format!(
                "{} adventurer{} so far",
                inv.seats,
                if inv.seats == 1 { "" } else { "s" }
            );
            let tag = if inv.playable {
                ("Join".to_string(), pal.ember_hi)
            } else {
                ("Different version".to_string(), pal.danger)
            };
            let title = format!("{} is running {}", inv.leader, inv.title);
            let tags = [tag];
            let card = CardText {
                title: &title,
                body: &party,
                tags: &tags,
            };
            if quest_ui::text_card(
                ui,
                pal,
                page,
                Id::new(("quest-invite", inv.game)),
                &card,
                inv.playable,
                inv.playable,
            ) {
                out = Some(Do::Pick(GearFor::Join(inv.game)));
            }
        }
        page.gap(6.0);
    }
    page.kicker("Start one", pal);
    if quest_ui::wide(
        ui,
        pal,
        page,
        "surprise",
        "Surprise me",
        Some(look::Icon::Dice),
        Tone::Primary,
        44.0,
    ) && !lib.quests.is_empty()
    {
        let pick = (fresh_seed() % lib.quests.len() as u64) as usize;
        out = Some(Do::Pick(GearFor::Start(lib.quests[pick].id.clone())));
    }
    for q in &lib.quests {
        let tags = [(format!("{} scenes", q.scenes.len()), pal.gold_dim)];
        let blurb = quest_ui::plain(&q.blurb);
        let card = CardText {
            title: &q.title,
            body: &blurb,
            tags: &tags,
        };
        if quest_ui::text_card(
            ui,
            pal,
            page,
            Id::new(("quest-card", &q.id)),
            &card,
            false,
            true,
        ) {
            out = Some(Do::Pick(GearFor::Start(q.id.clone())));
        }
    }
    out
}

#[allow(clippy::too_many_arguments)]
fn gear_screen(
    ui: &mut egui::Ui,
    page: &mut Page,
    lib: &Library,
    hello: &Hello,
    gear: u8,
    target: &GearFor,
    invites: &[crate::quest::table::Invite],
    pal: &Palette,
) -> Option<Do> {
    let mut out = None;
    let (title, go) = match target {
        GearFor::Start(id) => (
            lib.quest(id)
                .map_or("A quest".to_string(), |q| q.title.clone()),
            "Gather the party",
        ),
        GearFor::Join(game) => (
            invites
                .iter()
                .find(|i| i.game == *game)
                .map_or("a quest".to_string(), |i| {
                    format!("{}'s {}", i.leader, i.title)
                }),
            "Join the party",
        ),
    };
    let back = page.row(30.0);
    if look::button_at(
        ui,
        pal,
        egui::Rect::from_min_size(back.min, Vec2::new(86.0, 30.0)),
        Id::new("quest-back"),
        "Back",
        Some(look::Icon::Back),
        Tone::Ghost,
    )
    .clicked()
    {
        out = Some(Do::Back);
    }
    page.gap(6.0);
    page.kicker("Pick your gear", pal);
    page.title(&title, 22.0, pal);

    let profile = &hello.profile;
    let class = profile.class();
    let sheet = Sheet::new(profile, gear);
    let seat = Seat::new(0, profile.clone(), gear);
    let hero_h = 64.0;
    let rect = page.row(hero_h);
    page.gap(10.0);
    quest_ui::party_row(&page.painter, rect, &seat, pal, None);
    let stats = format!(
        "HP {}   Armor {}   Attack +{}   Damage d{}",
        sheet.max_hp,
        sheet.ac,
        sheet.attack,
        sheet.weapon_die()
    );
    page.text(&stats, theme::strong(13.5), pal.text);
    page.gap(6.0);
    let k = kit(class);
    page.text(k.blurb, theme::ui_font(13.5), pal.faint);
    page.gap(6.0);
    let skills: Vec<&str> = k.skills.iter().map(|s| s.name()).collect();
    page.text(
        &format!("Skills: {}.", skills.join(", ")),
        theme::ui_font(13.5),
        pal.muted,
    );
    page.gap(3.0);
    page.text(
        &format!("{} (once per quest): {}", k.ability.name, k.ability.blurb),
        theme::ui_font(13.5),
        pal.muted,
    );
    page.gap(3.0);
    let passive = Passive::of(profile.race());
    if passive != Passive::None {
        page.text(
            &format!("{}: {}", passive.name(), passive.blurb()),
            theme::ui_font(13.5),
            pal.muted,
        );
    }
    page.gap(12.0);
    for (i, g) in gear_list(class).iter().enumerate() {
        let card = CardText {
            title: g.name,
            body: g.blurb,
            tags: &[],
        };
        if quest_ui::text_card(
            ui,
            pal,
            page,
            Id::new(("quest-gear", i)),
            &card,
            i == usize::from(gear),
            true,
        ) {
            out = Some(Do::Gear(i as u8));
        }
    }
    page.gap(4.0);
    if quest_ui::wide(
        ui,
        pal,
        page,
        "go",
        go,
        Some(look::Icon::Spark),
        Tone::Primary,
        48.0,
    ) {
        out = Some(Do::Go(target.clone()));
    }
    out
}
