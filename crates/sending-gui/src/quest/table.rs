//! One window's side of a quest. The host's table owns the truth: it takes
//! every player's action, runs the rules, and sends the whole state out. A
//! guest's table sends what its player does and shows what the host says.
//! This type never touches a socket; it takes the messages that arrived,
//! and hands back the messages to send, which keeps it testable and keeps
//! every network surprise (loss, repeats, late joiners, vanished friends)
//! in one place.

use super::data::Library;
use super::dm::{Dm, ScriptedDm, View};
use super::engine::{Action, Beat, Phase, Reject, Reward, Run, Seat, MAX_SEATS};
use super::wire::{chunks, parse_run, Assembly, Hello, Msg};
use std::collections::{HashMap, VecDeque};

/// A guest tells the host it is still there this often.
pub const BEAT_EVERY: f64 = 2.0;
/// The host repeats the whole state this often, so a lost packet heals.
pub const SNAP_EVERY: f64 = 3.0;
/// A guest silent this long is no longer at the table.
pub const ABSENT: f64 = 9.0;
/// A host silent this long has gone.
pub const HOST_LOST: f64 = 14.0;
/// Unanswered requests are sent again this often.
pub const RETRY: f64 = 1.5;
/// When nobody does anything for this long, the DM decides.
pub const IDLE_HURRY: f64 = 150.0;
/// After the end, the host keeps repeating the last state for this long.
pub const TAIL: f64 = 20.0;
const GIVE_UP: f64 = 15.0;
const JOURNAL: usize = 60;
const COALESCE: f64 = 0.12;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    Idle,
    Host,
    Guest,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tone {
    Plain,
    Story,
    Good,
    Bad,
    Roll,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Line {
    pub text: String,
    pub tone: Tone,
}

/// A d20 somebody threw, for the dice overlay.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Roll {
    pub seat: u8,
    pub die: u8,
    pub check: bool,
}

/// Somebody at the table has started a quest you could join.
#[derive(Clone, Debug, PartialEq)]
pub struct Invite {
    pub game: u32,
    pub quest: String,
    pub title: String,
    pub leader: String,
    pub seats: usize,
    /// This copy of the app has the same version of the quest.
    pub playable: bool,
    pub seen: f64,
}

struct Waiting {
    hello: Hello,
    since: f64,
    sent: f64,
}

struct Pending {
    seq: u16,
    action: Action,
    since: f64,
    sent: f64,
}

pub struct Table {
    me: u32,
    role: Role,
    game: u32,
    run: Option<Run>,
    notice: String,
    outbox: Vec<String>,
    invites: Vec<Invite>,
    journal: VecDeque<Line>,
    rolls: Vec<Roll>,
    asm: Assembly,
    invite_asm: Assembly,
    seen_beats: u32,
    foe: Option<String>,
    was_fighting: bool,
    told: bool,
    rewarded: bool,
    lost: bool,
    dm: ScriptedDm,
    heard: HashMap<u32, f64>,
    dirty: bool,
    last_snap: f64,
    last_change: f64,
    last_rev: u32,
    over_since: Option<f64>,
    resent: HashMap<u32, f64>,
    waiting: Option<Waiting>,
    pending: Option<Pending>,
    next_seq: u16,
    last_host: f64,
    last_beat: f64,
}

impl Table {
    pub fn new(me: u32) -> Table {
        Table {
            me,
            role: Role::Idle,
            game: 0,
            run: None,
            notice: String::new(),
            outbox: Vec::new(),
            invites: Vec::new(),
            journal: VecDeque::new(),
            rolls: Vec::new(),
            asm: Assembly::default(),
            invite_asm: Assembly::default(),
            seen_beats: 0,
            foe: None,
            was_fighting: false,
            told: false,
            rewarded: false,
            lost: false,
            dm: ScriptedDm,
            heard: HashMap::new(),
            dirty: false,
            last_snap: f64::NEG_INFINITY,
            last_change: 0.0,
            last_rev: 0,
            over_since: None,
            resent: HashMap::new(),
            waiting: None,
            pending: None,
            next_seq: 0,
            last_host: 0.0,
            last_beat: f64::NEG_INFINITY,
        }
    }

    /// A table already in play, for the screenshots.
    pub fn stage(me: u32, run: Run, role: Role, lines: Vec<Line>) -> Table {
        let mut table = Table::new(me);
        table.game = run.game;
        table.role = role;
        table.journal = lines.into();
        table.run = Some(run);
        table
    }

    #[cfg(test)]
    pub fn me(&self) -> u32 {
        self.me
    }

    pub fn role(&self) -> Role {
        self.role
    }

    pub fn run(&self) -> Option<&Run> {
        self.run.as_ref()
    }

    pub fn notice(&self) -> &str {
        &self.notice
    }

    pub fn invites(&self) -> &[Invite] {
        &self.invites
    }

    pub fn journal(&self) -> impl Iterator<Item = &Line> {
        self.journal.iter()
    }

    pub fn joining(&self) -> bool {
        self.waiting.is_some()
    }

    #[cfg(test)]
    pub fn lost(&self) -> bool {
        self.lost
    }

    /// Where I sit in the party, if I do.
    pub fn my_seat(&self) -> Option<usize> {
        self.run.as_ref()?.seat_of(self.me)
    }

    pub fn is_leader(&self) -> bool {
        self.role == Role::Host && self.my_seat() == Some(0)
    }

    /// Is an action of mine on its way to the host?
    #[cfg(test)]
    pub fn busy(&self) -> bool {
        self.pending.is_some()
    }

    pub fn take_outbox(&mut self) -> Vec<String> {
        std::mem::take(&mut self.outbox)
    }

    pub fn take_rolls(&mut self) -> Vec<Roll> {
        std::mem::take(&mut self.rolls)
    }

    pub fn clear_notice(&mut self) {
        self.notice.clear();
    }

    fn send(&mut self, m: Msg) {
        self.outbox.push(m.encode());
    }

    fn broadcast(&mut self, now: f64) {
        let Some(run) = &self.run else { return };
        if let Some(parts) = chunks(run) {
            for p in parts {
                self.outbox.push(p.encode());
            }
        }
        self.last_snap = now;
        self.dirty = false;
    }

    /// Start a quest and invite the table. The leader is the host.
    pub fn start(&mut self, lib: &Library, quest: &str, hello: Hello, seed: u64, now: f64) -> bool {
        if self.role != Role::Idle {
            return false;
        }
        let Some(q) = lib.quest(quest) else {
            return false;
        };
        let game = (seed >> 32) as u32 ^ seed as u32 | 1;
        let seat = Seat::new(self.me, hello.profile, hello.gear);
        self.reset(now);
        self.game = game;
        self.role = Role::Host;
        self.run = Some(Run::new(game, q, seed, seat));
        self.heard.insert(self.me, now);
        self.dirty = true;
        self.last_change = now;
        true
    }

    fn reset(&mut self, now: f64) {
        self.run = None;
        self.notice.clear();
        self.journal.clear();
        self.rolls.clear();
        self.asm = Assembly::default();
        self.seen_beats = 0;
        self.foe = None;
        self.was_fighting = false;
        self.told = false;
        self.rewarded = false;
        self.lost = false;
        self.heard.clear();
        self.dirty = false;
        self.last_snap = f64::NEG_INFINITY;
        self.last_change = now;
        self.last_rev = 0;
        self.over_since = None;
        self.resent.clear();
        self.waiting = None;
        self.pending = None;
        self.last_host = now;
        self.last_beat = f64::NEG_INFINITY;
    }

    /// Take a seat in a quest someone else started.
    pub fn accept(&mut self, now: f64, game: u32, hello: Hello) -> bool {
        if self.role != Role::Idle || !self.invites.iter().any(|i| i.game == game && i.playable) {
            return false;
        }
        self.reset(now);
        self.game = game;
        self.role = Role::Guest;
        self.waiting = Some(Waiting {
            hello: hello.clone(),
            since: now,
            sent: now,
        });
        self.send(Msg::Join {
            game,
            id: self.me,
            hello,
        });
        true
    }

    /// Back to the empty table. Rewards must be taken first.
    pub fn dismiss(&mut self, now: f64) {
        self.reset(now);
        self.role = Role::Idle;
        self.game = 0;
        self.invites.retain(|i| i.seen > now - 1.0);
    }

    // ------------------------------------------------------------ actions

    /// Do something in the quest. Returns whether it was accepted here.
    pub fn act(&mut self, lib: &Library, now: f64, action: Action) -> Result<(), Reject> {
        match self.role {
            Role::Idle => Err(Reject::Phase),
            Role::Host => {
                let seat = self.my_seat().ok_or(Reject::Seat)?;
                let run = self.run.as_mut().ok_or(Reject::Phase)?;
                run.apply(lib, seat, action)?;
                self.changed(lib, now);
                Ok(())
            }
            Role::Guest => {
                if self.my_seat().is_none() {
                    return Err(Reject::Seat);
                }
                self.next_seq = self.next_seq.wrapping_add(1);
                self.pending = Some(Pending {
                    seq: self.next_seq,
                    action,
                    since: now,
                    sent: now,
                });
                self.send(Msg::Act {
                    game: self.game,
                    id: self.me,
                    seq: self.next_seq,
                    action,
                });
                Ok(())
            }
        }
    }

    /// Leave the quest. A guest's seat closes up; the host's quest ends for
    /// everybody. Returns the reward for the part that was played.
    pub fn leave(&mut self, lib: &Library, now: f64) -> Option<Reward> {
        let reward = match self.role {
            Role::Idle => None,
            Role::Guest => {
                self.send(Msg::Bye {
                    game: self.game,
                    id: self.me,
                });
                self.send(Msg::Bye {
                    game: self.game,
                    id: self.me,
                });
                self.current_reward()
            }
            Role::Host => {
                if let Some(seat) = self.my_seat() {
                    if let Some(run) = self.run.as_mut() {
                        let _ = run.apply(lib, seat, Action::Retreat);
                    }
                }
                self.digest_current(lib);
                self.broadcast(now);
                self.broadcast(now);
                self.current_reward()
            }
        };
        self.rewarded = true;
        self.dismiss(now);
        reward
    }

    fn current_reward(&self) -> Option<Reward> {
        if self.rewarded {
            return None;
        }
        let run = self.run.as_ref()?;
        let seat = run
            .seat_of(self.me)
            .or_else(|| run.seats.iter().position(|s| s.id == self.me))?;
        Some(run.reward(seat))
    }

    /// The reward for a finished quest, handed out once.
    pub fn take_reward(&mut self) -> Option<Reward> {
        let done = self.run.as_ref().is_some_and(Run::over) || self.lost;
        if !done {
            return None;
        }
        let r = self.current_reward()?;
        self.rewarded = true;
        Some(r)
    }

    // ------------------------------------------------------------ messages

    /// A quest message arrived from somewhere on the call.
    pub fn receive(&mut self, lib: &Library, now: f64, text: &str) {
        let Some(msg) = Msg::parse(text) else { return };
        match msg {
            Msg::Snap {
                game,
                rev,
                i,
                n,
                text,
            } => self.on_snap(lib, now, game, rev, i, n, text),
            Msg::Join { game, id, hello } => self.on_join(lib, now, game, id, hello),
            Msg::Act {
                game,
                id,
                seq,
                action,
            } => self.on_act(lib, now, game, id, seq, action),
            Msg::Beat { game, id, rev } => {
                if self.role == Role::Host && game == self.game {
                    self.heard.insert(id, now);
                    let behind = self.run.as_ref().is_some_and(|r| rev < r.rev);
                    if behind && now - self.resent.get(&id).copied().unwrap_or(-9.0) > 1.0 {
                        self.resent.insert(id, now);
                        self.dirty = true;
                    }
                }
            }
            Msg::Bye { game, id } => {
                if self.role == Role::Host && game == self.game {
                    self.drop_id(lib, now, id);
                }
            }
            Msg::No { game, id, seq, why } => {
                if self.role == Role::Guest && game == self.game && id == self.me {
                    if self.pending.as_ref().is_some_and(|p| p.seq == seq) {
                        self.pending = None;
                    }
                    if self.waiting.is_some() {
                        self.waiting = None;
                        self.role = Role::Idle;
                        self.notice = match why {
                            x if x == Reject::Full as u8 => "That party is full.".into(),
                            _ => "That quest has already begun.".into(),
                        };
                    }
                }
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn on_snap(
        &mut self,
        lib: &Library,
        now: f64,
        game: u32,
        rev: u32,
        i: u8,
        n: u8,
        text: String,
    ) {
        if self.role == Role::Host {
            return;
        }
        let guest_here = self.role == Role::Guest && game == self.game;
        let asm = if guest_here {
            &mut self.asm
        } else {
            &mut self.invite_asm
        };
        let Some(whole) = asm.add(game, rev, i, n, text) else {
            return;
        };
        let Some(run) = parse_run(&whole) else { return };
        if run.game != game || run.rev != rev || !run.sane(lib) {
            return;
        }
        if !guest_here {
            self.note_invite(lib, now, &run);
            return;
        }
        if lib.quest(&run.quest).is_none_or(|q| q.rev != run.quest_rev) {
            return;
        }
        self.last_host = now;
        let fresh = self
            .run
            .as_ref()
            .is_none_or(|old| run.rev.wrapping_sub(old.rev) < u32::MAX / 2 && run.rev != old.rev);
        if !fresh {
            return;
        }
        let me = run.seat_of(self.me);
        if me.is_some() {
            self.waiting = None;
        } else if self.waiting.is_none() || run.phase != Phase::Gather {
            let began = run.phase != Phase::Gather;
            self.waiting = None;
            self.role = Role::Idle;
            self.run = None;
            self.notice = if began {
                "That quest began without you.".into()
            } else {
                "You are no longer in that quest.".into()
            };
            return;
        }
        if let (Some(p), Some(i)) = (&self.pending, me) {
            let acked = run.seats[i].seq.wrapping_sub(p.seq) < 0x8000;
            if acked {
                self.pending = None;
            }
        }
        self.digest(lib, &run);
        self.run = Some(run);
    }

    fn note_invite(&mut self, lib: &Library, now: f64, run: &Run) {
        if run.phase != Phase::Gather || run.seats.len() >= MAX_SEATS {
            self.invites.retain(|i| i.game != run.game);
            return;
        }
        let Some(q) = lib.quest(&run.quest) else {
            return;
        };
        let invite = Invite {
            game: run.game,
            quest: q.id.clone(),
            title: q.title.clone(),
            leader: run.seats[0].profile.name.clone(),
            seats: run.seats.len(),
            playable: q.rev == run.quest_rev,
            seen: now,
        };
        match self.invites.iter_mut().find(|i| i.game == run.game) {
            Some(old) => *old = invite,
            None => self.invites.push(invite),
        }
    }

    fn on_join(&mut self, lib: &Library, now: f64, game: u32, id: u32, hello: Hello) {
        if self.role != Role::Host || game != self.game {
            return;
        }
        let Some(run) = self.run.as_mut() else { return };
        self.heard.insert(id, now);
        if run.seat_of(id).is_some() {
            self.dirty = true;
            return;
        }
        match run.join(Seat::new(id, hello.profile, hello.gear)) {
            Ok(_) => self.changed(lib, now),
            Err(why) => self.send(Msg::No {
                game,
                id,
                seq: 0,
                why: why as u8,
            }),
        }
    }

    fn on_act(&mut self, lib: &Library, now: f64, game: u32, id: u32, seq: u16, action: Action) {
        if self.role != Role::Host || game != self.game {
            return;
        }
        let Some(run) = self.run.as_mut() else { return };
        self.heard.insert(id, now);
        let Some(seat) = run.seat_of(id) else {
            self.send(Msg::No {
                game,
                id,
                seq,
                why: Reject::Seat as u8,
            });
            return;
        };
        let last = run.seats[seat].seq;
        if seq == last || last.wrapping_sub(seq) < 0x8000 {
            self.dirty = true;
            return;
        }
        let result = run.apply(lib, seat, action);
        run.seats[seat].seq = seq;
        if let Err(why) = result {
            run.rev = run.rev.wrapping_add(1);
            self.send(Msg::No {
                game,
                id,
                seq,
                why: why as u8,
            });
        }
        self.changed(lib, now);
    }

    fn drop_id(&mut self, lib: &Library, now: f64, id: u32) {
        let Some(run) = self.run.as_mut() else { return };
        if let Some(seat) = run.seat_of(id) {
            run.drop_seat(lib, seat);
            self.changed(lib, now);
        }
        self.heard.remove(&id);
    }

    fn changed(&mut self, lib: &Library, now: f64) {
        self.digest_current(lib);
        self.dirty = true;
        self.last_change = now;
    }

    fn digest_current(&mut self, lib: &Library) {
        if let Some(run) = self.run.take() {
            self.digest(lib, &run);
            self.run = Some(run);
        }
    }

    /// Turn what is new in a state into journal lines and dice to throw.
    fn digest(&mut self, lib: &Library, run: &Run) {
        let view = View::new(lib, run);
        if let Phase::Fight(f) = &run.phase {
            if !self.was_fighting {
                let line = self.dm.fight_intro(&view, &f.monster);
                self.add(line, Tone::Story);
            }
            self.foe = Some(f.monster.clone());
        }
        self.was_fighting = matches!(run.phase, Phase::Fight(_));
        let fresh = run
            .beats
            .saturating_sub(self.seen_beats)
            .min(run.recent.len() as u32) as usize;
        self.seen_beats = run.beats;
        let from = run.recent.len() - fresh;
        for beat in &run.recent[from..] {
            let line = self.dm.narrate(&view, beat, self.foe.as_deref());
            if let Some((seat, die)) = beat.die() {
                self.rolls.push(Roll {
                    seat,
                    die,
                    check: matches!(beat, Beat::Check { .. }),
                });
            }
            self.add(line, tone_of(beat));
        }
        if run.over() && !self.told {
            self.told = true;
            let line = self.dm.epilogue(&view);
            self.add(line, Tone::Story);
        }
    }

    fn add(&mut self, text: String, tone: Tone) {
        if text.is_empty() {
            return;
        }
        self.journal.push_back(Line { text, tone });
        while self.journal.len() > JOURNAL {
            self.journal.pop_front();
        }
    }

    // ------------------------------------------------------------ time

    pub fn tick(&mut self, lib: &Library, now: f64) {
        self.invites.retain(|i| now - i.seen < 12.0);
        match self.role {
            Role::Idle => {}
            Role::Host => self.tick_host(lib, now),
            Role::Guest => self.tick_guest(now),
        }
    }

    fn tick_host(&mut self, lib: &Library, now: f64) {
        let Some(run) = &self.run else { return };
        if run.rev != self.last_rev {
            self.last_rev = run.rev;
            self.last_change = now;
        }
        let over = run.over();
        if over && self.over_since.is_none() {
            self.over_since = Some(now);
        }
        let tail_done = self.over_since.is_some_and(|t| now - t > TAIL);
        let ids: Vec<u32> = run
            .seats
            .iter()
            .skip(1)
            .filter(|s| !s.gone())
            .map(|s| s.id)
            .collect();
        if !over {
            for id in ids {
                let last = self.heard.get(&id).copied().unwrap_or(now);
                if now - last > ABSENT {
                    self.drop_id(lib, now, id);
                }
            }
            if now - self.last_change > IDLE_HURRY
                && self.run.as_ref().is_some_and(|r| r.phase != Phase::Gather)
            {
                if let Some(run) = self.run.as_mut() {
                    run.hurry(lib);
                }
                self.changed(lib, now);
            }
        }
        if (self.dirty && now - self.last_snap >= COALESCE)
            || (!tail_done && now - self.last_snap >= SNAP_EVERY)
        {
            self.broadcast(now);
        }
    }

    fn tick_guest(&mut self, now: f64) {
        if let Some(w) = &mut self.waiting {
            if now - w.since > GIVE_UP {
                self.waiting = None;
                self.role = Role::Idle;
                self.notice = "Nobody answered. The quest may be over.".into();
                return;
            }
            if now - w.sent >= RETRY {
                w.sent = now;
                let msg = Msg::Join {
                    game: self.game,
                    id: self.me,
                    hello: w.hello.clone(),
                };
                self.send(msg);
            }
        }
        if let Some(p) = &mut self.pending {
            if now - p.since > GIVE_UP {
                self.pending = None;
            } else if now - p.sent >= RETRY {
                p.sent = now;
                let msg = Msg::Act {
                    game: self.game,
                    id: self.me,
                    seq: p.seq,
                    action: p.action,
                };
                self.send(msg);
            }
        }
        let over = self.run.as_ref().is_some_and(Run::over);
        if now - self.last_beat >= BEAT_EVERY && !over {
            self.last_beat = now;
            let rev = self.run.as_ref().map_or(0, |r| r.rev);
            self.send(Msg::Beat {
                game: self.game,
                id: self.me,
                rev,
            });
        }
        if !over && !self.lost && self.run.is_some() && now - self.last_host > HOST_LOST {
            self.lost = true;
            self.notice = "The leader's connection dropped, so the quest ends here.".into();
            self.add(self.notice.clone(), Tone::Bad);
        }
    }
}

fn tone_of(beat: &Beat) -> Tone {
    match beat {
        Beat::Pick { .. } | Beat::Left { .. } => Tone::Plain,
        Beat::Out { .. } => Tone::Story,
        Beat::Check { ok, .. } => {
            if *ok {
                Tone::Good
            } else {
                Tone::Bad
            }
        }
        Beat::Rest { .. } | Beat::Rise { .. } | Beat::Won => Tone::Good,
        Beat::Hurt { .. } | Beat::Foe { .. } | Beat::Down { .. } => Tone::Bad,
        Beat::Hero { f, .. } => {
            if f & super::engine::B_FUMBLE != 0 {
                Tone::Bad
            } else {
                Tone::Roll
            }
        }
    }
}

#[cfg(test)]
mod tests;
