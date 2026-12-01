//! The rules of a quest, with no window and no network. A [`Run`] is the
//! whole shared state. The host feeds it [`Action`]s from every player and
//! sends the result to the table; nobody else changes it. Dice come from a
//! seeded [`Rng`], so the same seed and the same choices always play out the
//! same way.

use super::data::{Choice, End, Fight, Library, Monster, MoveKind, Outcome, Quest};
use super::flavor::Flavor;
use super::kit::{Fx, GearFx, Passive, Profile, Sheet, Skill, NO_CHOICE};
use super::rng::Rng;
use serde::{Deserialize, Serialize};

pub const MAX_SEATS: usize = 6;
/// Every hero starts with one healing potion.
pub const START_POTIONS: u8 = 1;
const NONE: u8 = NO_CHOICE;

const F_ABILITY: u8 = 1;
const F_REROLL: u8 = 2;
const F_RELENTLESS: u8 = 4;
const F_GONE: u8 = 8;
const F_GUARD: u8 = 16;

/// Beat flags on a roll.
pub const B_HIT: u8 = 1;
pub const B_CRIT: u8 = 2;
pub const B_FUMBLE: u8 = 4;
pub const B_ADVANTAGE: u8 = 8;
pub const B_ABILITY: u8 = 16;
pub const B_REROLL: u8 = 32;
pub const B_LUCKY: u8 = 64;

/// What a hero does on their turn in a fight.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Move {
    Attack,
    Ability,
    Defend,
    Tend,
    Potion,
}

impl Move {
    pub fn code(self) -> u8 {
        match self {
            Move::Attack => 1,
            Move::Ability => 2,
            Move::Defend => 3,
            Move::Tend => 4,
            Move::Potion => 5,
        }
    }

    pub fn from_code(c: u8) -> Option<Move> {
        match c {
            1 => Some(Move::Attack),
            2 => Some(Move::Ability),
            3 => Some(Move::Defend),
            4 => Some(Move::Tend),
            5 => Some(Move::Potion),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Act(pub u8, pub u8);

impl Act {
    const IDLE: Act = Act(0, 0);

    pub fn new(m: Move, target: u8) -> Act {
        Act(m.code(), target)
    }

    pub fn kind(self) -> Option<Move> {
        Move::from_code(self.0)
    }

    pub fn target(self) -> u8 {
        self.1
    }
}

/// What a player may ask for. The host decides whether it is allowed.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Action {
    /// Leader: gather is over, begin the adventure.
    #[serde(rename = "b")]
    Begin,
    /// Vote for a choice in the current scene.
    #[serde(rename = "v")]
    Vote(u8),
    /// Leader: decide now with the votes so far.
    #[serde(rename = "k")]
    Lock,
    /// The roller throws the d20, optionally calling on their ability.
    #[serde(rename = "r")]
    Roll(bool),
    /// A fight action: move code and target seat.
    #[serde(rename = "d")]
    Do(u8, u8),
    /// Leader: stop waiting for anyone who has not answered.
    #[serde(rename = "h")]
    Hurry,
    /// Leader: call the whole quest off.
    #[serde(rename = "x")]
    Retreat,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reject {
    Phase,
    Seat,
    NotLeader,
    Invalid,
    Full,
    Quest,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Seat {
    #[serde(rename = "i")]
    pub id: u32,
    #[serde(rename = "p")]
    pub profile: Profile,
    #[serde(rename = "g")]
    pub gear: u8,
    #[serde(rename = "h")]
    pub hp: i32,
    #[serde(rename = "f", default, skip_serializing_if = "is_zero")]
    pub flags: u8,
    #[serde(rename = "q")]
    pub potions: u8,
    #[serde(rename = "n", default, skip_serializing_if = "is_zero")]
    pub n20: u8,
    #[serde(rename = "s", default, skip_serializing_if = "is_zero_u16")]
    pub seq: u16,
}

fn is_zero(n: &u8) -> bool {
    *n == 0
}

fn is_zero_u16(n: &u16) -> bool {
    *n == 0
}

impl Seat {
    pub fn new(id: u32, profile: Profile, gear: u8) -> Seat {
        let profile = profile.sanitized();
        let mut seat = Seat {
            id,
            profile,
            gear,
            hp: 1,
            flags: 0,
            potions: START_POTIONS,
            n20: 0,
            seq: 0,
        };
        seat.hp = seat.sheet().max_hp;
        seat
    }

    pub fn sheet(&self) -> Sheet {
        Sheet::new(&self.profile, self.gear)
    }

    /// Like [`Seat::sheet`], for a seat that has not been checked yet.
    pub fn sheet_checked(&self) -> Option<Sheet> {
        (self.gear <= 2).then(|| self.sheet())
    }

    pub fn gone(&self) -> bool {
        self.flags & F_GONE != 0
    }

    pub fn standing(&self) -> bool {
        self.hp > 0 && !self.gone()
    }

    pub fn ability_used(&self) -> bool {
        self.flags & F_ABILITY != 0
    }

    pub fn reroll_used(&self) -> bool {
        self.flags & F_REROLL != 0
    }

    pub fn guarding(&self) -> bool {
        self.flags & F_GUARD != 0
    }

    pub fn relentless_used(&self) -> bool {
        self.flags & F_RELENTLESS != 0
    }

    fn set(&mut self, flag: u8, on: bool) {
        if on {
            self.flags |= flag;
        } else {
            self.flags &= !flag;
        }
    }
}

/// One thing that happened. Beats carry numbers only; the Dungeon Master
/// (see [`crate::quest::dm`]) turns them into sentences.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "x")]
pub enum Beat {
    /// The party settled on a choice.
    #[serde(rename = "p")]
    Pick {
        s: u8,
        c: u8,
    },
    /// A skill check. `d` is the d20 face that counted.
    #[serde(rename = "r")]
    Check {
        w: u8,
        k: u8,
        d: u8,
        m: i16,
        dc: i16,
        ok: bool,
        f: u8,
    },
    /// What happened because of a choice.
    #[serde(rename = "o")]
    Out {
        s: u8,
        c: u8,
        ok: bool,
    },
    /// Hit points lost outside a fight. `w` 255 is everyone.
    #[serde(rename = "u")]
    Hurt {
        w: u8,
        n: u8,
    },
    /// The party rested and got back this many percent.
    #[serde(rename = "e")]
    Rest {
        n: u8,
    },
    /// A hero's move in a fight. `k` is the move code.
    #[serde(rename = "a")]
    Hero {
        w: u8,
        k: u8,
        t: u8,
        d: u8,
        f: u8,
        n: i16,
    },
    /// The monster's move. `t` 255 means everyone.
    #[serde(rename = "m")]
    Foe {
        k: u8,
        t: u8,
        d: u8,
        f: u8,
        n: i16,
    },
    #[serde(rename = "w")]
    Down {
        w: u8,
    },
    #[serde(rename = "g")]
    Rise {
        w: u8,
    },
    #[serde(rename = "v")]
    Won,
    #[serde(rename = "l")]
    Left {
        w: u8,
    },
}

impl Beat {
    /// The d20 face to throw on screen, if this beat was somebody's roll.
    pub fn die(&self) -> Option<(u8, u8)> {
        match self {
            Beat::Check { w, d, .. } if *d > 0 => Some((*w, *d)),
            Beat::Hero { w, d, .. } if *d > 0 => Some((*w, *d)),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FightState {
    #[serde(rename = "m")]
    pub monster: String,
    #[serde(rename = "l")]
    pub level: u8,
    /// Party size when the fight began.
    #[serde(rename = "n")]
    pub party: u8,
    #[serde(rename = "h")]
    pub hp: i32,
    #[serde(rename = "r")]
    pub round: u8,
    /// Which of the monster's moves it will use next, and on whom.
    #[serde(rename = "i")]
    pub intent: u8,
    #[serde(rename = "t")]
    pub target: u8,
    #[serde(rename = "w", default, skip_serializing_if = "is_zero_i32")]
    pub ward: i32,
    #[serde(rename = "b", default, skip_serializing_if = "is_false")]
    pub braced: bool,
    #[serde(rename = "z", default, skip_serializing_if = "is_false")]
    pub stunned: bool,
    #[serde(rename = "a")]
    pub acts: Vec<Act>,
    /// The scene, choice, and pass/fail whose outcome started the fight.
    #[serde(rename = "o")]
    pub from: (u8, u8, bool),
}

fn is_zero_i32(n: &i32) -> bool {
    *n == 0
}

fn is_false(b: &bool) -> bool {
    !*b
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "k")]
pub enum Phase {
    /// Heroes are joining and picking gear.
    #[serde(rename = "g")]
    Gather,
    /// The party is deciding. One vote per seat, `255` for none yet.
    #[serde(rename = "s")]
    Scene {
        #[serde(rename = "s")]
        scene: u8,
        #[serde(rename = "v")]
        votes: Vec<u8>,
    },
    /// One hero must roll.
    #[serde(rename = "c")]
    Check {
        #[serde(rename = "s")]
        scene: u8,
        #[serde(rename = "c")]
        choice: u8,
        #[serde(rename = "r")]
        roller: u8,
    },
    #[serde(rename = "f")]
    Fight(Box<FightState>),
    /// The story is over. `s`/`c`/`p` name the outcome that ended it
    /// (`s` of 255 for a retreat); `d` is set when a fight was lost.
    #[serde(rename = "e")]
    Epilogue {
        e: u8,
        s: u8,
        c: u8,
        p: bool,
        d: bool,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Reward {
    pub xp: u32,
    pub base: u32,
    pub checks: u32,
    pub nat20s: u32,
    pub survived: u32,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Run {
    #[serde(rename = "g")]
    pub game: u32,
    #[serde(rename = "q")]
    pub quest: String,
    /// The revision of the quest file this run was started with.
    #[serde(rename = "w")]
    pub quest_rev: u32,
    #[serde(rename = "z")]
    pub seed: u64,
    #[serde(rename = "v")]
    pub rev: u32,
    #[serde(rename = "p")]
    pub phase: Phase,
    #[serde(rename = "s")]
    pub seats: Vec<Seat>,
    /// Scenes entered so far, and checks the party has passed.
    #[serde(rename = "e")]
    pub steps: u8,
    #[serde(rename = "k")]
    pub passed: u8,
    /// Beats ever made. `recent` holds the last few, so a window that missed
    /// an update can tell how many it missed.
    #[serde(rename = "b")]
    pub beats: u32,
    #[serde(rename = "r")]
    pub recent: Vec<Beat>,
    #[serde(skip, default)]
    rng: Rng,
}

impl PartialEq for Run {
    fn eq(&self, other: &Self) -> bool {
        self.game == other.game
            && self.quest == other.quest
            && self.quest_rev == other.quest_rev
            && self.seed == other.seed
            && self.rev == other.rev
            && self.phase == other.phase
            && self.seats == other.seats
            && self.steps == other.steps
            && self.passed == other.passed
            && self.beats == other.beats
            && self.recent == other.recent
    }
}

/// Scaled monster numbers for one fight.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Scaled {
    pub hp: i32,
    pub ac: i32,
    pub to_hit: i32,
    pub damage: i32,
}

/// A monster grows with the party's average level and with how many
/// heroes stand against it.
pub fn scale(m: &Monster, level: i32, party: usize) -> Scaled {
    const PARTY_PCT: [i32; MAX_SEATS] = [100, 170, 240, 300, 350, 400];
    let l = level.max(1) - 1;
    let n = party.clamp(1, MAX_SEATS);
    let hp = m.hp * (100 + 20 * l) / 100 * PARTY_PCT[n - 1] / 100;
    Scaled {
        hp: hp.max(1),
        ac: m.ac + l / 3,
        to_hit: m.to_hit + l / 2,
        damage: ((m.damage + l) * (100 + 30 * (n as i32 - 1)) / 100).max(1),
    }
}

/// How many recent beats ride along in every snapshot.
pub const BEAT_WINDOW: usize = 24;

impl Run {
    pub fn new(game: u32, quest: &Quest, seed: u64, leader: Seat) -> Run {
        Run {
            game,
            quest: quest.id.clone(),
            quest_rev: quest.rev,
            seed,
            rev: 1,
            phase: Phase::Gather,
            seats: vec![leader],
            steps: 0,
            passed: 0,
            beats: 0,
            recent: Vec::new(),
            rng: Rng::new(seed.rotate_left(21) ^ 0x51ED_2705_9E37_79B1),
        }
    }

    pub fn flavor(&self, quest: &Quest) -> Flavor {
        Flavor::new(quest, self.seed)
    }

    pub fn seat_of(&self, id: u32) -> Option<usize> {
        self.seats.iter().position(|s| s.id == id && !s.gone())
    }

    /// Average level of everyone still at the table.
    pub fn avg_level(&self) -> i32 {
        let here: Vec<i32> = self
            .seats
            .iter()
            .filter(|s| !s.gone())
            .map(|s| s.profile.level())
            .collect();
        if here.is_empty() {
            return 1;
        }
        (here.iter().sum::<i32>() as f32 / here.len() as f32).round() as i32
    }

    pub fn present(&self) -> usize {
        self.seats.iter().filter(|s| !s.gone()).count()
    }

    pub fn over(&self) -> bool {
        matches!(self.phase, Phase::Epilogue { .. })
    }

    fn bump(&mut self) {
        self.rev = self.rev.wrapping_add(1);
    }

    fn beat(&mut self, b: Beat) {
        self.beats += 1;
        self.recent.push(b);
        while self.recent.len() > BEAT_WINDOW {
            self.recent.remove(0);
        }
    }

    /// Add a hero while the party is still gathering.
    pub fn join(&mut self, seat: Seat) -> Result<u8, Reject> {
        if self.phase != Phase::Gather {
            return Err(Reject::Phase);
        }
        if self.seats.iter().any(|s| s.id == seat.id) {
            return Err(Reject::Invalid);
        }
        if self.seats.len() >= MAX_SEATS {
            return Err(Reject::Full);
        }
        self.seats.push(seat);
        self.bump();
        Ok((self.seats.len() - 1) as u8)
    }

    pub fn standing_seats(&self) -> Vec<usize> {
        (0..self.seats.len())
            .filter(|&i| self.seats[i].standing())
            .collect()
    }

    /// Is somebody here who meets a choice's class gate?
    pub fn gate_open(&self, choice: &Choice) -> bool {
        if choice.gate.is_empty() {
            return true;
        }
        let want = choice.gate_classes();
        self.seats
            .iter()
            .any(|s| !s.gone() && s.profile.class().is_some_and(|c| want.contains(&c)))
    }

    /// Who will roll for a check: the best-suited hero who qualifies.
    pub fn pick_roller(&self, choice: &Choice) -> u8 {
        let skill = choice
            .check
            .as_ref()
            .map(|c| c.skill())
            .unwrap_or(Skill::Perception);
        let want = choice.gate_classes();
        let qualifies = |s: &Seat, need_standing: bool| {
            !s.gone()
                && (!need_standing || s.hp > 0)
                && (want.is_empty() || s.profile.class().is_some_and(|c| want.contains(&c)))
        };
        for need_standing in [true, false] {
            let mut best: Option<(i32, usize)> = None;
            for (i, s) in self.seats.iter().enumerate() {
                if !qualifies(s, need_standing) {
                    continue;
                }
                let m = s.sheet().skill_mod(skill);
                if best.is_none_or(|(bm, _)| m > bm) {
                    best = Some((m, i));
                }
            }
            if let Some((_, i)) = best {
                return i as u8;
            }
        }
        0
    }

    pub fn check_dc(&self, quest: &Quest, choice: &Choice) -> i32 {
        let base = choice.check.as_ref().map_or(10, |c| c.dc);
        let twist = self.flavor(quest).twist_dc(quest);
        (base + twist + (self.avg_level() - 1) / 2).clamp(4, 30)
    }

    // ------------------------------------------------------------ actions

    /// Run a player's request. On `Ok`, state may have changed; `rev` says so.
    pub fn apply(&mut self, lib: &Library, seat: usize, action: Action) -> Result<(), Reject> {
        let quest = lib.quest(&self.quest).ok_or(Reject::Quest)?;
        if seat >= self.seats.len() || self.seats[seat].gone() {
            return Err(Reject::Seat);
        }
        let leader = seat == 0;
        let result = match (action, self.phase.clone()) {
            (Action::Retreat, p) if !matches!(p, Phase::Epilogue { .. }) => {
                if !leader {
                    return Err(Reject::NotLeader);
                }
                self.finish(End::Lose, NONE, NONE, false, false);
                Ok(())
            }
            (Action::Begin, Phase::Gather) => {
                if !leader {
                    return Err(Reject::NotLeader);
                }
                let start = quest.scene_index(&quest.start).ok_or(Reject::Quest)?;
                self.enter_scene(start as u8, false);
                Ok(())
            }
            (Action::Vote(c), Phase::Scene { scene, .. }) => {
                let sc = &quest.scenes[usize::from(scene)];
                let choice = sc.choices.get(usize::from(c)).ok_or(Reject::Invalid)?;
                if !self.gate_open(choice) {
                    return Err(Reject::Invalid);
                }
                if let Phase::Scene { votes, .. } = &mut self.phase {
                    votes.resize(self.seats.len(), NONE);
                    votes[seat] = c;
                }
                Ok(())
            }
            (Action::Lock, Phase::Scene { .. }) | (Action::Hurry, _) => {
                if !leader {
                    return Err(Reject::NotLeader);
                }
                self.hurry_inner(lib, quest);
                Ok(())
            }
            (Action::Roll(ability), Phase::Check { scene, choice, roller }) => {
                if usize::from(roller) != seat {
                    return Err(Reject::Invalid);
                }
                self.roll_check(lib, quest, scene, choice, ability);
                Ok(())
            }
            (Action::Do(k, t), Phase::Fight(_)) => {
                let act = Act(k, t);
                let kind = act.kind().ok_or(Reject::Invalid)?;
                self.check_act(seat, kind, t)?;
                if let Phase::Fight(f) = &mut self.phase {
                    f.acts.resize(self.seats.len(), Act::IDLE);
                    f.acts[seat] = act;
                }
                Ok(())
            }
            _ => Err(Reject::Phase),
        };
        if result.is_ok() {
            self.settle(lib, quest);
            self.bump();
        }
        result
    }

    /// The leader is tired of waiting, or the host's timer ran out.
    pub fn hurry(&mut self, lib: &Library) {
        if let Some(quest) = lib.quest(&self.quest) {
            let before = self.rev;
            self.hurry_inner(lib, quest);
            self.settle(lib, quest);
            if self.rev == before {
                self.bump();
            }
        }
    }

    /// Somebody left the table.
    pub fn drop_seat(&mut self, lib: &Library, seat: usize) {
        if seat == 0 || seat >= self.seats.len() || self.seats[seat].gone() {
            return;
        }
        if self.phase == Phase::Gather {
            self.seats.remove(seat);
            self.bump();
            return;
        }
        self.seats[seat].set(F_GONE, true);
        self.beat(Beat::Left { w: seat as u8 });
        if let Some(quest) = lib.quest(&self.quest) {
            if let Phase::Check { scene, choice, roller } = self.phase.clone() {
                if usize::from(roller) == seat {
                    let ch = &quest.scenes[usize::from(scene)].choices[usize::from(choice)];
                    let next = self.pick_roller(ch);
                    self.phase = Phase::Check {
                        scene,
                        choice,
                        roller: next,
                    };
                }
            }
            if self.present() > 0 && self.standing_seats().is_empty() && !self.over() {
                if let Phase::Fight(f) = &self.phase {
                    let from = f.from;
                    self.finish(End::Lose, from.0, from.1, from.2, true);
                }
            }
            self.settle(lib, quest);
        }
        self.bump();
    }

    fn check_act(&self, seat: usize, kind: Move, target: u8) -> Result<(), Reject> {
        let s = &self.seats[seat];
        if !s.standing() {
            return Err(Reject::Invalid);
        }
        let t = usize::from(target);
        let needs_target = matches!(kind, Move::Tend | Move::Potion)
            || (kind == Move::Ability
                && matches!(s.sheet().kit.ability.fx, Fx::HealOne(_)));
        if needs_target && (t >= self.seats.len() || self.seats[t].gone()) {
            return Err(Reject::Invalid);
        }
        match kind {
            Move::Ability if s.ability_used() => Err(Reject::Invalid),
            Move::Potion if s.potions == 0 => Err(Reject::Invalid),
            _ => Ok(()),
        }
    }

    fn hurry_inner(&mut self, lib: &Library, quest: &Quest) {
        match self.phase.clone() {
            Phase::Scene { scene, votes } => {
                let sc = &quest.scenes[usize::from(scene)];
                let cast: Vec<u8> = votes.iter().copied().filter(|v| *v != NONE).collect();
                let pick = if cast.is_empty() {
                    sc.choices
                        .iter()
                        .position(|c| self.gate_open(c))
                        .unwrap_or(0) as u8
                } else {
                    self.tally(&votes)
                };
                self.start_choice(lib, quest, scene, pick);
            }
            Phase::Check { scene, choice, .. } => {
                self.roll_check(lib, quest, scene, choice, false);
            }
            Phase::Fight(_) => {
                let n = self.seats.len();
                if let Phase::Fight(f) = &mut self.phase {
                    f.acts.resize(n, Act::IDLE);
                    for (i, a) in f.acts.iter_mut().enumerate() {
                        if *a == Act::IDLE && self.seats[i].standing() {
                            *a = Act::new(Move::Attack, 0);
                        }
                    }
                }
                self.resolve_round(lib, quest);
            }
            Phase::Gather | Phase::Epilogue { .. } => {}
        }
    }

    /// Resolve anything that is now waiting on nobody.
    fn settle(&mut self, lib: &Library, quest: &Quest) {
        match self.phase.clone() {
            Phase::Scene { scene, votes } => {
                let waiting = (0..self.seats.len()).any(|i| {
                    !self.seats[i].gone() && votes.get(i).copied().unwrap_or(NONE) == NONE
                });
                if !waiting && self.present() > 0 {
                    let pick = self.tally(&votes);
                    self.start_choice(lib, quest, scene, pick);
                }
            }
            Phase::Fight(f) => {
                let waiting = self.seats.iter().enumerate().any(|(i, s)| {
                    s.standing() && f.acts.get(i).copied().unwrap_or(Act::IDLE) == Act::IDLE
                });
                if !waiting {
                    self.resolve_round(lib, quest);
                }
            }
            _ => {}
        }
    }

    /// Plurality of votes; a tie goes to what the leader voted for, then to
    /// the earliest choice.
    fn tally(&self, votes: &[u8]) -> u8 {
        let mut counts = [0u8; 8];
        for v in votes {
            if let Some(n) = counts.get_mut(usize::from(*v)) {
                *n += 1;
            }
        }
        let top = counts.iter().copied().max().unwrap_or(0);
        let leader = votes.first().copied().unwrap_or(NONE);
        if usize::from(leader) < counts.len() && counts[usize::from(leader)] == top && top > 0 {
            return leader;
        }
        counts.iter().position(|c| *c == top).unwrap_or(0) as u8
    }

    // ------------------------------------------------------------ scenes

    fn enter_scene(&mut self, scene: u8, revive: bool) {
        if revive {
            let any_up = !self.standing_seats().is_empty();
            for i in 0..self.seats.len() {
                if any_up && self.seats[i].hp <= 0 && !self.seats[i].gone() {
                    self.seats[i].hp = 1;
                    self.beat(Beat::Rise { w: i as u8 });
                }
            }
        }
        self.steps = self.steps.saturating_add(1);
        self.phase = Phase::Scene {
            scene,
            votes: vec![NONE; self.seats.len()],
        };
    }

    fn start_choice(&mut self, lib: &Library, quest: &Quest, scene: u8, choice: u8) {
        let sc = &quest.scenes[usize::from(scene)];
        let Some(ch) = sc.choices.get(usize::from(choice)) else {
            return;
        };
        self.beat(Beat::Pick {
            s: scene,
            c: choice,
        });
        if ch.check.is_some() {
            let roller = self.pick_roller(ch);
            self.phase = Phase::Check {
                scene,
                choice,
                roller,
            };
        } else {
            self.apply_outcome(lib, quest, scene, choice, true, None);
        }
    }

    fn roll_check(&mut self, lib: &Library, quest: &Quest, scene: u8, choice: u8, ability: bool) {
        let ch = &quest.scenes[usize::from(scene)].choices[usize::from(choice)];
        let Some(check) = ch.check.as_ref() else {
            return;
        };
        let Phase::Check { roller, .. } = self.phase else {
            return;
        };
        let who = usize::from(roller);
        let skill = check.skill();
        let dc = self.check_dc(quest, ch);
        let sheet = self.seats[who].sheet();
        let mut flags = 0u8;
        let mut bonus = 0;
        let use_ability = ability && !self.seats[who].ability_used();
        if use_ability {
            self.seats[who].set(F_ABILITY, true);
            flags |= B_ABILITY;
        }
        let (mut die, lucky) = self.d20(who);
        if lucky {
            flags |= B_LUCKY;
        }
        if use_ability {
            if sheet.kit.ability.domain.contains(&skill) {
                let (other, _) = self.d20(who);
                die = die.max(other);
                flags |= B_ADVANTAGE;
            } else {
                bonus += 2;
            }
        }
        let m = sheet.skill_mod(skill) + bonus;
        let wins = |die: u32| die == 20 || (die != 1 && die as i32 + m >= dc);
        let mut ok = wins(die);
        if !ok && sheet.has_reroll() && !self.seats[who].reroll_used() {
            self.seats[who].set(F_REROLL, true);
            flags |= B_REROLL;
            let (again, _) = self.d20(who);
            die = again;
            ok = wins(die);
        }
        if die == 20 {
            self.seats[who].n20 = self.seats[who].n20.saturating_add(1);
        }
        if ok {
            self.passed = self.passed.saturating_add(1);
        }
        self.beat(Beat::Check {
            w: roller,
            k: Skill::ALL.iter().position(|s| *s == skill).unwrap_or(0) as u8,
            d: die as u8,
            m: m as i16,
            dc: dc as i16,
            ok,
            f: flags,
        });
        self.apply_outcome(lib, quest, scene, choice, ok, Some(roller));
    }

    fn apply_outcome(
        &mut self,
        lib: &Library,
        quest: &Quest,
        scene: u8,
        choice: u8,
        pass: bool,
        who: Option<u8>,
    ) {
        let Some(o) = outcome_of(quest, scene, choice, pass) else {
            return;
        };
        self.beat(Beat::Out {
            s: scene,
            c: choice,
            ok: pass,
        });
        if o.hurt > 0 {
            let amount = o.hurt as i32 + (self.avg_level() - 1) / 2;
            match who {
                Some(w) if !o.hurt_all => self.hurt_soft(usize::from(w), amount),
                _ => {
                    for i in 0..self.seats.len() {
                        self.hurt_soft(i, amount);
                    }
                    self.beat(Beat::Hurt {
                        w: NONE,
                        n: amount.clamp(0, 255) as u8,
                    });
                }
            }
        }
        if o.heal > 0 {
            for i in 0..self.seats.len() {
                if self.seats[i].gone() {
                    continue;
                }
                let max = self.seats[i].sheet().max_hp;
                let gain = (max * o.heal as i32 / 100).max(1);
                self.seats[i].hp = (self.seats[i].hp.max(0) + gain).min(max).max(1);
            }
            self.beat(Beat::Rest {
                n: o.heal.min(100) as u8,
            });
        }
        if let Some(f) = &o.fight {
            self.start_fight(lib, quest, f, (scene, choice, pass));
            return;
        }
        self.advance(quest, o, scene, choice, pass);
    }

    fn advance(&mut self, quest: &Quest, o: &Outcome, scene: u8, choice: u8, pass: bool) {
        if let Some(end) = o.end {
            self.finish(end, scene, choice, pass, false);
        } else if let Some(next) = o.goto.as_deref().and_then(|g| quest.scene_index(g)) {
            self.enter_scene(next as u8, true);
        }
    }

    fn finish(&mut self, end: End, s: u8, c: u8, p: bool, defeat: bool) {
        self.phase = Phase::Epilogue {
            e: end.code(),
            s,
            c,
            p,
            d: defeat,
        };
    }

    /// Damage from a trap or a bad roll: it hurts, but never fells anyone.
    fn hurt_soft(&mut self, seat: usize, amount: i32) {
        if seat >= self.seats.len() || !self.seats[seat].standing() {
            return;
        }
        let s = &mut self.seats[seat];
        let before = s.hp;
        s.hp = (s.hp - amount).max(1);
        let lost = (before - s.hp).clamp(0, 255) as u8;
        if lost > 0 && amount > 0 {
            self.beat(Beat::Hurt {
                w: seat as u8,
                n: lost,
            });
        }
    }

    // ------------------------------------------------------------ dice

    /// A d20 for a hero, with the Halfling's second chance at a 1.
    fn d20(&mut self, seat: usize) -> (u32, bool) {
        let mut die = self.rng.below(20) + 1;
        let mut lucky = false;
        if die == 1 && self.seats[seat].sheet().passive == Passive::Lucky {
            die = self.rng.below(20) + 1;
            lucky = true;
        }
        (die, lucky)
    }

    // ------------------------------------------------------------ fights

    fn start_fight(&mut self, lib: &Library, quest: &Quest, f: &Fight, from: (u8, u8, bool)) {
        let flavor = self.flavor(quest);
        let id = flavor.monster_id(quest, &f.monster).to_string();
        let Some(m) = lib.monster(&id) else {
            return;
        };
        let level = self.avg_level();
        let party = self.present();
        let s = scale(m, level, party);
        let mut fight = FightState {
            monster: id,
            level: level.clamp(1, 20) as u8,
            party: party as u8,
            hp: s.hp,
            round: 1,
            intent: 0,
            target: 0,
            ward: 0,
            braced: false,
            stunned: false,
            acts: vec![Act::IDLE; self.seats.len()],
            from,
        };
        self.pick_intent(m, &mut fight, None);
        self.phase = Phase::Fight(Box::new(fight));
    }

    fn pick_intent(&mut self, m: &Monster, f: &mut FightState, previous: Option<usize>) {
        let mut options: Vec<usize> = (0..m.moves.len()).collect();
        if let Some(p) = previous {
            if m.moves[p].kind == MoveKind::Brace && options.len() > 1 {
                options.retain(|i| *i != p);
            }
        }
        f.intent = options[self.rng.pick(options.len())] as u8;
        let alive = self.standing_seats();
        f.target = if alive.is_empty() {
            0
        } else {
            alive[self.rng.pick(alive.len())] as u8
        };
    }

    fn resolve_round(&mut self, lib: &Library, quest: &Quest) {
        let Phase::Fight(fight) = self.phase.clone() else {
            return;
        };
        let Some(m) = lib.monster(&fight.monster) else {
            return;
        };
        let mut f = *fight;
        let stats = scale(m, i32::from(f.level), usize::from(f.party));
        let was_braced = std::mem::replace(&mut f.braced, false);
        let ac = stats.ac + if was_braced { 3 } else { 0 };
        let n = self.seats.len();
        f.acts.resize(n, Act::IDLE);
        for i in 0..n {
            if f.hp <= 0 {
                break;
            }
            if !self.seats[i].standing() {
                continue;
            }
            let act = f.acts[i];
            self.hero_move(i, act, &mut f, ac);
        }
        if f.hp <= 0 {
            for s in &mut self.seats {
                s.set(F_GUARD, false);
            }
            self.beat(Beat::Won);
            let (scene, choice, pass) = f.from;
            self.phase = Phase::Epilogue {
                e: 0,
                s: 0,
                c: 0,
                p: false,
                d: false,
            };
            if let Some(o) = outcome_of(quest, scene, choice, pass) {
                self.advance(quest, o, scene, choice, pass);
            }
            return;
        }
        let used = usize::from(f.intent);
        if f.stunned {
            f.stunned = false;
        } else {
            self.monster_move(m, &stats, &mut f);
        }
        for s in &mut self.seats {
            s.set(F_GUARD, false);
        }
        f.ward = 0;
        if self.standing_seats().is_empty() {
            let (s, c, p) = f.from;
            self.finish(End::Lose, s, c, p, true);
            return;
        }
        f.round = f.round.saturating_add(1);
        f.acts = vec![Act::IDLE; n];
        self.pick_intent(m, &mut f, Some(used));
        self.phase = Phase::Fight(Box::new(f));
    }

    fn hero_move(&mut self, seat: usize, act: Act, f: &mut FightState, ac: i32) {
        let Some(kind) = act.kind() else {
            return;
        };
        let w = seat as u8;
        let sheet = self.seats[seat].sheet();
        match kind {
            Move::Attack => {
                self.strike(seat, &sheet, f, ac, 0, false, false);
            }
            Move::Defend => {
                self.seats[seat].set(F_GUARD, true);
                self.beat(Beat::Hero {
                    w,
                    k: kind.code(),
                    t: w,
                    d: 0,
                    f: 0,
                    n: 0,
                });
            }
            Move::Ability => {
                self.seats[seat].set(F_ABILITY, true);
                match sheet.fx() {
                    Fx::Strike { bonus, hits, sure } => {
                        for _ in 0..hits {
                            if f.hp <= 0 {
                                break;
                            }
                            self.strike(seat, &sheet, f, ac, bonus, sure, true);
                        }
                    }
                    Fx::HealOne(n) => {
                        let t = usize::from(act.target()).min(self.seats.len() - 1);
                        let got = self.heal(t, n);
                        self.beat(Beat::Hero {
                            w,
                            k: kind.code(),
                            t: t as u8,
                            d: 0,
                            f: 0,
                            n: got as i16,
                        });
                    }
                    Fx::HealAll(n) => {
                        for t in 0..self.seats.len() {
                            if self.seats[t].standing() {
                                self.heal(t, n);
                            }
                        }
                        self.beat(Beat::Hero {
                            w,
                            k: kind.code(),
                            t: NONE,
                            d: 0,
                            f: 0,
                            n: n as i16,
                        });
                    }
                    Fx::Ward(n) => {
                        f.ward = f.ward.max(n);
                        self.beat(Beat::Hero {
                            w,
                            k: kind.code(),
                            t: NONE,
                            d: 0,
                            f: 0,
                            n: n as i16,
                        });
                    }
                    Fx::Stun(n) => {
                        f.stunned = true;
                        f.hp -= n;
                        self.beat(Beat::Hero {
                            w,
                            k: kind.code(),
                            t: NONE,
                            d: 0,
                            f: B_HIT,
                            n: n as i16,
                        });
                    }
                }
            }
            Move::Tend => {
                let t = usize::from(act.target()).min(self.seats.len() - 1);
                let (die, lucky) = self.d20(seat);
                let m = sheet.skill_mod(Skill::Medicine);
                let ok = die == 20 || (die != 1 && die as i32 + m >= 8);
                let full = sheet.tend();
                let amount = if ok { full } else { full / 2 };
                let got = self.heal(t, amount);
                let mut flags = if ok { B_HIT } else { 0 };
                if die == 20 {
                    self.seats[seat].n20 = self.seats[seat].n20.saturating_add(1);
                    flags |= B_CRIT;
                }
                if lucky {
                    flags |= B_LUCKY;
                }
                self.beat(Beat::Hero {
                    w,
                    k: kind.code(),
                    t: t as u8,
                    d: die as u8,
                    f: flags,
                    n: got as i16,
                });
            }
            Move::Potion => {
                let t = usize::from(act.target()).min(self.seats.len() - 1);
                self.seats[seat].potions = self.seats[seat].potions.saturating_sub(1);
                let got = self.heal(t, sheet.potion());
                self.beat(Beat::Hero {
                    w,
                    k: kind.code(),
                    t: t as u8,
                    d: 0,
                    f: 0,
                    n: got as i16,
                });
            }
        }
    }

    /// Restore hit points (reviving a fallen hero). Returns what was gained.
    fn heal(&mut self, seat: usize, amount: i32) -> i32 {
        if seat >= self.seats.len() || self.seats[seat].gone() {
            return 0;
        }
        let max = self.seats[seat].sheet().max_hp;
        let before = self.seats[seat].hp.max(0);
        let after = (before + amount.max(0)).min(max);
        let revived = self.seats[seat].hp <= 0 && after > 0;
        self.seats[seat].hp = after;
        if revived {
            self.beat(Beat::Rise { w: seat as u8 });
        }
        after - before
    }

    #[allow(clippy::too_many_arguments)]
    fn strike(
        &mut self,
        seat: usize,
        sheet: &Sheet,
        f: &mut FightState,
        ac: i32,
        bonus: i32,
        sure: bool,
        ability: bool,
    ) {
        let w = seat as u8;
        let kind = if ability { Move::Ability } else { Move::Attack };
        let mut flags = 0u8;
        let (mut die, lucky) = if sure { (0, false) } else { self.d20(seat) };
        if lucky {
            flags |= B_LUCKY;
        }
        let total = |die: u32| die as i32 + sheet.attack;
        let mut hit = sure || die == 20 || (die != 1 && total(die) >= ac);
        if !hit && sheet.has_reroll() && !self.seats[seat].reroll_used() {
            self.seats[seat].set(F_REROLL, true);
            flags |= B_REROLL;
            let (again, _) = self.d20(seat);
            die = again;
            hit = die == 20 || (die != 1 && total(die) >= ac);
        }
        let crit = die == 20;
        if crit {
            flags |= B_CRIT;
            self.seats[seat].n20 = self.seats[seat].n20.saturating_add(1);
        }
        let mut dmg = 0;
        if hit {
            flags |= B_HIT;
            let die_roll = |r: &mut Rng| r.below(sheet.weapon_die()) as i32 + 1;
            dmg = die_roll(&mut self.rng) + sheet.damage + bonus;
            if crit {
                dmg += die_roll(&mut self.rng);
            }
            f.hp -= dmg;
        }
        if die == 1 {
            flags |= B_FUMBLE;
            self.hurt_soft(seat, 2);
        }
        self.beat(Beat::Hero {
            w,
            k: kind.code(),
            t: NONE,
            d: die as u8,
            f: flags,
            n: dmg as i16,
        });
    }

    fn monster_move(&mut self, m: &Monster, st: &Scaled, f: &mut FightState) {
        let Some(mv) = m.moves.get(usize::from(f.intent)) else {
            return;
        };
        let alive = self.standing_seats();
        if alive.is_empty() {
            return;
        }
        let target = if self.seats[usize::from(f.target)].standing() {
            usize::from(f.target)
        } else {
            alive[self.rng.pick(alive.len())]
        };
        let code = f.intent;
        match mv.kind {
            MoveKind::Brace => {
                f.braced = true;
                self.beat(Beat::Foe {
                    k: code,
                    t: NONE,
                    d: 0,
                    f: 0,
                    n: 0,
                });
            }
            MoveKind::Sweep => {
                let each = (st.damage * 6 / 10).max(1);
                for i in alive {
                    self.foe_hits(i, code, st.to_hit, each, f);
                }
            }
            MoveKind::Strike => {
                self.foe_hits(target, code, st.to_hit, st.damage, f);
            }
            MoveKind::Heavy => {
                self.foe_hits(target, code, st.to_hit - 2, st.damage * 2, f);
            }
            MoveKind::Drain => {
                let dealt = self.foe_hits(target, code, st.to_hit, st.damage, f);
                if dealt > 0 {
                    let max = scale(m, i32::from(f.level), usize::from(f.party)).hp;
                    f.hp = (f.hp + dealt / 2).min(max);
                }
            }
        }
    }

    /// One monster attack on one hero. Returns the damage that got through.
    fn foe_hits(&mut self, seat: usize, code: u8, to_hit: i32, damage: i32, f: &FightState) -> i32 {
        let sheet = self.seats[seat].sheet();
        let guarding = self.seats[seat].guarding();
        let ac = sheet.ac + if guarding { 3 } else { 0 };
        let die = self.rng.below(20) + 1;
        let hit = die == 20 || (die != 1 && die as i32 + to_hit >= ac);
        let mut flags = 0u8;
        let mut dealt = 0;
        if hit {
            flags |= B_HIT;
            let mut raw = (damage + self.rng.below(4) as i32 - 1).max(1);
            if die == 20 {
                flags |= B_CRIT;
                raw += damage / 2;
            }
            if guarding {
                raw = (raw + 1) / 2;
            }
            raw -= sheet.guard + f.ward;
            dealt = raw.max(1);
            let hp = &mut self.seats[seat].hp;
            *hp -= dealt;
        }
        self.beat(Beat::Foe {
            k: code,
            t: seat as u8,
            d: die as u8,
            f: flags,
            n: dealt as i16,
        });
        if hit && self.seats[seat].hp <= 0 {
            let relentless = sheet.passive == Passive::Relentless;
            if relentless && !self.seats[seat].relentless_used() {
                self.seats[seat].hp = 1;
                self.seats[seat].set(F_RELENTLESS, true);
                self.beat(Beat::Rise { w: seat as u8 });
            } else {
                self.seats[seat].hp = 0;
                self.beat(Beat::Down { w: seat as u8 });
            }
        }
        dealt
    }

    // ------------------------------------------------------------ rewards

    pub fn reward(&self, seat: usize) -> Reward {
        let Some(s) = self.seats.get(seat) else {
            return Reward {
                xp: 0,
                base: 0,
                checks: 0,
                nat20s: 0,
                survived: 0,
            };
        };
        let (base, survived) = match self.phase {
            Phase::Epilogue { e, s: scene, .. } if scene != NONE => {
                match End::from_code(e) {
                    Some(End::Win) => (100, if s.hp > 0 { 15 } else { 0 }),
                    Some(End::Partial) => (60, if s.hp > 0 { 15 } else { 0 }),
                    _ => (30, 0),
                }
            }
            _ => (15 + 5 * u32::from(self.steps), 0),
        };
        let checks = 8 * u32::from(self.passed);
        let nat20s = 30 * u32::from(s.n20);
        Reward {
            xp: base + checks + nat20s + survived,
            base,
            checks,
            nat20s,
            survived,
        }
    }
}

fn outcome_of(quest: &Quest, scene: u8, choice: u8, pass: bool) -> Option<&Outcome> {
    let c = quest
        .scenes
        .get(usize::from(scene))?
        .choices
        .get(usize::from(choice))?;
    if pass {
        Some(&c.pass)
    } else {
        c.fail.as_ref().or(Some(&c.pass))
    }
}

pub fn outcome(quest: &Quest, scene: u8, choice: u8, pass: bool) -> Option<&Outcome> {
    outcome_of(quest, scene, choice, pass)
}

/// Does a seat's gear give it a once-per-quest reroll?
pub fn gear_rerolls(seat: &Seat) -> bool {
    seat.sheet().gear.fx == GearFx::Reroll
}

#[cfg(test)]
mod tests;
