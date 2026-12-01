//! The procedural part of a run: names, which monsters turn up, the twist,
//! and the loot. Everything is drawn from the run's seed, so every player's
//! window works out the same answers without being told.

use super::data::{Library, Quest};
use super::rng::Rng;

const FIRST: [&str; 24] = [
    "Brannoch", "Tilda", "Osric", "Mabyn", "Corwin", "Ysolde", "Perrin", "Hesper", "Garrick",
    "Linnet", "Dunstan", "Wren", "Alaric", "Mirela", "Tobias", "Sable", "Ivo", "Petra", "Baldric",
    "Nessa", "Cadoc", "Maren", "Hob", "Odalys",
];

const LAST: [&str; 24] = [
    "Thistledown",
    "Ashgrove",
    "Copperkettle",
    "Merriweather",
    "Stonebridge",
    "Fenwick",
    "Larkspur",
    "Underhill",
    "Blackwood",
    "Goldenbarrel",
    "Hollowell",
    "Marrowbone",
    "Quickwater",
    "Rookwood",
    "Silverpenny",
    "Tanglewood",
    "Windlass",
    "Brightwater",
    "Crowfoot",
    "Dapplemoor",
    "Elderbrook",
    "Foxglove",
    "Gallowglass",
    "Hartwell",
];

const LOOT: [&str; 18] = [
    "a silver-chased dagger that hums when goblins are near",
    "a jar of honeyed plums, still sealed",
    "a map with a coffee stain shaped suspiciously like a dragon",
    "a pair of boots that never get muddy",
    "a tarnished locket holding a very small, very rude portrait",
    "a lantern whose flame burns blue",
    "a velvet bag of mismatched buttons, one of them enchanted",
    "a bronze key with no lock in sight",
    "a rolled tapestry of a battle nobody remembers",
    "a flask of something that smells like thunderstorms",
    "a small brass bell that rings only when someone lies",
    "a hat with a feather that points toward the nearest snack",
    "a dented helm engraved with a motto about second chances",
    "a coil of rope that ties its own knots",
    "a smooth black stone that is always warm",
    "a spellbook missing every page except the recipes",
    "a ring too big for any finger, and just right for a cat",
    "a fiddle string that plays itself when no one is looking",
];

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Flavor {
    pub npc: String,
    pub npc2: String,
    pub monster: usize,
    pub monster2: usize,
    pub loot: String,
    pub gold: u32,
    pub twist: usize,
}

fn pick<'a>(rng: &mut Rng, own: &'a [String], fallback: &'a [&'static str]) -> &'a str {
    if own.is_empty() {
        fallback[rng.pick(fallback.len())]
    } else {
        &own[rng.pick(own.len())]
    }
}

impl Flavor {
    pub fn new(quest: &Quest, seed: u64) -> Flavor {
        let mut rng = Rng::new(seed ^ 0xA5A5_5A5A_1234_8765);
        let name = |rng: &mut Rng| {
            if quest.npcs.is_empty() {
                format!(
                    "{} {}",
                    FIRST[rng.pick(FIRST.len())],
                    LAST[rng.pick(LAST.len())]
                )
            } else {
                quest.npcs[rng.pick(quest.npcs.len())].clone()
            }
        };
        let npc = name(&mut rng);
        let mut npc2 = name(&mut rng);
        for _ in 0..8 {
            if npc2 != npc {
                break;
            }
            npc2 = name(&mut rng);
        }
        let n = quest.monsters.len().max(1);
        let monster = rng.pick(n);
        let monster2 = if n > 1 {
            (monster + 1 + rng.pick(n - 1)) % n
        } else {
            monster
        };
        let loot = pick(&mut rng, &quest.loot, &LOOT).to_string();
        let gold = 20 + rng.below(18) * 10;
        let twist = rng.pick(quest.twists.len().max(1));
        Flavor {
            npc,
            npc2,
            monster,
            monster2,
            loot,
            gold,
            twist,
        }
    }

    /// Bestiary id for `$monster` / `$monster2`, or the id as written.
    pub fn monster_id<'a>(&self, quest: &'a Quest, written: &'a str) -> &'a str {
        let index = match written {
            "$monster" => self.monster,
            "$monster2" => self.monster2,
            other => return other,
        };
        quest
            .monsters
            .get(index)
            .map(String::as_str)
            .unwrap_or(written)
    }

    pub fn monster_name(&self, lib: &Library, quest: &Quest, which: usize) -> String {
        quest
            .monsters
            .get(which)
            .and_then(|id| lib.monster(id))
            .map(|m| m.name.clone())
            .unwrap_or_else(|| "the beast".into())
    }

    pub fn twist_dc(&self, quest: &Quest) -> i32 {
        quest.twists.get(self.twist).map_or(0, |t| t.dc)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lib() -> Library {
        Library::builtin()
    }

    #[test]
    fn the_same_seed_always_gives_the_same_flavour() {
        let lib = lib();
        let q = &lib.quests[0];
        assert_eq!(Flavor::new(q, 99), Flavor::new(q, 99));
    }

    #[test]
    fn different_seeds_vary_names_loot_and_twists() {
        let lib = lib();
        let q = &lib.quests[0];
        let runs: Vec<Flavor> = (0..40).map(|s| Flavor::new(q, s * 7919)).collect();
        let distinct = |f: &dyn Fn(&Flavor) -> String| {
            let mut v: Vec<String> = runs.iter().map(f).collect();
            v.sort();
            v.dedup();
            v.len()
        };
        assert!(distinct(&|f| f.npc.clone()) > 10);
        assert!(distinct(&|f| f.loot.clone()) > 3);
        assert!(distinct(&|f| f.twist.to_string()) >= 2);
        assert!(runs.iter().all(|f| f.npc != f.npc2));
        assert!(runs.iter().all(|f| (20..=190).contains(&f.gold)));
    }

    #[test]
    fn a_quest_with_two_monsters_uses_both_across_seeds() {
        let lib = lib();
        let q = lib
            .quests
            .iter()
            .find(|q| q.monsters.len() > 1)
            .expect("some quest has a monster pool");
        let mut seen = std::collections::HashSet::new();
        for s in 0..40 {
            let f = Flavor::new(q, s);
            assert_ne!(f.monster, f.monster2);
            seen.insert(f.monster);
        }
        assert!(seen.len() > 1);
        let f = Flavor::new(q, 1);
        assert_eq!(f.monster_id(q, "ogre"), "ogre");
        assert_eq!(f.monster_id(q, "$monster"), q.monsters[f.monster]);
    }
}
