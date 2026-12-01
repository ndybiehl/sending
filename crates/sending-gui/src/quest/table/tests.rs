use super::*;
use crate::quest::kit::Profile;
use crate::quest::rng::Rng;
use sending::hero::{Ancestry, Class};

fn hello(name: &str, class: Option<Class>) -> Hello {
    Hello {
        profile: Profile::new(name, class, Some(Ancestry::Human), 2),
        gear: 0,
    }
}

struct Net {
    lib: Library,
    t: Vec<Table>,
    alive: Vec<bool>,
    now: f64,
    rng: Rng,
    loss: u32,
    sent: usize,
}

impl Net {
    fn new(n: usize, loss: u32) -> Net {
        Net {
            lib: Library::builtin(),
            t: (0..n).map(|i| Table::new(1000 + i as u32)).collect(),
            alive: vec![true; n],
            now: 1.0,
            rng: Rng::new(99),
            loss,
            sent: 0,
        }
    }

    fn step(&mut self, dt: f64) {
        self.now += dt;
        let mut mail: Vec<(usize, String)> = Vec::new();
        for i in 0..self.t.len() {
            if !self.alive[i] {
                continue;
            }
            self.t[i].tick(&self.lib, self.now);
            for m in self.t[i].take_outbox() {
                mail.push((i, m));
            }
        }
        for (from, m) in mail {
            self.sent += 1;
            for to in 0..self.t.len() {
                if to == from || !self.alive[to] {
                    continue;
                }
                if self.loss > 0 && self.rng.below(100) < self.loss {
                    continue;
                }
                self.t[to].receive(&self.lib, self.now, &m);
            }
        }
    }

    fn run_for(&mut self, secs: f64) {
        let end = self.now + secs;
        while self.now < end {
            self.step(0.1);
        }
    }

    fn bots(&mut self) {
        for i in 0..self.t.len() {
            if !self.alive[i] || self.t[i].busy() {
                continue;
            }
            let Some(run) = self.t[i].run().cloned() else {
                continue;
            };
            let Some(me) = self.t[i].my_seat() else {
                continue;
            };
            if self.rng.below(100) > 40 {
                continue;
            }
            let q = self.lib.quest(&run.quest).unwrap().clone();
            let action = match &run.phase {
                Phase::Gather => None,
                Phase::Scene { scene, votes } => {
                    if votes.get(me).copied().unwrap_or(255) == 255 {
                        let sc = &q.scenes[usize::from(*scene)];
                        let open: Vec<usize> = (0..sc.choices.len())
                            .filter(|c| run.gate_open(&sc.choices[*c]))
                            .collect();
                        Some(Action::Vote(open[self.rng.pick(open.len())] as u8))
                    } else {
                        None
                    }
                }
                Phase::Check { roller, .. } => {
                    (usize::from(*roller) == me).then_some(Action::Roll(false))
                }
                Phase::Fight(f) => {
                    let idle = f.acts.get(me).is_none_or(|a| a.0 == 0);
                    (idle && run.seats[me].standing()).then_some(Action::Do(1, 0))
                }
                Phase::Epilogue { .. } => None,
            };
            if let Some(a) = action {
                let _ = self.t[i].act(&self.lib, self.now, a);
            }
        }
    }

    fn all_over(&self) -> bool {
        (0..self.t.len())
            .filter(|i| self.alive[*i])
            .all(|i| self.t[i].run().is_some_and(Run::over) || self.t[i].lost())
    }

    fn play(&mut self, limit: f64) {
        let end = self.now + limit;
        while self.now < end && !self.all_over() {
            self.bots();
            self.step(0.1);
        }
    }

    /// Host starts, the others see the invite and join, then the leader begins.
    fn gather(&mut self, quest: &str) {
        let h = hello("Host", Some(Class::Fighter));
        assert!(self.t[0].start(&self.lib, quest, h, 0xABCDEF123, self.now));
        self.run_for(1.0);
        for i in 1..self.t.len() {
            let game = self.t[i].invites().first().expect("an invite arrives").game;
            let who = hello(
                &format!("Guest{i}"),
                [Some(Class::Druid), Some(Class::Rogue), None][i % 3],
            );
            assert!(self.t[i].accept(self.now, game, who));
        }
        self.run_for(6.0);
        assert_eq!(self.t[0].run().unwrap().seats.len(), self.t.len());
        self.t[0].act(&self.lib, self.now, Action::Begin).unwrap();
    }
}

#[test]
fn three_windows_play_a_quest_and_end_in_the_same_place() {
    let mut net = Net::new(3, 0);
    net.gather("goblin_cave");
    net.play(900.0);
    assert!(net.all_over(), "quest did not finish");
    net.run_for(2.0);
    let host = net.t[0].run().unwrap().clone();
    for i in 1..3 {
        assert_eq!(net.t[i].run().unwrap(), &host, "window {i} differs");
    }
    for i in 0..3 {
        let first = net.t[i].take_reward();
        assert!(first.is_some_and(|r| r.xp > 0), "window {i} got no reward");
        assert_eq!(net.t[i].take_reward(), None, "paid twice");
        assert!(net.t[i].journal().count() > 3);
    }
    assert!(
        net.t[2].journal().any(|l| l.text.contains("d20")),
        "rolls are narrated everywhere"
    );
}

#[test]
fn a_fifth_of_the_messages_going_missing_changes_nothing() {
    for (loss, seed) in [(20u32, 1u64), (35, 2)] {
        let mut net = Net::new(3, loss);
        net.rng = Rng::new(seed);
        net.gather("haunted_mill");
        net.play(1500.0);
        assert!(net.all_over(), "loss {loss}: quest did not finish");
        net.run_for(30.0);
        let host = net.t[0].run().unwrap().clone();
        for i in 1..3 {
            assert_eq!(net.t[i].run().unwrap(), &host, "loss {loss}: window {i}");
        }
    }
}

#[test]
fn the_same_action_arriving_twice_counts_once() {
    let mut net = Net::new(2, 0);
    net.gather("tavern_brawl");
    net.run_for(2.0);
    let game = net.t[0].run().unwrap().game;
    let guest = net.t[1].me();
    let vote = Msg::Act {
        game,
        id: guest,
        seq: 5,
        action: Action::Vote(1),
    }
    .encode();
    net.t[0].receive(&net.lib, net.now, &vote);
    let rev = net.t[0].run().unwrap().rev;
    let beats = net.t[0].run().unwrap().beats;
    net.t[0].receive(&net.lib, net.now, &vote);
    net.t[0].receive(&net.lib, net.now, &vote);
    assert_eq!(net.t[0].run().unwrap().rev, rev);
    assert_eq!(net.t[0].run().unwrap().beats, beats);
    let late = Msg::Act {
        game,
        id: guest,
        seq: 4,
        action: Action::Vote(0),
    }
    .encode();
    net.t[0].receive(&net.lib, net.now, &late);
    assert_eq!(
        net.t[0].run().unwrap().rev,
        rev,
        "an older action is ignored"
    );
}

#[test]
fn strangers_and_bad_actions_are_turned_away_politely() {
    let mut net = Net::new(2, 0);
    net.gather("tavern_brawl");
    net.run_for(1.0);
    let game = net.t[0].run().unwrap().game;
    net.t[0].take_outbox();
    let stranger = Msg::Act {
        game,
        id: 424242,
        seq: 1,
        action: Action::Begin,
    }
    .encode();
    net.t[0].receive(&net.lib, net.now, &stranger);
    let out = net.t[0].take_outbox();
    assert!(out
        .iter()
        .any(|m| matches!(Msg::parse(m), Some(Msg::No { id: 424242, .. }))));
    let rev = net.t[0].run().unwrap().rev;
    let cheat = Msg::Act {
        game,
        id: net.t[1].me(),
        seq: 9,
        action: Action::Begin,
    }
    .encode();
    net.t[0].receive(&net.lib, net.now, &cheat);
    let out = net.t[0].take_outbox();
    assert!(out.iter().any(|m| matches!(Msg::parse(m), Some(Msg::No { why, .. }) if why == Reject::Phase as u8 || why == Reject::NotLeader as u8)));
    assert!(net.t[0].run().unwrap().rev >= rev);
    let wrong_game = Msg::Act {
        game: game ^ 1,
        id: net.t[1].me(),
        seq: 10,
        action: Action::Lock,
    }
    .encode();
    net.t[0].take_outbox();
    net.t[0].receive(&net.lib, net.now, &wrong_game);
    assert!(net.t[0].take_outbox().is_empty());
    for junk in [
        "~Q1 S 1 2 0 1 {\"not\": \"a run\"}",
        "~Q1 S 9 9 0 1 ",
        "plain chat",
    ] {
        net.t[1].receive(&net.lib, net.now, junk);
        net.t[0].receive(&net.lib, net.now, junk);
    }
    assert!(net.t[1].run().is_some());
}

#[test]
fn a_late_joiner_is_told_the_quest_already_began() {
    let mut net = Net::new(3, 0);
    let h = hello("Host", None);
    net.t[0].start(&net.lib, "goblin_cave", h, 77, net.now);
    net.run_for(1.0);
    let game = net.t[2].invites()[0].game;
    net.t[1].accept(net.now, game, hello("Guest", None));
    net.run_for(5.0);
    net.t[0].act(&net.lib, net.now, Action::Begin).unwrap();
    net.run_for(1.0);
    assert!(net.t[2].invites().is_empty(), "no invite once it has begun");
    assert!(!net.t[2].accept(net.now, game, hello("Late", None)));
    let late = Msg::Join {
        game,
        id: 9999,
        hello: hello("Late", None),
    }
    .encode();
    net.t[0].take_outbox();
    net.t[0].receive(&net.lib, net.now, &late);
    assert!(net.t[0]
        .take_outbox()
        .iter()
        .any(|m| matches!(Msg::parse(m), Some(Msg::No { id: 9999, .. }))));
}

#[test]
fn the_party_is_capped_and_the_extra_player_is_told() {
    let mut net = Net::new(1, 0);
    net.t[0].start(&net.lib, "goblin_cave", hello("Host", None), 5, net.now);
    let game = net.t[0].run().unwrap().game;
    for k in 0..7u32 {
        let m = Msg::Join {
            game,
            id: 500 + k,
            hello: hello("Pal", None),
        }
        .encode();
        net.t[0].receive(&net.lib, net.now, &m);
    }
    assert_eq!(net.t[0].run().unwrap().seats.len(), MAX_SEATS);
    assert!(net.t[0]
        .take_outbox()
        .iter()
        .any(|m| matches!(Msg::parse(m), Some(Msg::No { why, .. }) if why == Reject::Full as u8)));
}

#[test]
fn a_guest_who_vanishes_is_dropped_and_the_others_carry_on() {
    let mut net = Net::new(3, 0);
    net.gather("goblin_cave");
    net.run_for(1.0);
    net.alive[2] = false;
    net.play(900.0);
    assert!(net.all_over());
    let host = net.t[0].run().unwrap();
    assert!(host.seats[2].gone(), "the missing hero was dropped");
    assert!(host.recent.iter().any(|b| matches!(b, Beat::Left { w: 2 })) || host.beats > 0);
    assert!(net.t[0].take_reward().is_some());
    assert!(net.t[1].take_reward().is_some());
}

#[test]
fn a_guest_who_leaves_on_purpose_is_dropped_at_once() {
    let mut net = Net::new(2, 0);
    net.gather("goblin_cave");
    net.run_for(1.0);
    let lib = net.lib.clone();
    let reward = net.t[1].leave(&lib, net.now);
    assert!(reward.is_some());
    assert_eq!(net.t[1].role(), Role::Idle);
    net.run_for(0.5);
    assert!(net.t[0].run().unwrap().seats[1].gone());
}

#[test]
fn if_the_leader_vanishes_everyone_else_is_told_and_paid_something() {
    let mut net = Net::new(3, 0);
    net.gather("goblin_cave");
    net.run_for(1.0);
    net.alive[0] = false;
    net.run_for(HOST_LOST + 4.0);
    for i in 1..3 {
        assert!(net.t[i].lost(), "window {i} should know");
        assert!(net.t[i].notice().contains("leader"));
        let r = net.t[i].take_reward().expect("a consolation reward");
        assert!(r.xp > 0);
        assert!(net.t[i].take_reward().is_none());
    }
}

#[test]
fn the_leader_calling_it_off_ends_the_quest_for_everyone() {
    let mut net = Net::new(3, 0);
    net.gather("goblin_cave");
    net.run_for(1.0);
    let lib = net.lib.clone();
    let paid = net.t[0].leave(&lib, net.now);
    assert!(paid.is_some());
    net.run_for(1.0);
    for i in 1..3 {
        assert!(net.t[i].run().unwrap().over());
        assert!(net.t[i].journal().any(|l| l.text.contains("calls it off")));
    }
}

#[test]
fn a_different_version_of_a_quest_cannot_be_joined() {
    let mut net = Net::new(2, 0);
    let mut other = net.lib.clone();
    other.quests.iter_mut().for_each(|q| q.rev += 1);
    net.t[0].start(&net.lib, "goblin_cave", hello("Host", None), 5, net.now);
    net.t[0].tick(&net.lib, net.now);
    for m in net.t[0].take_outbox() {
        net.t[1].receive(&other, net.now, &m);
    }
    assert_eq!(net.t[1].invites().len(), 1);
    assert!(!net.t[1].invites()[0].playable);
    let game = net.t[1].invites()[0].game;
    assert!(!net.t[1].accept(net.now, game, hello("Guest", None)));
}

#[test]
fn invites_fade_and_a_silent_host_leaves_the_joiner_with_a_note() {
    let mut net = Net::new(2, 0);
    net.t[0].start(&net.lib, "goblin_cave", hello("Host", None), 5, net.now);
    net.run_for(1.0);
    let game = net.t[1].invites()[0].game;
    net.t[1].accept(net.now, game, hello("Guest", None));
    net.alive[0] = false;
    net.run_for(GIVE_UP + 2.0);
    assert_eq!(net.t[1].role(), Role::Idle);
    assert!(net.t[1].notice().contains("answered"));
    net.run_for(15.0);
    assert!(net.t[1].invites().is_empty());
}

#[test]
fn rolls_for_the_dice_overlay_come_with_the_seat_that_threw_them() {
    let mut net = Net::new(2, 0);
    net.gather("goblin_cave");
    net.play(900.0);
    let rolls = net.t[1].take_rolls();
    assert!(!rolls.is_empty());
    assert!(rolls
        .iter()
        .all(|r| (1..=20).contains(&r.die) && r.seat < 2));
    assert!(rolls.iter().any(|r| r.check));
    assert!(net.t[1].take_rolls().is_empty());
}

#[test]
fn a_solo_hero_plays_without_anyone_else() {
    let mut net = Net::new(1, 0);
    net.t[0].start(
        &net.lib,
        "dragon_egg",
        hello("Solo", Some(Class::Rogue)),
        31337,
        net.now,
    );
    net.run_for(0.5);
    net.t[0].act(&net.lib, net.now, Action::Begin).unwrap();
    net.play(900.0);
    assert!(net.all_over());
    assert!(net.t[0].take_reward().is_some());
}

#[test]
fn a_quest_nobody_touches_decides_for_itself_in_the_end() {
    let mut net = Net::new(1, 0);
    net.t[0].start(&net.lib, "goblin_cave", hello("Sleepy", None), 8, net.now);
    net.run_for(0.5);
    net.t[0].act(&net.lib, net.now, Action::Begin).unwrap();
    let before = net.t[0].run().unwrap().rev;
    net.run_for(IDLE_HURRY + 5.0);
    assert!(
        net.t[0].run().unwrap().rev > before,
        "the DM moved things along"
    );
}
