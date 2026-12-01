//! What a character can do in a quest: skills, a once-per-quest ability,
//! race passives, gear, and the numbers that grow with level. Everything
//! here is derived from the same class, race, and level the Journey uses,
//! so a hero is never asked to build a second sheet.

use sending::hero::{Ancestry, Class};
use serde::{Deserialize, Serialize};

pub const NO_CHOICE: u8 = 255;
const NAME_CHARS: usize = 16;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Skill {
    Athletics,
    Stealth,
    Lockpicking,
    Arcana,
    Nature,
    Animals,
    Medicine,
    Religion,
    Insight,
    Persuasion,
    Intimidation,
    Perception,
}

impl Skill {
    pub const ALL: [Skill; 12] = [
        Skill::Athletics,
        Skill::Stealth,
        Skill::Lockpicking,
        Skill::Arcana,
        Skill::Nature,
        Skill::Animals,
        Skill::Medicine,
        Skill::Religion,
        Skill::Insight,
        Skill::Persuasion,
        Skill::Intimidation,
        Skill::Perception,
    ];

    pub fn key(self) -> &'static str {
        match self {
            Skill::Athletics => "athletics",
            Skill::Stealth => "stealth",
            Skill::Lockpicking => "lockpicking",
            Skill::Arcana => "arcana",
            Skill::Nature => "nature",
            Skill::Animals => "animals",
            Skill::Medicine => "medicine",
            Skill::Religion => "religion",
            Skill::Insight => "insight",
            Skill::Persuasion => "persuasion",
            Skill::Intimidation => "intimidation",
            Skill::Perception => "perception",
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Skill::Athletics => "Athletics",
            Skill::Stealth => "Stealth",
            Skill::Lockpicking => "Lockpicking",
            Skill::Arcana => "Arcana",
            Skill::Nature => "Nature",
            Skill::Animals => "Animal Handling",
            Skill::Medicine => "Medicine",
            Skill::Religion => "Religion",
            Skill::Insight => "Insight",
            Skill::Persuasion => "Persuasion",
            Skill::Intimidation => "Intimidation",
            Skill::Perception => "Perception",
        }
    }

    pub fn from_key(k: &str) -> Option<Skill> {
        Skill::ALL.into_iter().find(|s| s.key() == k)
    }
}

/// What a class ability does in a fight. Amounts grow with level.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fx {
    /// `hits` attacks, each with `bonus` extra damage. `sure` never misses.
    Strike { bonus: i32, hits: u8, sure: bool },
    /// Heal one ally (or yourself), even one who has fallen.
    HealOne(i32),
    /// Heal everyone standing.
    HealAll(i32),
    /// Everyone takes this much less from each hit this round.
    Ward(i32),
    /// The monster loses its move and takes this much damage.
    Stun(i32),
}

#[derive(Clone, Copy, Debug)]
pub struct Ability {
    pub name: &'static str,
    pub blurb: &'static str,
    /// Skills this ability helps with outside a fight: advantage on a
    /// matching check, a small bump on any other.
    pub domain: &'static [Skill],
    pub fx: Fx,
}

#[derive(Clone, Copy, Debug)]
pub struct Kit {
    pub skills: &'static [Skill],
    pub ability: Ability,
    pub defense: i32,
    pub weapon_name: &'static str,
    pub weapon: u32,
    pub attack: i32,
    /// Tending wounds comes naturally.
    pub heals: bool,
    pub blurb: &'static str,
}

const GENERIC: Kit = Kit {
    skills: &[Skill::Perception, Skill::Persuasion, Skill::Insight],
    ability: Ability {
        name: "Second Wind",
        blurb: "Catch your breath and mend an ally for a few points.",
        domain: &[Skill::Perception, Skill::Insight],
        fx: Fx::HealOne(6),
    },
    defense: 1,
    weapon_name: "walking stick",
    weapon: 6,
    attack: 1,
    heals: false,
    blurb: "No class yet. A steady voice and a willing heart.",
};

pub fn kit(class: Option<Class>) -> &'static Kit {
    const BARBARIAN: Kit = Kit {
        skills: &[
            Skill::Athletics,
            Skill::Intimidation,
            Skill::Perception,
            Skill::Nature,
        ],
        ability: Ability {
            name: "Rage",
            blurb: "One enormous, furious blow.",
            domain: &[Skill::Athletics, Skill::Intimidation],
            fx: Fx::Strike {
                bonus: 6,
                hits: 1,
                sure: false,
            },
        },
        defense: 2,
        weapon_name: "greataxe",
        weapon: 12,
        attack: 1,
        heals: false,
        blurb: "Hits hard, hurts harder.",
    };
    const BARD: Kit = Kit {
        skills: &[
            Skill::Persuasion,
            Skill::Insight,
            Skill::Lockpicking,
            Skill::Arcana,
        ],
        ability: Ability {
            name: "Song of Rest",
            blurb: "A verse that mends the whole party.",
            domain: &[Skill::Persuasion, Skill::Insight],
            fx: Fx::HealAll(5),
        },
        defense: 1,
        weapon_name: "rapier",
        weapon: 8,
        attack: 1,
        heals: true,
        blurb: "Smooth talker and morale booster.",
    };
    const CLERIC: Kit = Kit {
        skills: &[
            Skill::Medicine,
            Skill::Religion,
            Skill::Insight,
            Skill::Persuasion,
        ],
        ability: Ability {
            name: "Turn Undead",
            blurb: "A blaze of holy light stuns the foe and burns it.",
            domain: &[Skill::Religion, Skill::Medicine],
            fx: Fx::Stun(6),
        },
        defense: 3,
        weapon_name: "mace",
        weapon: 8,
        attack: 1,
        heals: true,
        blurb: "Heals, smites, and keeps the faith.",
    };
    const DRUID: Kit = Kit {
        skills: &[
            Skill::Nature,
            Skill::Animals,
            Skill::Medicine,
            Skill::Perception,
        ],
        ability: Ability {
            name: "Wild Shape",
            blurb: "Become a bear and rake twice.",
            domain: &[Skill::Nature, Skill::Animals],
            fx: Fx::Strike {
                bonus: 4,
                hits: 2,
                sure: false,
            },
        },
        defense: 1,
        weapon_name: "quarterstaff",
        weapon: 8,
        attack: 1,
        heals: true,
        blurb: "Speaks to beasts, mends with vines and sunlight.",
    };
    const FIGHTER: Kit = Kit {
        skills: &[
            Skill::Athletics,
            Skill::Intimidation,
            Skill::Perception,
            Skill::Animals,
        ],
        ability: Ability {
            name: "Action Surge",
            blurb: "Two quick strikes in one turn.",
            domain: &[Skill::Athletics, Skill::Intimidation],
            fx: Fx::Strike {
                bonus: 2,
                hits: 2,
                sure: false,
            },
        },
        defense: 3,
        weapon_name: "longsword",
        weapon: 10,
        attack: 2,
        heals: false,
        blurb: "Reliable steel and a strong arm.",
    };
    const MONK: Kit = Kit {
        skills: &[
            Skill::Athletics,
            Skill::Insight,
            Skill::Perception,
            Skill::Stealth,
        ],
        ability: Ability {
            name: "Flurry of Blows",
            blurb: "Three rapid strikes.",
            domain: &[Skill::Athletics, Skill::Stealth],
            fx: Fx::Strike {
                bonus: 1,
                hits: 3,
                sure: false,
            },
        },
        defense: 3,
        weapon_name: "bare hands",
        weapon: 6,
        attack: 2,
        heals: false,
        blurb: "Fast, calm, precise.",
    };
    const PALADIN: Kit = Kit {
        skills: &[
            Skill::Athletics,
            Skill::Religion,
            Skill::Persuasion,
            Skill::Medicine,
        ],
        ability: Ability {
            name: "Lay on Hands",
            blurb: "A mighty healing touch for one ally.",
            domain: &[Skill::Medicine, Skill::Religion, Skill::Persuasion],
            fx: Fx::HealOne(10),
        },
        defense: 3,
        weapon_name: "warhammer",
        weapon: 10,
        attack: 1,
        heals: true,
        blurb: "Sworn protector with a healing touch.",
    };
    const RANGER: Kit = Kit {
        skills: &[
            Skill::Nature,
            Skill::Perception,
            Skill::Stealth,
            Skill::Animals,
        ],
        ability: Ability {
            name: "Hunter's Mark",
            blurb: "A shot that never misses its quarry.",
            domain: &[Skill::Nature, Skill::Perception, Skill::Stealth],
            fx: Fx::Strike {
                bonus: 5,
                hits: 1,
                sure: true,
            },
        },
        defense: 2,
        weapon_name: "longbow",
        weapon: 8,
        attack: 2,
        heals: false,
        blurb: "Tracker, archer, friend of the wild.",
    };
    const ROGUE: Kit = Kit {
        skills: &[
            Skill::Stealth,
            Skill::Lockpicking,
            Skill::Perception,
            Skill::Persuasion,
        ],
        ability: Ability {
            name: "Sneak Attack",
            blurb: "A blow from the shadows that cannot miss.",
            domain: &[Skill::Stealth, Skill::Lockpicking],
            fx: Fx::Strike {
                bonus: 8,
                hits: 1,
                sure: true,
            },
        },
        defense: 2,
        weapon_name: "dagger",
        weapon: 6,
        attack: 2,
        heals: false,
        blurb: "Quiet hands, quick feet, sharp blade.",
    };
    const SORCERER: Kit = Kit {
        skills: &[
            Skill::Arcana,
            Skill::Persuasion,
            Skill::Intimidation,
            Skill::Insight,
        ],
        ability: Ability {
            name: "Fireball",
            blurb: "A roaring blast that always finds its mark.",
            domain: &[Skill::Arcana, Skill::Intimidation],
            fx: Fx::Strike {
                bonus: 7,
                hits: 1,
                sure: true,
            },
        },
        defense: 1,
        weapon_name: "spark",
        weapon: 6,
        attack: 1,
        heals: false,
        blurb: "Raw magic in the blood.",
    };
    const WARLOCK: Kit = Kit {
        skills: &[
            Skill::Arcana,
            Skill::Intimidation,
            Skill::Insight,
            Skill::Religion,
        ],
        ability: Ability {
            name: "Eldritch Blast",
            blurb: "Two beams of crackling force.",
            domain: &[Skill::Arcana, Skill::Insight, Skill::Intimidation],
            fx: Fx::Strike {
                bonus: 4,
                hits: 2,
                sure: false,
            },
        },
        defense: 1,
        weapon_name: "eldritch bolt",
        weapon: 8,
        attack: 2,
        heals: false,
        blurb: "Bargained for power and kept the receipt.",
    };
    const WIZARD: Kit = Kit {
        skills: &[
            Skill::Arcana,
            Skill::Insight,
            Skill::Religion,
            Skill::Perception,
        ],
        ability: Ability {
            name: "Shield Spell",
            blurb: "A ward over the whole party for one round.",
            domain: &[Skill::Arcana, Skill::Insight],
            fx: Fx::Ward(5),
        },
        defense: 1,
        weapon_name: "firebolt",
        weapon: 10,
        attack: 2,
        heals: false,
        blurb: "Spells, scrolls, and a very good memory.",
    };
    match class {
        None => &GENERIC,
        Some(Class::Barbarian) => &BARBARIAN,
        Some(Class::Bard) => &BARD,
        Some(Class::Cleric) => &CLERIC,
        Some(Class::Druid) => &DRUID,
        Some(Class::Fighter) => &FIGHTER,
        Some(Class::Monk) => &MONK,
        Some(Class::Paladin) => &PALADIN,
        Some(Class::Ranger) => &RANGER,
        Some(Class::Rogue) => &ROGUE,
        Some(Class::Sorcerer) => &SORCERER,
        Some(Class::Warlock) => &WARLOCK,
        Some(Class::Wizard) => &WIZARD,
    }
}

/// A small thing each ancestry always does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Passive {
    /// +1 to every skill check.
    Adaptable,
    /// +2 on Perception.
    KeenSenses,
    /// +4 hit points.
    Stout,
    /// Reroll a natural 1, every time.
    Lucky,
    /// +2 on Arcana and Lockpicking.
    Tinker,
    /// +2 on Persuasion.
    SilverTongue,
    /// Once per quest, get back up with 1 hit point instead of falling.
    Relentless,
    /// A hero with no ancestry sheet.
    None,
}

impl Passive {
    pub fn of(race: Option<Ancestry>) -> Passive {
        match race {
            Some(Ancestry::Human) => Passive::Adaptable,
            Some(Ancestry::Elf) => Passive::KeenSenses,
            Some(Ancestry::Dwarf) => Passive::Stout,
            Some(Ancestry::Halfling) => Passive::Lucky,
            Some(Ancestry::Gnome) => Passive::Tinker,
            Some(Ancestry::HalfElf) => Passive::SilverTongue,
            Some(Ancestry::HalfOrc) => Passive::Relentless,
            None => Passive::None,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Passive::Adaptable => "Adaptable",
            Passive::KeenSenses => "Keen Senses",
            Passive::Stout => "Stout",
            Passive::Lucky => "Lucky",
            Passive::Tinker => "Tinker's Wit",
            Passive::SilverTongue => "Silver Tongue",
            Passive::Relentless => "Relentless",
            Passive::None => "Open road",
        }
    }

    pub fn blurb(self) -> &'static str {
        match self {
            Passive::Adaptable => "+1 to every skill check.",
            Passive::KeenSenses => "+2 on Perception.",
            Passive::Stout => "+4 hit points.",
            Passive::Lucky => "Reroll any natural 1.",
            Passive::Tinker => "+2 on Arcana and Lockpicking.",
            Passive::SilverTongue => "+2 on Persuasion.",
            Passive::Relentless => "Once per quest, stand back up with 1 HP.",
            Passive::None => "No ancestry passive.",
        }
    }

    fn skill_bonus(self, skill: Skill) -> i32 {
        match (self, skill) {
            (Passive::Adaptable, _) => 1,
            (Passive::KeenSenses, Skill::Perception) => 2,
            (Passive::Tinker, Skill::Arcana | Skill::Lockpicking) => 2,
            (Passive::SilverTongue, Skill::Persuasion) => 2,
            _ => 0,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GearFx {
    Skills(&'static [Skill], i32),
    AllChecks(i32),
    Attack(i32),
    Damage(i32),
    /// Every hit that lands on you does this much less (never below 1).
    Guard(i32),
    Hp(i32),
    Healing(i32),
    /// Once per quest, a failed check or a miss is rolled again for free.
    Reroll,
}

#[derive(Clone, Copy, Debug)]
pub struct Gear {
    pub key: &'static str,
    pub name: &'static str,
    pub blurb: &'static str,
    pub fx: GearFx,
}

macro_rules! gear {
    ($key:expr, $name:expr, $blurb:expr, $fx:expr) => {
        Gear {
            key: $key,
            name: $name,
            blurb: $blurb,
            fx: $fx,
        }
    };
}

const G_GENERIC: [Gear; 3] = [
    gear!(
        "lantern",
        "Hooded Lantern",
        "+2 Perception.",
        GearFx::Skills(&[Skill::Perception], 2)
    ),
    gear!(
        "lucky-coin",
        "Lucky Coin",
        "Once per quest, a failed roll is rolled again.",
        GearFx::Reroll
    ),
    gear!(
        "padded-coat",
        "Padded Coat",
        "Hits on you do 1 less.",
        GearFx::Guard(1)
    ),
];
const G_BARBARIAN: [Gear; 3] = [
    gear!(
        "great-axe-edge",
        "Whetted Greataxe",
        "+1 damage.",
        GearFx::Damage(1)
    ),
    gear!(
        "bone-charm",
        "Bone Charm",
        "+4 hit points.",
        GearFx::Hp(4)
    ),
    gear!(
        "hide-armor",
        "Hide Armor",
        "Hits on you do 1 less.",
        GearFx::Guard(1)
    ),
];
const G_BARD: [Gear; 3] = [
    gear!(
        "lute",
        "Silver-Strung Lute",
        "+2 Persuasion and Insight.",
        GearFx::Skills(&[Skill::Persuasion, Skill::Insight], 2)
    ),
    gear!("rapier", "Fine Rapier", "+1 to attack rolls.", GearFx::Attack(1)),
    gear!(
        "feathered-cap",
        "Feathered Cap",
        "Once per quest, a failed roll is rolled again.",
        GearFx::Reroll
    ),
];
const G_CLERIC: [Gear; 3] = [
    gear!(
        "holy-symbol",
        "Holy Symbol",
        "+2 to all healing.",
        GearFx::Healing(2)
    ),
    gear!("mace", "Blessed Mace", "+1 to attack rolls.", GearFx::Attack(1)),
    gear!(
        "tower-shield",
        "Sunlit Shield",
        "Hits on you do 1 less.",
        GearFx::Guard(1)
    ),
];
const G_DRUID: [Gear; 3] = [
    gear!(
        "oak-staff",
        "Oak Staff",
        "+2 Nature and Animal Handling.",
        GearFx::Skills(&[Skill::Nature, Skill::Animals], 2)
    ),
    gear!(
        "moonstone",
        "Moonstone",
        "+2 to all healing.",
        GearFx::Healing(2)
    ),
    gear!(
        "leaf-cloak",
        "Cloak of Leaves",
        "+2 Stealth and Perception.",
        GearFx::Skills(&[Skill::Stealth, Skill::Perception], 2)
    ),
];
const G_FIGHTER: [Gear; 3] = [
    gear!(
        "shield",
        "Steel Shield",
        "Hits on you do 1 less.",
        GearFx::Guard(1)
    ),
    gear!(
        "longsword-edge",
        "Keen Longsword",
        "+1 to attack rolls.",
        GearFx::Attack(1)
    ),
    gear!("banded-mail", "Banded Mail", "+4 hit points.", GearFx::Hp(4)),
];
const G_MONK: [Gear; 3] = [
    gear!(
        "wraps",
        "Iron-Thread Wraps",
        "+1 damage.",
        GearFx::Damage(1)
    ),
    gear!(
        "prayer-beads",
        "Prayer Beads",
        "+2 Insight and Perception.",
        GearFx::Skills(&[Skill::Insight, Skill::Perception], 2)
    ),
    gear!(
        "quiet-sandals",
        "Quiet Sandals",
        "Once per quest, a failed roll is rolled again.",
        GearFx::Reroll
    ),
];
const G_PALADIN: [Gear; 3] = [
    gear!(
        "oath-symbol",
        "Oath Symbol",
        "+2 to all healing.",
        GearFx::Healing(2)
    ),
    gear!(
        "kite-shield",
        "Kite Shield",
        "Hits on you do 1 less.",
        GearFx::Guard(1)
    ),
    gear!(
        "warhammer-edge",
        "Blessed Warhammer",
        "+1 damage.",
        GearFx::Damage(1)
    ),
];
const G_RANGER: [Gear; 3] = [
    gear!(
        "longbow-yew",
        "Yew Longbow",
        "+1 to attack rolls.",
        GearFx::Attack(1)
    ),
    gear!(
        "ranger-cloak",
        "Mottled Cloak",
        "+2 Stealth and Nature.",
        GearFx::Skills(&[Skill::Stealth, Skill::Nature], 2)
    ),
    gear!(
        "hunting-horn",
        "Hunting Horn",
        "+2 Animal Handling and Perception.",
        GearFx::Skills(&[Skill::Animals, Skill::Perception], 2)
    ),
];
const G_ROGUE: [Gear; 3] = [
    gear!(
        "thieves-tools",
        "Thieves' Tools",
        "+3 Lockpicking.",
        GearFx::Skills(&[Skill::Lockpicking], 3)
    ),
    gear!(
        "shadow-cloak",
        "Shadow Cloak",
        "+2 Stealth.",
        GearFx::Skills(&[Skill::Stealth], 2)
    ),
    gear!(
        "twin-daggers",
        "Twin Daggers",
        "+1 damage.",
        GearFx::Damage(1)
    ),
];
const G_SORCERER: [Gear; 3] = [
    gear!(
        "wand",
        "Ember Wand",
        "+1 to attack rolls.",
        GearFx::Attack(1)
    ),
    gear!(
        "crystal-focus",
        "Crystal Focus",
        "+2 Arcana and Intimidation.",
        GearFx::Skills(&[Skill::Arcana, Skill::Intimidation], 2)
    ),
    gear!(
        "warding-charm",
        "Warding Charm",
        "Hits on you do 1 less.",
        GearFx::Guard(1)
    ),
];
const G_WARLOCK: [Gear; 3] = [
    gear!(
        "pact-tome",
        "Pact Tome",
        "+2 Arcana and Religion.",
        GearFx::Skills(&[Skill::Arcana, Skill::Religion], 2)
    ),
    gear!(
        "bone-dagger",
        "Bone Dagger",
        "+1 damage.",
        GearFx::Damage(1)
    ),
    gear!(
        "patron-token",
        "Patron's Token",
        "Once per quest, a failed roll is rolled again.",
        GearFx::Reroll
    ),
];
const G_WIZARD: [Gear; 3] = [
    gear!(
        "staff",
        "Arcane Staff",
        "+2 Arcana and Insight.",
        GearFx::Skills(&[Skill::Arcana, Skill::Insight], 2)
    ),
    gear!(
        "spellbook",
        "Annotated Spellbook",
        "Once per quest, a failed roll is rolled again.",
        GearFx::Reroll
    ),
    gear!(
        "ring-of-protection",
        "Ring of Protection",
        "Hits on you do 1 less.",
        GearFx::Guard(1)
    ),
];

/// The three things this class may carry into a quest.
pub fn gear_list(class: Option<Class>) -> &'static [Gear] {
    match class {
        None => &G_GENERIC,
        Some(Class::Barbarian) => &G_BARBARIAN,
        Some(Class::Bard) => &G_BARD,
        Some(Class::Cleric) => &G_CLERIC,
        Some(Class::Druid) => &G_DRUID,
        Some(Class::Fighter) => &G_FIGHTER,
        Some(Class::Monk) => &G_MONK,
        Some(Class::Paladin) => &G_PALADIN,
        Some(Class::Ranger) => &G_RANGER,
        Some(Class::Rogue) => &G_ROGUE,
        Some(Class::Sorcerer) => &G_SORCERER,
        Some(Class::Warlock) => &G_WARLOCK,
        Some(Class::Wizard) => &G_WIZARD,
    }
}

/// Index of a remembered gear key in this class's list; the first item
/// when the key is unknown or belongs to a different class.
pub fn gear_index(class: Option<Class>, key: &str) -> u8 {
    gear_list(class)
        .iter()
        .position(|g| g.key == key)
        .unwrap_or(0) as u8
}

/// Who walks into the quest. This is what travels in a join message.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Profile {
    #[serde(rename = "n")]
    pub name: String,
    /// Index into `Class::ALL`, or [`NO_CHOICE`].
    #[serde(rename = "c")]
    pub class: u8,
    /// Index into `Ancestry::ALL`, or [`NO_CHOICE`].
    #[serde(rename = "r")]
    pub race: u8,
    #[serde(rename = "l")]
    pub level: u8,
}

impl Profile {
    pub fn new(
        name: &str,
        class: Option<Class>,
        race: Option<Ancestry>,
        level: u32,
    ) -> Profile {
        Profile {
            name: tidy_name(name),
            class: class.map_or(NO_CHOICE, |c| c.index() as u8),
            race: race.map_or(NO_CHOICE, |r| {
                Ancestry::ALL
                    .iter()
                    .position(|a| *a == r)
                    .map_or(NO_CHOICE, |i| i as u8)
            }),
            level: level.clamp(1, sending::hero::MAX_LEVEL) as u8,
        }
    }

    /// Re-check a profile that came off the wire.
    pub fn sanitized(&self) -> Profile {
        let class = (usize::from(self.class) < Class::ALL.len())
            .then_some(self.class)
            .unwrap_or(NO_CHOICE);
        let race = (usize::from(self.race) < Ancestry::ALL.len())
            .then_some(self.race)
            .unwrap_or(NO_CHOICE);
        let mut name = tidy_name(&self.name);
        if name.is_empty() {
            name = "Wanderer".into();
        }
        Profile {
            name,
            class,
            race,
            level: self
                .level
                .clamp(1, sending::hero::MAX_LEVEL as u8),
        }
    }

    pub fn class(&self) -> Option<Class> {
        Class::ALL.get(usize::from(self.class)).copied()
    }

    pub fn race(&self) -> Option<Ancestry> {
        Ancestry::ALL.get(usize::from(self.race)).copied()
    }

    pub fn level(&self) -> i32 {
        i32::from(self.level.max(1))
    }
}

fn tidy_name(name: &str) -> String {
    sending::hero::clean_name(name)
        .chars()
        .take(NAME_CHARS)
        .collect::<String>()
        .trim()
        .to_string()
}

/// The numbers a hero brings to the table, worked out from profile and gear.
#[derive(Clone, Debug)]
pub struct Sheet {
    pub kit: &'static Kit,
    pub passive: Passive,
    pub gear: Gear,
    pub level: i32,
    pub max_hp: i32,
    pub ac: i32,
    pub attack: i32,
    pub damage: i32,
    pub heal: i32,
    pub guard: i32,
}

impl Sheet {
    pub fn new(profile: &Profile, gear: u8) -> Sheet {
        let kit = kit(profile.class());
        let list = gear_list(profile.class());
        let gear = list[usize::from(gear).min(list.len() - 1)];
        let level = profile.level();
        let passive = Passive::of(profile.race());
        let die = profile
            .class()
            .map_or(8, |c| c.hit_die() as i32);
        let mut max_hp = 8 + die + (die / 2 + 1) * (level - 1);
        if passive == Passive::Stout {
            max_hp += 4;
        }
        let (mut attack, mut damage, mut heal, mut guard) = (
            2 + (level - 1) / 4 + kit.attack,
            2 + level / 2,
            0,
            0,
        );
        match gear.fx {
            GearFx::Hp(n) => max_hp += n,
            GearFx::Attack(n) => attack += n,
            GearFx::Damage(n) => damage += n,
            GearFx::Healing(n) => heal += n,
            GearFx::Guard(n) => guard += n,
            GearFx::Skills(..) | GearFx::AllChecks(_) | GearFx::Reroll => {}
        }
        Sheet {
            kit,
            passive,
            gear,
            level,
            max_hp,
            ac: 10 + kit.defense + level / 4,
            attack,
            damage,
            heal,
            guard,
        }
    }

    pub fn proficient(&self, skill: Skill) -> bool {
        self.kit.skills.contains(&skill)
    }

    /// d20 plus this wins a skill check.
    pub fn skill_mod(&self, skill: Skill) -> i32 {
        let base = (self.level - 1) / 4;
        let prof = if self.proficient(skill) {
            2 + base + 1
        } else {
            base
        };
        let gear = match self.gear.fx {
            GearFx::Skills(list, n) if list.contains(&skill) => n,
            GearFx::AllChecks(n) => n,
            _ => 0,
        };
        prof + gear + self.passive.skill_bonus(skill)
    }

    pub fn has_reroll(&self) -> bool {
        self.gear.fx == GearFx::Reroll
    }

    /// Ability strength after level. Same amounts the fight uses.
    pub fn fx(&self) -> Fx {
        let l = self.level;
        match self.kit.ability.fx {
            Fx::Strike { bonus, hits, sure } => Fx::Strike {
                bonus: bonus + l / 2,
                hits,
                sure,
            },
            Fx::HealOne(n) => Fx::HealOne(n + l + self.heal),
            Fx::HealAll(n) => Fx::HealAll(n + l / 2 + self.heal),
            Fx::Ward(n) => Fx::Ward(n + l / 4),
            Fx::Stun(n) => Fx::Stun(n + l),
        }
    }

    pub fn weapon_name(&self) -> &'static str {
        self.kit.weapon_name
    }

    pub fn weapon_die(&self) -> u32 {
        self.kit.weapon
    }

    /// Hit points a plain "tend wounds" restores on a good roll.
    pub fn tend(&self) -> i32 {
        4 + self.level / 2 + if self.kit.heals { 4 } else { 0 } + self.heal
    }

    pub fn potion(&self) -> i32 {
        10 + self.level + self.heal / 2
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(class: Option<Class>, race: Option<Ancestry>, level: u32) -> Profile {
        Profile::new("Thalia", class, race, level)
    }

    #[test]
    fn every_class_has_a_kit_three_gear_items_and_four_named_skills() {
        for class in Class::ALL {
            let k = kit(Some(class));
            assert!(k.skills.len() >= 3, "{class:?}");
            assert!(!k.ability.name.is_empty());
            assert!(!k.ability.domain.is_empty());
            assert_eq!(gear_list(Some(class)).len(), 3);
        }
        assert_eq!(gear_list(None).len(), 3);
        assert_eq!(kit(None).ability.name, "Second Wind");
        for skill in Skill::ALL {
            assert!(
                Class::ALL
                    .into_iter()
                    .any(|c| kit(Some(c)).skills.contains(&skill)),
                "{skill:?} belongs to no class"
            );
            assert_eq!(Skill::from_key(skill.key()), Some(skill));
        }
    }

    #[test]
    fn gear_keys_are_unique_across_every_class() {
        let mut keys = Vec::new();
        for class in Class::ALL.into_iter().map(Some).chain([None]) {
            for g in gear_list(class) {
                assert!(!keys.contains(&g.key), "duplicate {}", g.key);
                keys.push(g.key);
            }
        }
    }

    #[test]
    fn the_classes_the_brief_names_have_their_flavour() {
        let druid = kit(Some(Class::Druid));
        assert!(druid.skills.contains(&Skill::Nature));
        assert!(druid.skills.contains(&Skill::Animals));
        assert!(druid.heals);
        assert_eq!(druid.ability.name, "Wild Shape");
        let rogue = kit(Some(Class::Rogue));
        assert!(rogue.skills.contains(&Skill::Stealth));
        assert!(rogue.skills.contains(&Skill::Lockpicking));
        assert!(matches!(
            rogue.ability.fx,
            Fx::Strike { sure: true, .. }
        ));
        assert!(kit(Some(Class::Wizard)).skills.contains(&Skill::Arcana));
        assert!(kit(Some(Class::Fighter)).skills.contains(&Skill::Athletics));
        assert!(matches!(kit(Some(Class::Cleric)).ability.fx, Fx::Stun(_)));
        assert!(kit(Some(Class::Cleric)).heals);
    }

    #[test]
    fn level_scales_hit_points_and_modifiers() {
        let one = Sheet::new(&p(Some(Class::Fighter), None, 1), 0);
        let nine = Sheet::new(&p(Some(Class::Fighter), None, 9), 0);
        assert_eq!(one.max_hp, 18);
        assert!(nine.max_hp > one.max_hp * 2);
        assert!(nine.skill_mod(Skill::Athletics) > one.skill_mod(Skill::Athletics));
        assert!(nine.skill_mod(Skill::Arcana) > one.skill_mod(Skill::Arcana));
        assert!(nine.attack > one.attack);
        assert!(nine.damage > one.damage);
        let (Fx::Strike { bonus: b1, .. }, Fx::Strike { bonus: b9, .. }) =
            (nine.fx(), one.fx())
        else {
            panic!("fighter ability is a strike");
        };
        assert!(b1 > b9);
    }

    #[test]
    fn proficiency_beats_none_and_races_add_their_passives() {
        let elf = Sheet::new(&p(Some(Class::Rogue), Some(Ancestry::Elf), 1), 0);
        let human = Sheet::new(&p(Some(Class::Rogue), Some(Ancestry::Human), 1), 0);
        assert_eq!(elf.skill_mod(Skill::Stealth), 3);
        assert_eq!(elf.skill_mod(Skill::Perception), 3 + 2);
        assert_eq!(human.skill_mod(Skill::Stealth), 4);
        assert_eq!(human.skill_mod(Skill::Arcana), 1);
        assert_eq!(elf.skill_mod(Skill::Arcana), 0);
        let dwarf = Sheet::new(&p(Some(Class::Rogue), Some(Ancestry::Dwarf), 1), 0);
        let plain = Sheet::new(&p(Some(Class::Rogue), None, 1), 0);
        assert_eq!(dwarf.max_hp, plain.max_hp + 4);
        let gnome = Sheet::new(&p(Some(Class::Wizard), Some(Ancestry::Gnome), 1), 1);
        assert_eq!(gnome.skill_mod(Skill::Arcana), 3 + 2);
        let halfelf = Sheet::new(&p(Some(Class::Bard), Some(Ancestry::HalfElf), 1), 1);
        assert_eq!(halfelf.skill_mod(Skill::Persuasion), 3 + 2);
        assert_eq!(Passive::of(Some(Ancestry::Halfling)), Passive::Lucky);
        assert_eq!(Passive::of(Some(Ancestry::HalfOrc)), Passive::Relentless);
        assert_eq!(Passive::of(None), Passive::None);
    }

    #[test]
    fn gear_changes_the_numbers_it_says_it_changes() {
        let rogue = |g: u8| Sheet::new(&p(Some(Class::Rogue), None, 1), g);
        assert_eq!(rogue(0).skill_mod(Skill::Lockpicking), 3 + 3);
        assert_eq!(rogue(1).skill_mod(Skill::Stealth), 3 + 2);
        assert_eq!(rogue(2).damage, rogue(0).damage + 1);
        let fighter = |g: u8| Sheet::new(&p(Some(Class::Fighter), None, 1), g);
        assert_eq!(fighter(0).guard, 1);
        assert_eq!(fighter(1).attack, fighter(0).attack + 1);
        assert_eq!(fighter(2).max_hp, fighter(0).max_hp + 4);
        let cleric = |g: u8| Sheet::new(&p(Some(Class::Cleric), None, 1), g);
        assert_eq!(cleric(0).heal, 2);
        assert!(cleric(0).tend() > cleric(1).tend());
        assert!(Sheet::new(&p(Some(Class::Bard), None, 1), 2).has_reroll());
        assert!(!Sheet::new(&p(Some(Class::Bard), None, 1), 0).has_reroll());
        let druid = Sheet::new(&p(Some(Class::Druid), None, 1), 2);
        assert_eq!(druid.skill_mod(Skill::Stealth), 2);
    }

    #[test]
    fn a_voice_with_no_sheet_still_gets_a_hero() {
        let s = Sheet::new(&p(None, None, 1), 0);
        assert_eq!(s.passive, Passive::None);
        assert!(s.max_hp > 10);
        assert_eq!(s.gear.key, "lantern");
        assert_eq!(s.skill_mod(Skill::Perception), 3 + 2);
        assert_eq!(s.skill_mod(Skill::Arcana), 0);
    }

    #[test]
    fn remembered_gear_falls_back_when_the_class_changes() {
        assert_eq!(gear_index(Some(Class::Rogue), "shadow-cloak"), 1);
        assert_eq!(gear_index(Some(Class::Wizard), "shadow-cloak"), 0);
        assert_eq!(gear_index(None, ""), 0);
    }

    #[test]
    fn profiles_off_the_wire_are_cleaned() {
        let wild = Profile {
            name: "Ev|il\u{7}  Name That Is Way Too Long".into(),
            class: 99,
            race: 99,
            level: 200,
        };
        let s = wild.sanitized();
        assert_eq!(s.class(), None);
        assert_eq!(s.race(), None);
        assert_eq!(s.level, 20);
        assert!(s.name.chars().count() <= 16);
        assert!(!s.name.contains('|'));
        let empty = Profile {
            name: "".into(),
            ..wild
        }
        .sanitized();
        assert_eq!(empty.name, "Wanderer");
        let real = Profile::new("Thalia", Some(Class::Druid), Some(Ancestry::Elf), 3);
        assert_eq!(real.class(), Some(Class::Druid));
        assert_eq!(real.race(), Some(Ancestry::Elf));
        assert_eq!(real.sanitized(), real);
    }
}
