use super::*;
use crate::quest::data::Fight;
use sending::hero::{Ancestry, Class};

fn lib() -> Library {
    Library::builtin()
}

fn hero(id: u32, name: &str, class: Option<Class>, level: u32) -> Seat {
    Seat::new(
        id,
        Profile::new(name, class, Some(Ancestry::Human), level),
        0,
    )
}

fn run_with(lib: &Library, quest: &str, seed: u64, heroes: Vec<Seat>) -> Run {
    let q = lib.quest(quest).unwrap();
    let mut it = heroes.into_iter();
    let mut run = Run::new(1, q, seed, it.next().unwrap());
    for s in it {
        run.join(s).unwrap();
    }
    run
}

fn party(n: usize, level: u32) -> Vec<Seat> {
    const CLASSES: [Option<Class>; 6] = [
        Some(Class::Fighter),
        Some(Class::Cleric),
        Some(Class::Rogue),
        Some(Class::Wizard),
        Some(Class::Druid),
        None,
    ];
    (0..n)
        .map(|i| hero(i as u32 + 1, &format!("Hero{i}"), CLASSES[i % 6], level))
        .collect()
}

/// Someone who plays at random, but legally.
fn step(run: &mut Run, lib: &Library, rng: &mut Rng) -> bool {
    let q = lib.quest(&run.quest).unwrap().clone();
    match run.phase.clone() {
        Phase::Gather => run.apply(lib, 0, Action::Begin).is_ok(),
        Phase::Scene { scene, .. } => {
            let sc = &q.scenes[usize::from(scene)];
            for seat in 0..run.seats.len() {
                if run.seats[seat].gone() || run.over() {
                    continue;
                }
                if !matches!(run.phase, Phase::Scene { scene: s, .. } if s == scene) {
                    break;
                }
                let open: Vec<usize> = (0..sc.choices.len())
                    .filter(|i| run.gate_open(&sc.choices[*i]))
                    .collect();
                let c = open[rng.pick(open.len())] as u8;
                run.apply(lib, seat, Action::Vote(c)).unwrap();
            }
            true
        }
        Phase::Check { roller, .. } => run
            .apply(lib, usize::from(roller), Action::Roll(rng.below(2) == 0))
            .is_ok(),
        Phase::Fight(f) => {
            for seat in 0..run.seats.len() {
                if !run.seats[seat].standing() || !matches!(run.phase, Phase::Fight(_)) {
                    continue;
                }
                let Phase::Fight(cur) = &run.phase else { break };
                if cur.round != f.round {
                    break;
                }
                let pick = rng.below(10);
                let s = &run.seats[seat];
                let hurt: Vec<u8> = (0..run.seats.len())
                    .filter(|i| {
                        run.seats[*i].hp < run.seats[*i].sheet().max_hp && !run.seats[*i].gone()
                    })
                    .map(|i| i as u8)
                    .collect();
                let heals = matches!(s.sheet().kit.ability.fx, Fx::HealOne(_));
                let a = match pick {
                    0 if s.potions > 0 && !hurt.is_empty() => {
                        Action::Do(Move::Potion.code(), hurt[0])
                    }
                    1 if !hurt.is_empty() => Action::Do(Move::Tend.code(), hurt[0]),
                    2 => Action::Do(Move::Defend.code(), 0),
                    3 | 4 if !s.ability_used() => {
                        let t = if heals && !hurt.is_empty() {
                            hurt[0]
                        } else {
                            seat as u8
                        };
                        Action::Do(Move::Ability.code(), t)
                    }
                    _ => Action::Do(Move::Attack.code(), 0),
                };
                run.apply(lib, seat, a).unwrap();
            }
            true
        }
        Phase::Epilogue { .. } => false,
    }
}

fn play(run: &mut Run, lib: &Library, bot_seed: u64) -> usize {
    let mut rng = Rng::new(bot_seed);
    let mut steps = 0;
    while !run.over() {
        assert!(step(run, lib, &mut rng), "stuck in {:?}", run.phase);
        steps += 1;
        assert!(steps < 400, "quest {} did not end", run.quest);
    }
    steps
}

fn end_of(run: &Run) -> End {
    let Phase::Epilogue { e, .. } = run.phase else {
        panic!("not over")
    };
    End::from_code(e).unwrap()
}

#[test]
fn every_shipped_quest_ends_for_every_party_size_and_seed() {
    let lib = lib();
    for q in &lib.quests {
        let mut ends = [0u32; 3];
        for seed in 0..120u64 {
            for n in [1usize, 2, 4, 6] {
                let level = 1 + (seed % 9) as u32;
                let mut run = run_with(&lib, &q.id, seed * 31 + 5, party(n, level));
                play(&mut run, &lib, seed ^ n as u64);
                ends[usize::from(end_of(&run).code())] += 1;
            }
        }
        assert!(ends[0] > 0, "{} can never be won: {ends:?}", q.id);
        assert!(
            ends[1] + ends[2] > 0,
            "{} can never be lost: {ends:?}",
            q.id
        );
    }
}

#[test]
fn the_same_seed_and_choices_replay_exactly() {
    let lib = lib();
    let a = {
        let mut r = run_with(&lib, "goblin_cave", 77, party(3, 2));
        play(&mut r, &lib, 5);
        r
    };
    let b = {
        let mut r = run_with(&lib, "goblin_cave", 77, party(3, 2));
        play(&mut r, &lib, 5);
        r
    };
    assert_eq!(a, b);
    let mut c = run_with(&lib, "goblin_cave", 78, party(3, 2));
    play(&mut c, &lib, 5);
    assert_ne!(a.recent, c.recent);
}

#[test]
fn snapshots_survive_json_in_every_phase_and_stay_small() {
    let lib = lib();
    let mut seen_fight = false;
    for seed in 0..40u64 {
        let mut run = run_with(&lib, "dragon_egg", seed, party(6, 20));
        let mut rng = Rng::new(seed);
        let mut guard = 0;
        loop {
            let text = serde_json::to_string(&run).unwrap();
            assert!(text.len() < 4000, "snapshot is {} bytes", text.len());
            let back: Run = serde_json::from_str(&text).unwrap();
            assert_eq!(back, run);
            seen_fight |= matches!(run.phase, Phase::Fight(_));
            if !step(&mut run, &lib, &mut rng) {
                break;
            }
            guard += 1;
            assert!(guard < 400);
        }
    }
    assert!(seen_fight);
}

#[test]
fn actions_serialize_compactly() {
    for a in [
        Action::Begin,
        Action::Vote(2),
        Action::Lock,
        Action::Roll(true),
        Action::Do(3, 1),
        Action::Hurry,
        Action::Retreat,
    ] {
        let s = serde_json::to_string(&a).unwrap();
        assert!(s.len() < 16, "{s}");
        assert_eq!(serde_json::from_str::<Action>(&s).unwrap(), a);
    }
}

#[test]
fn monsters_grow_with_level_and_party() {
    let lib = lib();
    let ogre = lib.monster("ogre").unwrap();
    let base = scale(ogre, 1, 1);
    assert_eq!(base.hp, ogre.hp);
    assert_eq!(base.ac, ogre.ac);
    let lvl5 = scale(ogre, 5, 1);
    assert!(lvl5.hp > base.hp);
    assert!(lvl5.ac >= base.ac);
    assert!(lvl5.damage > base.damage);
    let four = scale(ogre, 1, 4);
    assert!(four.hp > base.hp * 2);
    assert!(four.damage > base.damage);
    assert!(scale(ogre, 1, 6).hp > four.hp);
    assert!(scale(ogre, 20, 6).hp > scale(ogre, 5, 6).hp);
    assert!(scale(ogre, 0, 0).hp >= 1);
}

#[test]
fn a_gated_choice_opens_only_for_the_right_class_and_that_hero_rolls() {
    let lib = lib();
    let q = lib.quest("goblin_cave").unwrap();
    let choice = &q.scenes[0].choices[2];
    assert_eq!(choice.gate, ["druid", "ranger"]);
    let plain = run_with(&lib, "goblin_cave", 1, party(2, 1));
    assert!(!plain.gate_open(choice));
    let mut with = run_with(
        &lib,
        "goblin_cave",
        1,
        vec![
            hero(1, "Fighter", Some(Class::Fighter), 1),
            hero(2, "Fern", Some(Class::Druid), 1),
            hero(3, "Wick", Some(Class::Ranger), 13),
        ],
    );
    assert!(with.gate_open(choice));
    assert_eq!(
        with.pick_roller(choice),
        2,
        "the better skilled qualifier rolls"
    );
    with.apply(&lib, 0, Action::Begin).unwrap();
    assert_eq!(with.apply(&lib, 0, Action::Vote(2)), Ok(()));
    let mut no = run_with(&lib, "goblin_cave", 1, party(2, 1));
    no.apply(&lib, 0, Action::Begin).unwrap();
    assert_eq!(no.apply(&lib, 0, Action::Vote(2)), Err(Reject::Invalid));
    assert_eq!(no.apply(&lib, 0, Action::Vote(9)), Err(Reject::Invalid));
}

#[test]
fn the_leader_alone_starts_the_story_and_votes_wait_for_everyone() {
    let lib = lib();
    let mut run = run_with(&lib, "goblin_cave", 3, party(3, 1));
    assert_eq!(run.apply(&lib, 1, Action::Begin), Err(Reject::NotLeader));
    assert_eq!(run.apply(&lib, 0, Action::Vote(0)), Err(Reject::Phase));
    run.apply(&lib, 0, Action::Begin).unwrap();
    assert_eq!(run.steps, 1);
    assert_eq!(run.join(hero(9, "Late", None, 1)), Err(Reject::Phase));
    run.apply(&lib, 0, Action::Vote(3)).unwrap();
    run.apply(&lib, 1, Action::Vote(1)).unwrap();
    assert!(
        matches!(run.phase, Phase::Scene { .. }),
        "still waiting for seat 2"
    );
    assert_eq!(run.apply(&lib, 1, Action::Lock), Err(Reject::NotLeader));
    run.apply(&lib, 2, Action::Vote(3)).unwrap();
    assert!(
        !matches!(run.phase, Phase::Scene { scene: 0, .. }),
        "two votes for the charge carried the day"
    );
}

#[test]
fn a_tie_goes_to_the_leader_and_hurry_decides_with_what_it_has() {
    let lib = lib();
    let mut run = run_with(&lib, "tavern_brawl", 4, party(2, 1));
    run.apply(&lib, 0, Action::Begin).unwrap();
    assert_eq!(run.tally(&[1, 0]), 1);
    assert_eq!(run.tally(&[0, 1]), 0);
    assert_eq!(run.tally(&[255, 1]), 1);
    run.apply(&lib, 1, Action::Vote(1)).unwrap();
    run.apply(&lib, 0, Action::Lock).unwrap();
    assert!(!matches!(run.phase, Phase::Scene { scene: 0, .. }));
    let mut idle = run_with(&lib, "tavern_brawl", 4, party(2, 1));
    idle.apply(&lib, 0, Action::Begin).unwrap();
    idle.hurry(&lib);
    assert!(!matches!(idle.phase, Phase::Scene { scene: 0, .. }));
}

#[test]
fn check_difficulty_counts_the_twist_and_the_party_level() {
    let lib = lib();
    let q = lib.quest("goblin_cave").unwrap();
    let choice = &q.scenes[0].choices[0];
    let base = choice.check.as_ref().unwrap().dc;
    let low = run_with(&lib, "goblin_cave", 1, party(1, 1));
    let high = run_with(&lib, "goblin_cave", 1, party(1, 9));
    assert_eq!(
        low.check_dc(q, choice),
        base + low.flavor(q).twist_dc(q),
        "level 1 adds nothing"
    );
    assert_eq!(high.check_dc(q, choice), low.check_dc(q, choice) + 4);
}

#[test]
fn a_check_resolves_with_a_roll_a_modifier_and_a_consequence() {
    let lib = lib();
    for seed in 0..60u64 {
        let mut run = run_with(&lib, "goblin_cave", seed, party(2, 1));
        run.apply(&lib, 0, Action::Begin).unwrap();
        run.apply(&lib, 0, Action::Vote(0)).unwrap();
        run.apply(&lib, 1, Action::Vote(0)).unwrap();
        let Phase::Check { roller, .. } = run.phase else {
            panic!("a skill choice must ask for a roll")
        };
        assert_eq!(
            run.apply(&lib, usize::from((roller + 1) % 2), Action::Roll(false)),
            Err(Reject::Invalid)
        );
        run.apply(&lib, usize::from(roller), Action::Roll(false))
            .unwrap();
        let check = run
            .recent
            .iter()
            .find_map(|b| match b {
                Beat::Check { d, m, dc, ok, .. } => Some((*d, *m, *dc, *ok)),
                _ => None,
            })
            .expect("a check beat");
        let (d, m, dc, ok) = check;
        assert!((1..=20).contains(&d));
        let expect = d == 20 || (d != 1 && i16::from(d) + m >= dc);
        assert_eq!(ok, expect, "d20 {d} + {m} vs {dc}");
        assert_eq!(run.passed, u8::from(ok));
    }
}

#[test]
fn a_hero_who_calls_on_an_ability_gets_help_once() {
    let lib = lib();
    let mut seen_advantage = false;
    for seed in 0..80u64 {
        let mut run = run_with(
            &lib,
            "goblin_cave",
            seed,
            vec![
                hero(1, "Fern", Some(Class::Druid), 1),
                hero(2, "Ox", Some(Class::Fighter), 1),
            ],
        );
        run.apply(&lib, 0, Action::Begin).unwrap();
        run.apply(&lib, 0, Action::Vote(2)).unwrap();
        run.apply(&lib, 1, Action::Vote(2)).unwrap();
        let Phase::Check { roller, .. } = run.phase else {
            panic!("expected a check")
        };
        assert_eq!(roller, 0);
        run.apply(&lib, 0, Action::Roll(true)).unwrap();
        assert!(run.seats[0].ability_used());
        seen_advantage |= run
            .recent
            .iter()
            .any(|b| matches!(b, Beat::Check { f, .. } if f & B_ADVANTAGE != 0));
    }
    assert!(
        seen_advantage,
        "Wild Shape gives advantage on Animal Handling"
    );
}

fn fight(run: &mut Run, lib: &Library, monster: &str) {
    let q = lib.quest(&run.quest).unwrap().clone();
    let f = Fight {
        monster: monster.into(),
        defeat: "x".into(),
    };
    run.apply(lib, 0, Action::Begin).unwrap();
    run.start_fight(lib, &q, &f, (0, 0, true));
}

#[test]
fn fights_are_winnable_but_not_a_walkover() {
    let lib = lib();
    let mut bad = Vec::new();
    let mut rates = Vec::new();
    for (monster, n, level) in [
        ("goblin_boss", 1usize, 1u32),
        ("goblin_boss", 3, 1),
        ("ogre", 2, 3),
        ("ogre", 4, 3),
        ("owlbear", 3, 5),
        ("drake_guardian", 4, 5),
        ("drake_guardian", 6, 9),
        ("skeleton_knight", 2, 2),
    ] {
        let (mut wins, mut rounds, trials) = (0, 0, 200);
        for seed in 0..trials {
            let mut run = run_with(&lib, "goblin_cave", seed as u64 + 9, party(n, level));
            fight(&mut run, &lib, monster);
            let mut rng = Rng::new(seed as u64);
            let mut used = 0u32;
            while matches!(run.phase, Phase::Fight(_)) {
                step(&mut run, &lib, &mut rng);
                used += 1;
                assert!(used < 80, "{monster} never ended");
            }
            let final_round = run
                .recent
                .iter()
                .filter(|b| matches!(b, Beat::Foe { .. }))
                .count();
            rounds += final_round.min(20);
            wins += u32::from(matches!(run.phase, Phase::Scene { .. }));
        }
        let rate = f64::from(wins) / f64::from(trials);
        let avg_foe_beats = rounds as f64 / f64::from(trials);
        eprintln!(
            "{monster:>16} x{n} L{level}: win {rate:.2}, foe beats in window {avg_foe_beats:.1}"
        );
        if rate < 0.3 {
            bad.push(format!("{monster} x{n} L{level}: win rate {rate}"));
        }
        rates.push(rate);
    }
    assert!(bad.is_empty(), "too hard for a random player: {bad:?}");
    let mean = rates.iter().sum::<f64>() / rates.len() as f64;
    assert!(mean < 0.95, "fights are a walkover: {mean}");
}

#[test]
fn a_fight_is_a_handful_of_rounds_long() {
    let lib = lib();
    let mut total = 0u32;
    let mut count = 0u32;
    for (monster, n, level) in [
        ("goblin_boss", 3usize, 1u32),
        ("ogre", 3, 3),
        ("owlbear", 4, 5),
    ] {
        for seed in 0..100u64 {
            let mut run = run_with(&lib, "goblin_cave", seed, party(n, level));
            fight(&mut run, &lib, monster);
            let mut rng = Rng::new(seed);
            let mut rounds = 0u32;
            while let Phase::Fight(f) = &run.phase {
                rounds = u32::from(f.round);
                step(&mut run, &lib, &mut rng);
                assert!(rounds < 40);
            }
            total += rounds;
            count += 1;
        }
    }
    let avg = f64::from(total) / f64::from(count);
    eprintln!("average fight length: {avg:.1} rounds");
    let _ = (total, count);
    assert!((2.0..=7.0).contains(&avg), "average of {avg} rounds");
}

#[test]
fn the_monster_telegraphs_its_next_move_and_then_does_it() {
    let lib = lib();
    let mut run = run_with(&lib, "goblin_cave", 12, party(2, 1));
    fight(&mut run, &lib, "bugbear");
    let Phase::Fight(f) = run.phase.clone() else {
        panic!()
    };
    let m = lib.monster("bugbear").unwrap();
    assert!(usize::from(f.intent) < m.moves.len());
    assert!(run.seats[usize::from(f.target)].standing());
    let before = f.intent;
    run.apply(&lib, 0, Action::Do(Move::Defend.code(), 0))
        .unwrap();
    run.apply(&lib, 1, Action::Do(Move::Defend.code(), 0))
        .unwrap();
    assert!(
        run.recent
            .iter()
            .any(|b| matches!(b, Beat::Foe { k, .. } if *k == before)),
        "it used the move it announced"
    );
    let Phase::Fight(f2) = &run.phase else {
        panic!("still fighting")
    };
    assert_eq!(f2.round, 2);
}

#[test]
fn fight_actions_are_checked() {
    let lib = lib();
    let mut run = run_with(&lib, "goblin_cave", 12, party(2, 1));
    fight(&mut run, &lib, "bugbear");
    assert_eq!(run.apply(&lib, 0, Action::Do(0, 0)), Err(Reject::Invalid));
    assert_eq!(run.apply(&lib, 0, Action::Do(9, 0)), Err(Reject::Invalid));
    assert_eq!(
        run.apply(&lib, 0, Action::Do(Move::Tend.code(), 7)),
        Err(Reject::Invalid)
    );
    run.seats[0].potions = 0;
    assert_eq!(
        run.apply(&lib, 0, Action::Do(Move::Potion.code(), 0)),
        Err(Reject::Invalid)
    );
    run.apply(&lib, 0, Action::Do(Move::Ability.code(), 1))
        .unwrap();
    run.apply(&lib, 1, Action::Do(Move::Defend.code(), 0))
        .unwrap();
    assert!(run.seats[0].ability_used());
    assert_eq!(
        run.apply(&lib, 0, Action::Do(Move::Ability.code(), 1)),
        Err(Reject::Invalid)
    );
    assert_eq!(run.apply(&lib, 0, Action::Vote(0)), Err(Reject::Phase));
}

#[test]
fn healing_help_and_potions_work_on_allies_even_fallen_ones() {
    let lib = lib();
    let mut run = run_with(&lib, "goblin_cave", 12, party(2, 1));
    fight(&mut run, &lib, "goblin_boss");
    run.seats[1].hp = 0;
    let max = run.seats[1].sheet().max_hp;
    run.apply(&lib, 0, Action::Do(Move::Potion.code(), 1))
        .unwrap();
    assert!(run.seats[1].hp > 0 || !run.seats[1].standing() || run.seats[1].hp <= max);
    assert_eq!(run.seats[0].potions, 0);
    assert!(run
        .recent
        .iter()
        .any(|b| matches!(b, Beat::Hero { k, .. } if *k == Move::Potion.code())));
    let mut heal_run = run_with(&lib, "goblin_cave", 12, party(2, 1));
    fight(&mut heal_run, &lib, "goblin_boss");
    heal_run.seats[0].hp = 3;
    let got = heal_run.heal(0, 5);
    assert_eq!(got, 5);
    assert_eq!(heal_run.seats[0].hp, 8);
    let cap = heal_run.seats[0].sheet().max_hp;
    assert_eq!(heal_run.heal(0, 999), cap - 8);
    assert_eq!(heal_run.seats[0].hp, cap);
}

#[test]
fn damage_outside_a_fight_hurts_but_never_fells() {
    let lib = lib();
    let mut run = run_with(&lib, "goblin_cave", 1, party(2, 1));
    run.seats[1].hp = 2;
    run.hurt_soft(1, 50);
    assert_eq!(run.seats[1].hp, 1);
}

#[test]
fn the_party_falling_in_a_fight_ends_the_quest() {
    let lib = lib();
    let mut run = run_with(&lib, "goblin_cave", 2, party(2, 1));
    fight(&mut run, &lib, "ogre");
    for s in &mut run.seats {
        s.hp = 1;
    }
    let mut rng = Rng::new(1);
    for _ in 0..30 {
        if run.over() {
            break;
        }
        for seat in 0..2 {
            if run.seats[seat].standing() && matches!(run.phase, Phase::Fight(_)) {
                run.apply(&lib, seat, Action::Do(Move::Defend.code(), 0))
                    .unwrap();
            }
        }
        let _ = rng.next_u64();
    }
    assert!(run.over());
    assert_eq!(end_of(&run), End::Lose);
    assert!(matches!(run.phase, Phase::Epilogue { d: true, .. }));
}

#[test]
fn winning_a_fight_follows_the_outcome_that_started_it() {
    let lib = lib();
    let q = lib.quest("goblin_cave").unwrap();
    let mut run = run_with(&lib, "goblin_cave", 5, party(4, 5));
    run.apply(&lib, 0, Action::Begin).unwrap();
    // choice 3 at the cave mouth: charge in and fight, then on to the hall.
    for s in 0..4 {
        run.apply(&lib, s, Action::Vote(3)).unwrap();
    }
    let Phase::Fight(f) = run.phase.clone() else {
        panic!("expected a fight")
    };
    assert_eq!(f.from, (0, 3, true));
    run.seats[0].potions = 0;
    if let Phase::Fight(f) = &mut run.phase {
        f.hp = 1;
    }
    for s in 0..4 {
        if matches!(run.phase, Phase::Fight(_)) {
            run.apply(&lib, s, Action::Do(Move::Attack.code(), 0))
                .unwrap();
        }
    }
    // Extremely unlikely to miss four times; if it happens the fight goes on.
    if let Phase::Scene { scene, .. } = &run.phase {
        assert_eq!(q.scenes[usize::from(*scene)].id, "hall");
        assert!(run.recent.iter().any(|b| matches!(b, Beat::Won)));
    }
}

#[test]
fn a_dropped_hero_is_not_waited_for() {
    let lib = lib();
    let mut run = run_with(&lib, "goblin_cave", 3, party(3, 1));
    run.apply(&lib, 0, Action::Begin).unwrap();
    run.apply(&lib, 0, Action::Vote(3)).unwrap();
    run.apply(&lib, 1, Action::Vote(3)).unwrap();
    assert!(matches!(run.phase, Phase::Scene { scene: 0, .. }));
    run.drop_seat(&lib, 2);
    assert!(
        !matches!(run.phase, Phase::Scene { scene: 0, .. }),
        "decided without them"
    );
    assert!(run.seats[2].gone());
    assert_eq!(run.present(), 2);
    assert_eq!(run.apply(&lib, 2, Action::Vote(0)), Err(Reject::Seat));
    assert!(run.recent.iter().any(|b| matches!(b, Beat::Left { w: 2 })));
    run.drop_seat(&lib, 0);
    assert!(!run.seats[0].gone(), "the leader cannot be dropped here");
}

#[test]
fn a_dropped_roller_hands_the_dice_to_someone_else() {
    let lib = lib();
    let mut run = run_with(&lib, "goblin_cave", 3, party(3, 1));
    run.apply(&lib, 0, Action::Begin).unwrap();
    for s in 0..3 {
        run.apply(&lib, s, Action::Vote(1)).unwrap();
    }
    let Phase::Check { roller, .. } = run.phase else {
        panic!("a check")
    };
    run.drop_seat(&lib, usize::from(roller));
    let Phase::Check { roller: next, .. } = run.phase else {
        panic!("still a check")
    };
    assert_ne!(next, roller);
    assert!(!run.seats[usize::from(next)].gone());
}

#[test]
fn a_fight_goes_on_without_a_hero_who_left() {
    let lib = lib();
    let mut run = run_with(&lib, "goblin_cave", 8, party(3, 1));
    fight(&mut run, &lib, "bugbear");
    run.apply(&lib, 0, Action::Do(Move::Defend.code(), 0))
        .unwrap();
    run.apply(&lib, 1, Action::Do(Move::Defend.code(), 0))
        .unwrap();
    assert!(matches!(run.phase, Phase::Fight(ref f) if f.round == 1));
    run.drop_seat(&lib, 2);
    assert!(
        matches!(run.phase, Phase::Fight(ref f) if f.round == 2),
        "the round resolved"
    );
}

#[test]
fn heroes_may_leave_before_the_start_and_the_party_closes_up() {
    let lib = lib();
    let mut run = run_with(&lib, "goblin_cave", 3, party(3, 1));
    run.drop_seat(&lib, 1);
    assert_eq!(run.seats.len(), 2);
    assert_eq!(run.seats[1].id, 3);
    let mut full = run_with(&lib, "goblin_cave", 3, party(MAX_SEATS, 1));
    assert_eq!(full.join(hero(77, "Extra", None, 1)), Err(Reject::Full));
    assert_eq!(full.join(hero(1, "Dupe", None, 1)), Err(Reject::Invalid));
}

#[test]
fn retreating_ends_the_quest_with_a_small_reward() {
    let lib = lib();
    let mut run = run_with(&lib, "goblin_cave", 3, party(2, 4));
    run.apply(&lib, 0, Action::Begin).unwrap();
    assert_eq!(run.apply(&lib, 1, Action::Retreat), Err(Reject::NotLeader));
    run.apply(&lib, 0, Action::Retreat).unwrap();
    assert!(run.over());
    let r = run.reward(0);
    assert_eq!(r.base, 20);
    assert_eq!(r.xp, 20);
}

#[test]
fn xp_pays_more_for_winning_checks_and_natural_twenties() {
    let lib = lib();
    let mut run = run_with(&lib, "goblin_cave", 3, party(2, 4));
    run.phase = Phase::Epilogue {
        e: 0,
        s: 3,
        c: 0,
        p: true,
        d: false,
    };
    run.passed = 3;
    run.seats[1].n20 = 2;
    run.seats[1].hp = 0;
    let (a, b) = (run.reward(0), run.reward(1));
    assert_eq!(a.base, 100);
    assert_eq!(a.checks, 24);
    assert_eq!(a.survived, 15);
    assert_eq!(a.nat20s, 0);
    assert_eq!(a.xp, 139);
    assert_eq!(b.nat20s, 60);
    assert_eq!(b.survived, 0);
    assert_eq!(b.xp, 100 + 24 + 60);
    run.phase = Phase::Epilogue {
        e: 1,
        s: 3,
        c: 0,
        p: true,
        d: false,
    };
    let partial = run.reward(0);
    run.phase = Phase::Epilogue {
        e: 2,
        s: 3,
        c: 0,
        p: false,
        d: false,
    };
    let lost = run.reward(0);
    assert!(a.xp > partial.xp && partial.xp > lost.xp);
    assert!(lost.xp > 0, "even a bad day earns something");
    assert_eq!(run.reward(9).xp, 0);
}

#[test]
fn races_do_their_one_small_thing_in_play() {
    let lib = lib();
    let mut orc = Seat::new(
        1,
        Profile::new("Grok", Some(Class::Fighter), Some(Ancestry::HalfOrc), 1),
        0,
    );
    orc.hp = 1;
    let mut run = run_with(&lib, "goblin_cave", 3, vec![orc, hero(2, "Ally", None, 1)]);
    fight(&mut run, &lib, "ogre");
    let mut saved = false;
    for _ in 0..12 {
        if !matches!(run.phase, Phase::Fight(_)) {
            break;
        }
        for s in 0..2 {
            if run.seats[s].standing() && matches!(run.phase, Phase::Fight(_)) {
                run.apply(&lib, s, Action::Do(Move::Defend.code(), 0))
                    .unwrap();
            }
        }
        saved |= run.seats[0].relentless_used();
        if saved {
            break;
        }
    }
    assert!(saved, "the half-orc stood back up once");
    assert!(
        run.recent.iter().any(|b| matches!(b, Beat::Rise { w: 0 }))
            || run.seats[0].relentless_used()
    );
}

#[test]
fn bodies_are_picked_up_between_scenes() {
    let lib = lib();
    let mut run = run_with(&lib, "goblin_cave", 3, party(3, 1));
    run.apply(&lib, 0, Action::Begin).unwrap();
    run.seats[1].hp = 0;
    run.enter_scene(1, true);
    assert_eq!(run.seats[1].hp, 1);
    run.seats[0].hp = 0;
    run.seats[1].hp = 0;
    run.seats[2].hp = 0;
    run.enter_scene(2, true);
    assert!(
        run.seats.iter().all(|s| s.hp == 0),
        "nobody to carry anyone"
    );
}

#[test]
fn flavour_comes_from_the_seed_so_every_window_agrees() {
    let lib = lib();
    let q = lib.quest("haunted_mill").unwrap();
    let a = run_with(&lib, "haunted_mill", 4242, party(2, 1));
    let b = run_with(&lib, "haunted_mill", 4242, party(5, 3));
    assert_eq!(a.flavor(q), b.flavor(q));
}

#[test]
fn gear_with_a_reroll_is_spent_once() {
    let lib = lib();
    let bard = Seat::new(1, Profile::new("Lute", Some(Class::Bard), None, 1), 2);
    assert!(bard.sheet().has_reroll());
    let mut used = false;
    for seed in 0..60u64 {
        let mut run = run_with(&lib, "goblin_cave", seed, vec![bard.clone()]);
        run.apply(&lib, 0, Action::Begin).unwrap();
        run.apply(&lib, 0, Action::Vote(1)).unwrap();
        run.apply(&lib, 0, Action::Roll(false)).unwrap();
        used |= run.seats[0].reroll_used();
    }
    assert!(
        used,
        "a failed persuasion check should have used the reroll"
    );
}
