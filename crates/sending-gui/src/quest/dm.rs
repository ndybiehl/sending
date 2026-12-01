//! The Dungeon Master. It turns the run's numbers and the quest's script
//! into the sentences a table reads. The built-in [`ScriptedDm`] works
//! offline from the quest files. [`Dm`] is the seam where something fancier,
//! such as a language model, could be plugged in later: it is handed the
//! same [`View`] and may write whatever it likes, and the rules in
//! [`crate::quest::engine`] stay exactly as they are.

use super::data::{End, Library, Monster, MoveKind, Quest};
use super::engine::{
    outcome, Beat, FightState, Move, Phase, Run, B_ABILITY, B_ADVANTAGE, B_CRIT, B_FUMBLE, B_HIT,
    B_LUCKY, B_REROLL,
};
use super::kit::{Fx, Skill, NO_CHOICE};

/// Everything a DM may look at.
pub struct View<'a> {
    pub lib: &'a Library,
    pub run: &'a Run,
}

impl<'a> View<'a> {
    pub fn new(lib: &'a Library, run: &'a Run) -> Self {
        View { lib, run }
    }

    pub fn quest(&self) -> Option<&'a Quest> {
        self.lib.quest(&self.run.quest)
    }

    pub fn name(&self, seat: u8) -> String {
        self.run
            .seats
            .get(usize::from(seat))
            .map_or_else(|| "Someone".to_string(), |s| s.profile.name.clone())
    }
}

pub trait Dm {
    /// Title and narration for a scene.
    fn scene(&self, v: &View, scene: usize) -> (String, String);
    /// The words on a choice button.
    fn choice(&self, v: &View, scene: usize, choice: usize) -> String;
    /// A line for one thing that happened. `foe` is the monster in play.
    fn narrate(&self, v: &View, beat: &Beat, foe: Option<&str>) -> String;
    /// What the monster is about to do.
    fn intent(&self, v: &View, fight: &FightState) -> String;
    /// How the fight began.
    fn fight_intro(&self, v: &View, monster: &str) -> String;
    /// The closing story.
    fn epilogue(&self, v: &View) -> String;
    /// The spoils, as a sentence. Empty when there are none.
    fn spoils(&self, v: &View) -> String;
}

#[derive(Clone, Copy, Debug, Default)]
pub struct ScriptedDm;

/// Replace `{tokens}` with this run's names and pick-ups.
pub fn fill(text: &str, v: &View) -> String {
    let Some(quest) = v.quest() else {
        return text.to_string();
    };
    let f = v.run.flavor(quest);
    let mut out = String::with_capacity(text.len() + 32);
    let mut rest = text;
    while let Some(i) = rest.find('{') {
        out.push_str(&rest[..i]);
        let tail = &rest[i + 1..];
        let Some(j) = tail.find('}') else {
            out.push_str(&rest[i..]);
            return out;
        };
        let word = match &tail[..j] {
            "npc" => f.npc.clone(),
            "npc2" => f.npc2.clone(),
            "monster" => f.monster_name(v.lib, quest, f.monster),
            "monster2" => f.monster_name(v.lib, quest, f.monster2),
            "loot" => f.loot.clone(),
            "gold" => f.gold.to_string(),
            "leader" => v.name(0),
            "twist" => quest
                .twists
                .get(f.twist)
                .map(|t| t.text.clone())
                .unwrap_or_default(),
            other => format!("{{{other}}}"),
        };
        out.push_str(&word);
        rest = &tail[j + 1..];
    }
    out.push_str(rest);
    out
}

fn skill_name(k: u8) -> &'static str {
    Skill::ALL.get(usize::from(k)).map_or("luck", |s| s.name())
}

fn move_of(m: Option<&Monster>, k: u8) -> Option<&super::data::MoveDef> {
    m?.moves.get(usize::from(k))
}

impl Dm for ScriptedDm {
    fn scene(&self, v: &View, scene: usize) -> (String, String) {
        let Some(sc) = v.quest().and_then(|q| q.scenes.get(scene)) else {
            return (String::new(), String::new());
        };
        (fill(&sc.title, v), fill(&sc.text, v))
    }

    fn choice(&self, v: &View, scene: usize, choice: usize) -> String {
        v.quest()
            .and_then(|q| q.scenes.get(scene))
            .and_then(|s| s.choices.get(choice))
            .map(|c| fill(&c.label, v))
            .unwrap_or_default()
    }

    fn narrate(&self, v: &View, beat: &Beat, foe: Option<&str>) -> String {
        let quest = v.quest();
        let monster = foe.and_then(|id| v.lib.monster(id));
        let foe_name = monster.map_or("The monster", |m| m.name.as_str());
        match beat {
            Beat::Pick { s, c } => {
                let label = self.choice(v, usize::from(*s), usize::from(*c));
                format!("The party chooses: {label}.")
            }
            Beat::Check {
                w,
                k,
                d,
                m,
                dc,
                ok,
                f,
            } => {
                let who = v.name(*w);
                let mut how = String::new();
                if f & B_ABILITY != 0 {
                    how.push_str(" calling on a special talent");
                }
                if f & B_ADVANTAGE != 0 {
                    how.push_str(" (advantage)");
                }
                if f & B_REROLL != 0 {
                    how.push_str(" and a gear reroll");
                }
                if f & B_LUCKY != 0 {
                    how.push_str(" (lucky!)");
                }
                let verdict = match (*d, ok) {
                    (20, _) => "Natural 20!",
                    (1, _) => "Natural 1.",
                    (_, true) => "Success.",
                    (_, false) => "Not enough.",
                };
                format!(
                    "{who} tries {}{how}: d20 {d} {m:+} = {} against {dc}. {verdict}",
                    skill_name(*k),
                    i32::from(*d) + i32::from(*m)
                )
            }
            Beat::Out { s, c, ok } => quest
                .and_then(|q| outcome(q, *s, *c, *ok))
                .map(|o| fill(&o.text, v))
                .unwrap_or_default(),
            Beat::Hurt { w, n } => {
                if *w == NO_CHOICE {
                    format!("Everyone loses {n} hit points.")
                } else {
                    format!("{} loses {n} hit points.", v.name(*w))
                }
            }
            Beat::Rest { n } => format!("A rest mends {n}% of the party's wounds."),
            Beat::Hero { w, k, t, d, f, n } => {
                let who = v.name(*w);
                let seat = v.run.seats.get(usize::from(*w));
                let sheet = seat.map(|s| s.sheet());
                let target = v.name(*t);
                let hit = f & B_HIT != 0;
                let crit = f & B_CRIT != 0;
                let fumble = f & B_FUMBLE != 0;
                let roll = if *d > 0 {
                    format!(" (d20: {d})")
                } else {
                    String::new()
                };
                match Move::from_code(*k) {
                    Some(Move::Attack) | Some(Move::Ability)
                        if sheet.as_ref().is_some_and(|s| {
                            Move::from_code(*k) == Some(Move::Attack)
                                || matches!(s.kit.ability.fx, Fx::Strike { .. })
                        }) =>
                    {
                        let sheet = sheet.unwrap();
                        let verb = if Move::from_code(*k) == Some(Move::Ability) {
                            sheet.kit.ability.name.to_string()
                        } else {
                            format!("their {}", sheet.weapon_name())
                        };
                        if crit {
                            format!("{who} lands a CRITICAL hit with {verb}{roll} for {n}!")
                        } else if fumble {
                            format!("{who} fumbles with {verb}{roll} and hurts themselves.")
                        } else if hit {
                            format!("{who} strikes with {verb}{roll} for {n}.")
                        } else {
                            format!("{who} misses with {verb}{roll}.")
                        }
                    }
                    Some(Move::Ability) => {
                        let name = sheet.as_ref().map_or("a talent", |s| s.kit.ability.name);
                        match sheet.map(|s| s.kit.ability.fx) {
                            Some(Fx::HealOne(_)) => {
                                format!("{who} uses {name} on {target}, mending {n}.")
                            }
                            Some(Fx::HealAll(_)) => {
                                format!("{who} uses {name}. Everyone mends {n}.")
                            }
                            Some(Fx::Ward(_)) => {
                                format!("{who} casts {name}: hits are softened by {n} this round.")
                            }
                            Some(Fx::Stun(_)) => format!(
                                "{who} uses {name}. {foe_name} reels, takes {n}, and loses its turn."
                            ),
                            _ => format!("{who} uses {name}."),
                        }
                    }
                    Some(Move::Defend) => format!("{who} raises their guard."),
                    Some(Move::Tend) => {
                        let good = if hit { "steady hands" } else { "shaky hands" };
                        format!("{who} tends {target}'s wounds with {good}{roll}: {n} restored.")
                    }
                    Some(Move::Potion) => {
                        format!("{who} gives {target} a healing potion: {n} restored.")
                    }
                    _ => format!("{who} acts."),
                }
            }
            Beat::Foe { k, t, d, f, n } => {
                let mv = move_of(monster, *k);
                let name = mv.map_or("attacks", |m| m.name.as_str());
                let all = *t == NO_CHOICE;
                if all || matches!(mv.map(|m| m.kind), Some(MoveKind::Brace)) {
                    return format!("{foe_name} uses {name} and braces for the next blow.");
                }
                let who = v.name(*t);
                let hit = f & B_HIT != 0;
                if f & B_CRIT != 0 {
                    format!("{foe_name}'s {name} CRITS {who} (d20: {d}) for {n}!")
                } else if hit {
                    format!("{foe_name}'s {name} hits {who} (d20: {d}) for {n}.")
                } else {
                    format!("{foe_name}'s {name} misses {who} (d20: {d}).")
                }
            }
            Beat::Down { w } => format!("{} falls!", v.name(*w)),
            Beat::Rise { w } => format!("{} is back on their feet.", v.name(*w)),
            Beat::Won => format!("{foe_name} is beaten!"),
            Beat::Left { w } => format!("{} has left the table.", v.name(*w)),
        }
    }

    fn intent(&self, v: &View, fight: &FightState) -> String {
        let Some(m) = v.lib.monster(&fight.monster) else {
            return String::new();
        };
        let Some(mv) = m.moves.get(usize::from(fight.intent)) else {
            return String::new();
        };
        mv.tell
            .replace("{monster}", &m.name)
            .replace("{target}", &v.name(fight.target))
    }

    fn fight_intro(&self, v: &View, monster: &str) -> String {
        v.lib
            .monster(monster)
            .map(|m| format!("{} steps up. {}", m.name, m.blurb))
            .unwrap_or_default()
    }

    fn epilogue(&self, v: &View) -> String {
        let Phase::Epilogue { s, c, p, d, e } = v.run.phase else {
            return String::new();
        };
        let Some(quest) = v.quest() else {
            return String::new();
        };
        if s == NO_CHOICE {
            return "The party calls it off and heads home, wiser and a little embarrassed. \
                    The quest will be there if you want to try again."
                .to_string();
        }
        if d {
            let text = outcome(quest, s, c, p)
                .and_then(|o| o.fight.as_ref())
                .map(|f| f.defeat.clone())
                .unwrap_or_else(|| "The party falls.".into());
            return fill(&text, v);
        }
        let _ = e;
        outcome(quest, s, c, p)
            .map(|o| fill(&o.text, v))
            .unwrap_or_default()
    }

    fn spoils(&self, v: &View) -> String {
        let Phase::Epilogue { e, s, .. } = v.run.phase else {
            return String::new();
        };
        let Some(quest) = v.quest() else {
            return String::new();
        };
        let f = v.run.flavor(quest);
        match (End::from_code(e), s) {
            (_, NO_CHOICE) => String::new(),
            (Some(End::Win), _) => format!("Spoils: {} and {} gold.", f.loot, f.gold),
            (Some(End::Partial), _) => format!("Spoils: {} gold.", f.gold / 2),
            _ => String::new(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::quest::engine::{Action, Seat};
    use crate::quest::kit::Profile;
    use sending::hero::{Ancestry, Class};

    fn run(lib: &Library, quest: &str, seed: u64) -> Run {
        let q = lib.quest(quest).unwrap();
        let mut run = Run::new(
            1,
            q,
            seed,
            Seat::new(
                1,
                Profile::new("Thalia", Some(Class::Druid), Some(Ancestry::Elf), 3),
                0,
            ),
        );
        run.join(Seat::new(
            2,
            Profile::new("Brom", Some(Class::Fighter), None, 2),
            0,
        ))
        .unwrap();
        run
    }

    #[test]
    fn every_token_in_every_quest_is_filled_for_every_seed() {
        let lib = Library::builtin();
        let dm = ScriptedDm;
        for q in &lib.quests {
            for seed in 0..25u64 {
                let run = run(&lib, &q.id, seed * 977);
                let v = View::new(&lib, &run);
                for (si, sc) in q.scenes.iter().enumerate() {
                    let (title, text) = dm.scene(&v, si);
                    assert!(!title.is_empty() && !text.is_empty());
                    assert!(
                        !text.contains('{') && !text.contains('}'),
                        "{}: {text}",
                        q.id
                    );
                    for ci in 0..sc.choices.len() {
                        let label = dm.choice(&v, si, ci);
                        assert!(!label.is_empty() && !label.contains('{'), "{label}");
                        for pass in [true, false] {
                            if let Some(o) = outcome(q, si as u8, ci as u8, pass) {
                                let text = fill(&o.text, &v);
                                assert!(!text.contains('{'), "{text}");
                                if let Some(f) = &o.fight {
                                    assert!(!fill(&f.defeat, &v).contains('{'));
                                }
                            }
                        }
                    }
                }
                assert!(!fill(&q.blurb, &v).contains('{'));
            }
        }
    }

    #[test]
    fn tokens_name_this_runs_people_and_things() {
        let lib = Library::builtin();
        let run = run(&lib, "goblin_cave", 5);
        let v = View::new(&lib, &run);
        let q = lib.quest("goblin_cave").unwrap();
        let f = run.flavor(q);
        let s = fill(
            "{npc} meets {npc2} with {loot}, {gold} gold, led by {leader}.",
            &v,
        );
        assert!(s.contains(&f.npc) && s.contains(&f.npc2) && s.contains(&f.loot));
        assert!(s.contains("Thalia"));
        assert_eq!(fill("no tokens here", &v), "no tokens here");
        assert_eq!(fill("odd {unknown} word", &v), "odd {unknown} word");
        assert_eq!(fill("dangling {", &v), "dangling {");
    }

    #[test]
    fn every_beat_the_game_can_make_gets_a_sentence() {
        let lib = Library::builtin();
        let dm = ScriptedDm;
        let mut r = run(&lib, "goblin_cave", 9);
        r.apply(&lib, 0, Action::Begin).unwrap();
        let v = View::new(&lib, &r);
        let beats = [
            Beat::Pick { s: 0, c: 1 },
            Beat::Check {
                w: 0,
                k: 1,
                d: 17,
                m: 3,
                dc: 12,
                ok: true,
                f: 0,
            },
            Beat::Check {
                w: 0,
                k: 1,
                d: 1,
                m: 3,
                dc: 12,
                ok: false,
                f: B_ABILITY | B_REROLL | B_LUCKY | B_ADVANTAGE,
            },
            Beat::Out {
                s: 0,
                c: 1,
                ok: true,
            },
            Beat::Hurt { w: 1, n: 3 },
            Beat::Hurt { w: NO_CHOICE, n: 3 },
            Beat::Rest { n: 25 },
            Beat::Hero {
                w: 1,
                k: Move::Attack.code(),
                t: 255,
                d: 12,
                f: B_HIT,
                n: 7,
            },
            Beat::Hero {
                w: 1,
                k: Move::Attack.code(),
                t: 255,
                d: 20,
                f: B_HIT | B_CRIT,
                n: 12,
            },
            Beat::Hero {
                w: 1,
                k: Move::Attack.code(),
                t: 255,
                d: 1,
                f: B_FUMBLE,
                n: 0,
            },
            Beat::Hero {
                w: 1,
                k: Move::Attack.code(),
                t: 255,
                d: 3,
                f: 0,
                n: 0,
            },
            Beat::Hero {
                w: 0,
                k: Move::Ability.code(),
                t: 255,
                d: 9,
                f: B_HIT,
                n: 9,
            },
            Beat::Hero {
                w: 1,
                k: Move::Defend.code(),
                t: 1,
                d: 0,
                f: 0,
                n: 0,
            },
            Beat::Hero {
                w: 0,
                k: Move::Tend.code(),
                t: 1,
                d: 11,
                f: B_HIT,
                n: 5,
            },
            Beat::Hero {
                w: 0,
                k: Move::Potion.code(),
                t: 1,
                d: 0,
                f: 0,
                n: 10,
            },
            Beat::Foe {
                k: 0,
                t: 1,
                d: 14,
                f: B_HIT,
                n: 5,
            },
            Beat::Foe {
                k: 0,
                t: 1,
                d: 4,
                f: 0,
                n: 0,
            },
            Beat::Foe {
                k: 1,
                t: 0,
                d: 20,
                f: B_HIT | B_CRIT,
                n: 11,
            },
            Beat::Foe {
                k: 2,
                t: NO_CHOICE,
                d: 0,
                f: 0,
                n: 0,
            },
            Beat::Down { w: 1 },
            Beat::Rise { w: 1 },
            Beat::Won,
            Beat::Left { w: 1 },
        ];
        for b in &beats {
            let line = dm.narrate(&v, b, Some("goblin_boss"));
            assert!(!line.is_empty() && !line.contains('{'), "{b:?} -> {line}");
        }
        let no_foe = dm.narrate(&v, &Beat::Won, None);
        assert!(no_foe.contains("monster"));
        let check = dm.narrate(&v, &beats[1], None);
        assert!(check.contains("d20 17 +3 = 20 against 12"), "{check}");
    }

    #[test]
    fn the_monster_announces_what_it_will_do_and_to_whom() {
        let lib = Library::builtin();
        let dm = ScriptedDm;
        let r = run(&lib, "goblin_cave", 9);
        let v = View::new(&lib, &r);
        let m = lib.monster("bugbear").unwrap();
        for (i, mv) in m.moves.iter().enumerate() {
            let fs = FightState {
                monster: "bugbear".into(),
                level: 1,
                party: 2,
                hp: 10,
                round: 1,
                intent: i as u8,
                target: 1,
                ward: 0,
                braced: false,
                stunned: false,
                acts: vec![],
                from: (0, 0, true),
            };
            let said = dm.intent(&v, &fs);
            assert!(
                said.contains("Brom") || !mv.tell.contains("{target}"),
                "{said}"
            );
            assert!(!said.contains('{'));
        }
        assert!(dm.fight_intro(&v, "bugbear").contains("Bugbear"));
    }

    #[test]
    fn epilogues_cover_a_win_a_defeat_and_a_retreat() {
        let lib = Library::builtin();
        let dm = ScriptedDm;
        let mut r = run(&lib, "goblin_cave", 9);
        r.phase = Phase::Epilogue {
            e: 0,
            s: 3,
            c: 1,
            p: true,
            d: false,
        };
        let v = View::new(&lib, &r);
        assert!(!dm.epilogue(&v).is_empty());
        assert!(dm.spoils(&v).starts_with("Spoils:"));
        r.phase = Phase::Epilogue {
            e: 2,
            s: 0,
            c: 3,
            p: true,
            d: true,
        };
        let v = View::new(&lib, &r);
        assert!(!dm.epilogue(&v).is_empty());
        assert_eq!(dm.spoils(&v), "");
        r.phase = Phase::Epilogue {
            e: 2,
            s: NO_CHOICE,
            c: NO_CHOICE,
            p: false,
            d: false,
        };
        let v = View::new(&lib, &r);
        assert!(dm.epilogue(&v).contains("calls it off"));
    }

    #[test]
    fn a_dm_can_be_swapped_for_another() {
        struct Gloomy;
        impl Dm for Gloomy {
            fn scene(&self, _: &View, _: usize) -> (String, String) {
                ("Gloom".into(), "It is dark.".into())
            }
            fn choice(&self, _: &View, _: usize, _: usize) -> String {
                "Sigh".into()
            }
            fn narrate(&self, _: &View, _: &Beat, _: Option<&str>) -> String {
                "Something happened.".into()
            }
            fn intent(&self, _: &View, _: &FightState) -> String {
                "It looms.".into()
            }
            fn fight_intro(&self, _: &View, _: &str) -> String {
                "A fight.".into()
            }
            fn epilogue(&self, _: &View) -> String {
                "The end.".into()
            }
            fn spoils(&self, _: &View) -> String {
                String::new()
            }
        }
        let lib = Library::builtin();
        let r = run(&lib, "goblin_cave", 9);
        let v = View::new(&lib, &r);
        let dms: Vec<Box<dyn Dm>> = vec![Box::new(ScriptedDm), Box::new(Gloomy)];
        assert_eq!(dms[1].scene(&v, 0).0, "Gloom");
        assert_ne!(dms[0].scene(&v, 0).0, "Gloom");
    }
}
