//! Your character: ancestry, class, six ability scores rolled 4d6-drop-lowest
//! (once, for keeps), experience and levels, and the small "character card"
//! a friend sees when you connect.
//!
//! None of this touches the call itself. Dice never block, delay, or change a
//! call; they only decide what is drawn on screen.

use anyhow::{bail, Context, Result};
use std::fs;
use std::path::Path;

/// Ability abbreviations, in sheet order.
pub const ABILITIES: [&str; 6] = ["STR", "DEX", "CON", "INT", "WIS", "CHA"];
pub const ABILITY_NAMES: [&str; 6] = [
    "Strength",
    "Dexterity",
    "Constitution",
    "Intelligence",
    "Wisdom",
    "Charisma",
];
const STR: usize = 0;
const DEX: usize = 1;
const CON: usize = 2;
const INT: usize = 3;
const WIS: usize = 4;
const CHA: usize = 5;

pub const MAX_LEVEL: u32 = 20;
pub const MAX_NAME: usize = 24;
/// Procedural marks the desktop window can draw. No pictures on disk.
pub const SIGIL_COUNT: u8 = 12;

// ---------------------------------------------------------------- dice ---

/// A source of die rolls. The app uses the OS RNG; tests use a fixed one.
pub trait Dice {
    /// Uniform integer in `1..=sides`.
    fn roll(&mut self, sides: u32) -> u32;
}

/// Dice backed by the operating system's random number generator.
pub struct OsDice;

impl Dice for OsDice {
    fn roll(&mut self, sides: u32) -> u32 {
        assert!(sides > 0);
        // Rejection sampling so every face is exactly equally likely.
        let zone = u32::MAX - (u32::MAX % sides);
        loop {
            let mut b = [0u8; 4];
            getrandom::fill(&mut b).expect("OS random number generator");
            let v = u32::from_le_bytes(b);
            if v < zone {
                return v % sides + 1;
            }
        }
    }
}

/// One ability roll: four d6, the lowest is dropped.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StatRoll {
    pub dice: [u8; 4],
}

impl StatRoll {
    pub fn roll(d: &mut dyn Dice) -> Self {
        let mut dice = [0u8; 4];
        for x in &mut dice {
            *x = d.roll(6) as u8;
        }
        StatRoll { dice }
    }
    /// Index of the die that is dropped (the first lowest one).
    pub fn dropped(&self) -> usize {
        let min = *self.dice.iter().min().unwrap();
        self.dice.iter().position(|&x| x == min).unwrap()
    }
    pub fn total(&self) -> u8 {
        self.dice.iter().sum::<u8>() - self.dice[self.dropped()]
    }
}

/// Ability modifier: (score - 10) / 2, rounded down.
pub fn modifier(score: u8) -> i32 {
    (score as i32 - 10).div_euclid(2)
}

pub fn signed(n: i32) -> String {
    if n >= 0 {
        format!("+{n}")
    } else {
        n.to_string()
    }
}

// ------------------------------------------------------------ ancestry ---

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ancestry {
    Human,
    Elf,
    Dwarf,
    Halfling,
    Gnome,
    HalfElf,
    HalfOrc,
}

impl Ancestry {
    pub const ALL: [Ancestry; 7] = [
        Ancestry::Human,
        Ancestry::Elf,
        Ancestry::Dwarf,
        Ancestry::Halfling,
        Ancestry::Gnome,
        Ancestry::HalfElf,
        Ancestry::HalfOrc,
    ];
    pub fn key(self) -> &'static str {
        match self {
            Ancestry::Human => "human",
            Ancestry::Elf => "elf",
            Ancestry::Dwarf => "dwarf",
            Ancestry::Halfling => "halfling",
            Ancestry::Gnome => "gnome",
            Ancestry::HalfElf => "half-elf",
            Ancestry::HalfOrc => "half-orc",
        }
    }
    pub fn name(self) -> &'static str {
        match self {
            Ancestry::Human => "Human",
            Ancestry::Elf => "Elf",
            Ancestry::Dwarf => "Dwarf",
            Ancestry::Halfling => "Halfling",
            Ancestry::Gnome => "Gnome",
            Ancestry::HalfElf => "Half-Elf",
            Ancestry::HalfOrc => "Half-Orc",
        }
    }
    pub fn blurb(self) -> &'static str {
        match self {
            Ancestry::Human => "Restless and ambitious. A little better at everything.",
            Ancestry::Elf => "Long-lived and keen-eyed. Hears a whisper across a valley.",
            Ancestry::Dwarf => "Stone-steady and stubborn. Outlasts any bad connection.",
            Ancestry::Halfling => "Small, quick, and lucky. Slips through a crowded network.",
            Ancestry::Gnome => "Endlessly curious tinkerers. Probably rewired the spell.",
            Ancestry::HalfElf => "At home in two worlds. Everyone's favourite voice.",
            Ancestry::HalfOrc => "Strong and fierce. Their Sendings arrive loud and clear.",
        }
    }
    /// Ability score increases, in sheet order.
    pub fn bonus(self) -> [u8; 6] {
        let mut b = [0u8; 6];
        match self {
            Ancestry::Human => b = [1; 6],
            Ancestry::Elf => b[DEX] = 2,
            Ancestry::Dwarf => b[CON] = 2,
            Ancestry::Halfling => b[DEX] = 2,
            Ancestry::Gnome => b[INT] = 2,
            Ancestry::HalfElf => b[CHA] = 2,
            Ancestry::HalfOrc => {
                b[STR] = 2;
                b[CON] = 1;
            }
        }
        b
    }
    pub fn from_key(k: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|a| a.key() == k)
    }
}

// --------------------------------------------------------------- class ---

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Class {
    Barbarian,
    Bard,
    Cleric,
    Druid,
    Fighter,
    Monk,
    Paladin,
    Ranger,
    Rogue,
    Sorcerer,
    Warlock,
    Wizard,
}

impl Class {
    pub const ALL: [Class; 12] = [
        Class::Barbarian,
        Class::Bard,
        Class::Cleric,
        Class::Druid,
        Class::Fighter,
        Class::Monk,
        Class::Paladin,
        Class::Ranger,
        Class::Rogue,
        Class::Sorcerer,
        Class::Warlock,
        Class::Wizard,
    ];
    pub fn key(self) -> &'static str {
        match self {
            Class::Barbarian => "barbarian",
            Class::Bard => "bard",
            Class::Cleric => "cleric",
            Class::Druid => "druid",
            Class::Fighter => "fighter",
            Class::Monk => "monk",
            Class::Paladin => "paladin",
            Class::Ranger => "ranger",
            Class::Rogue => "rogue",
            Class::Sorcerer => "sorcerer",
            Class::Warlock => "warlock",
            Class::Wizard => "wizard",
        }
    }
    pub fn name(self) -> &'static str {
        match self {
            Class::Barbarian => "Barbarian",
            Class::Bard => "Bard",
            Class::Cleric => "Cleric",
            Class::Druid => "Druid",
            Class::Fighter => "Fighter",
            Class::Monk => "Monk",
            Class::Paladin => "Paladin",
            Class::Ranger => "Ranger",
            Class::Rogue => "Rogue",
            Class::Sorcerer => "Sorcerer",
            Class::Warlock => "Warlock",
            Class::Wizard => "Wizard",
        }
    }
    pub fn blurb(self) -> &'static str {
        match self {
            Class::Barbarian => "Rage incarnate. Shouts the Sending rather than casting it.",
            Class::Bard => "Weaves magic from words. Born for a voice spell.",
            Class::Cleric => "A voice for the divine. Their calls carry a blessing.",
            Class::Druid => "Speaks for the wild. The wind itself carries their words.",
            Class::Fighter => "Disciplined and dependable. Always picks up.",
            Class::Monk => "Calm, precise, few words. Each one lands.",
            Class::Paladin => "Bound by an oath. Their word is good.",
            Class::Ranger => "Wanders the far edges. Calls in from the wilderness.",
            Class::Rogue => "Quiet, clever, hard to trace. Appreciates encryption.",
            Class::Sorcerer => "Magic in the blood. Casts Sending without a second thought.",
            Class::Warlock => "Power from a strange pact. Someone else may be listening.",
            Class::Wizard => "Scholar of the arcane. Wrote the footnotes on Sending.",
        }
    }
    pub fn hit_die(self) -> u32 {
        match self {
            Class::Barbarian => 12,
            Class::Fighter | Class::Paladin | Class::Ranger => 10,
            Class::Sorcerer | Class::Wizard => 6,
            _ => 8,
        }
    }
    /// Abilities from most to least important, for the "suggest" button.
    pub fn priority(self) -> [usize; 6] {
        match self {
            Class::Barbarian => [STR, CON, DEX, WIS, CHA, INT],
            Class::Bard => [CHA, DEX, CON, WIS, INT, STR],
            Class::Cleric => [WIS, CON, STR, CHA, DEX, INT],
            Class::Druid => [WIS, CON, DEX, INT, CHA, STR],
            Class::Fighter => [STR, CON, DEX, WIS, CHA, INT],
            Class::Monk => [DEX, WIS, CON, STR, INT, CHA],
            Class::Paladin => [STR, CHA, CON, WIS, DEX, INT],
            Class::Ranger => [DEX, WIS, CON, STR, INT, CHA],
            Class::Rogue => [DEX, CON, INT, CHA, WIS, STR],
            Class::Sorcerer => [CHA, CON, DEX, WIS, INT, STR],
            Class::Warlock => [CHA, CON, DEX, WIS, INT, STR],
            Class::Wizard => [INT, CON, DEX, WIS, CHA, STR],
        }
    }
    /// Title by tier (levels 1-4, 5-10, 11-16, 17-20).
    pub fn titles(self) -> [&'static str; 4] {
        match self {
            Class::Barbarian => ["Brawler", "Berserker", "Warlord", "Storm of the North"],
            Class::Bard => ["Rhymer", "Troubadour", "Loremaster", "Voice of Ages"],
            Class::Cleric => ["Acolyte", "Priest", "High Priest", "Hand of the Gods"],
            Class::Druid => ["Initiate", "Grove Warden", "Archdruid", "Heart of the Wild"],
            Class::Fighter => ["Recruit", "Veteran", "Champion", "Warmaster"],
            Class::Monk => ["Novice", "Disciple", "Master", "Grandmaster"],
            Class::Paladin => ["Squire", "Knight", "Crusader", "Paragon"],
            Class::Ranger => ["Scout", "Pathfinder", "Warden", "Lord of the Wilds"],
            Class::Rogue => ["Cutpurse", "Shadow", "Master Thief", "Guildmaster"],
            Class::Sorcerer => ["Spark", "Stormcaller", "Archon", "Living Arcana"],
            Class::Warlock => ["Pactbound", "Hexblade", "Eldritch Master", "Voice Beyond"],
            Class::Wizard => ["Apprentice", "Mage", "Magus", "Archmage"],
        }
    }
    /// A small glyph for lists and cards.
    pub fn sigil(self) -> char {
        match self {
            Class::Barbarian => '⚔',
            Class::Bard => '♪',
            Class::Cleric => '✚',
            Class::Druid => '❦',
            Class::Fighter => '⛨',
            Class::Monk => '☯',
            Class::Paladin => '✠',
            Class::Ranger => '➶',
            Class::Rogue => '◆',
            Class::Sorcerer => '✶',
            Class::Warlock => '☾',
            Class::Wizard => '✦',
        }
    }
    /// A tiny portrait (5 rows, 9 columns).
    pub fn portrait(self) -> [&'static str; 5] {
        match self {
            Class::Barbarian => [
                "  \\ _ /  ",
                "  (ò_ó)  ",
                " /|###|\\⚔",
                "  |___|  ",
                "  /   \\  ",
            ],
            Class::Bard => [
                "   ___   ",
                "  (^‿^)  ",
                "  /|♪|\\  ",
                "   |_|   ",
                "   / \\   ",
            ],
            Class::Cleric => [
                "    ✚    ",
                "  (•_•)  ",
                "  /|✚|\\  ",
                "   |_|   ",
                "   / \\   ",
            ],
            Class::Druid => [
                "  ❦ ^ ❦  ",
                "  (•ᴗ•)  ",
                " ❦/|~|\\  ",
                "   |_|   ",
                "   / \\   ",
            ],
            Class::Fighter => [
                "   [=]   ",
                "  (•_•)  ",
                " ⛨/|#|\\  ",
                "   |_|   ",
                "   / \\   ",
            ],
            Class::Monk => [
                "         ",
                "  (-_-)  ",
                "  \\|☯|/  ",
                "   |_|   ",
                "   / \\   ",
            ],
            Class::Paladin => [
                "   ╓╖    ",
                "  (•_•)  ",
                " ✠/|✠|\\  ",
                "   |_|   ",
                "   / \\   ",
            ],
            Class::Ranger => [
                "   /\\    ",
                "  (•_•)  ",
                "  /|=|\\➶ ",
                "   |_|   ",
                "   / \\   ",
            ],
            Class::Rogue => [
                "   ___   ",
                "  (¬_¬)  ",
                "  /|▒|\\◆ ",
                "   |_|   ",
                "   / \\   ",
            ],
            Class::Sorcerer => [
                "  ✶   ✶  ",
                "  (°o°)  ",
                "  /|*|\\✶ ",
                "   |_|   ",
                "   / \\   ",
            ],
            Class::Warlock => [
                "  ☾ ▲    ",
                "  (◉_◉)  ",
                "  /|▓|\\  ",
                "   |_|   ",
                "   / \\   ",
            ],
            Class::Wizard => [
                "    /\\   ",
                "   /✦ \\  ",
                "  (•_•)| ",
                "  /|~|\\| ",
                "   / \\ | ",
            ],
        }
    }
    pub fn from_key(k: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|c| c.key() == k)
    }
    pub fn index(self) -> usize {
        Self::ALL.iter().position(|c| *c == self).unwrap_or(0)
    }
}

/// A stable ink colour for a class, used when a sheet has no chosen colour.
pub fn class_ink(class: Class) -> [u8; 3] {
    match class {
        Class::Barbarian => [140, 52, 40],
        Class::Bard => [122, 74, 150],
        Class::Cleric => [176, 148, 72],
        Class::Druid => [58, 110, 72],
        Class::Fighter => [72, 86, 112],
        Class::Monk => [120, 92, 64],
        Class::Paladin => [168, 132, 48],
        Class::Ranger => [64, 104, 78],
        Class::Rogue => [72, 64, 96],
        Class::Sorcerer => [150, 64, 96],
        Class::Warlock => [88, 62, 130],
        Class::Wizard => [56, 88, 150],
    }
}

/// A mark in `0..SIGIL_COUNT` derived from a name. Same name, same mark.
/// Friends do not send a portrait (the card format stays as it is), so the
/// window draws this instead.
pub fn mark_for(name: &str) -> u8 {
    let mut h: u32 = 2_166_136_261;
    for b in name.bytes() {
        h ^= b as u32;
        h = h.wrapping_mul(16_777_619);
    }
    (h % u32::from(SIGIL_COUNT)) as u8
}

pub fn parse_ink(s: &str) -> Option<[u8; 3]> {
    let s = s.trim().trim_start_matches('#');
    if s.len() != 6 || !s.chars().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    let n = u32::from_str_radix(s, 16).ok()?;
    Some([(n >> 16) as u8, ((n >> 8) & 0xff) as u8, (n & 0xff) as u8])
}

pub fn ink_hex(ink: [u8; 3]) -> String {
    format!("{:02x}{:02x}{:02x}", ink[0], ink[1], ink[2])
}

/// One line for the call's text channel. The call already carries text, so
/// a roll needs no new packet type.
pub fn roll_line(who: &str, sides: u32, face: u32) -> String {
    let who = if who.is_empty() { "Someone" } else { who };
    let mark = match (sides, face) {
        (20, 20) => " Natural 20.",
        (20, 1) => " Natural 1.",
        _ => "",
    };
    format!("{who} rolls 1d{sides}: {face}.{mark}")
}

// --------------------------------------------------------------- levels ---

/// Total XP needed to reach `level`: 0, 100, 300, 600, 1000, ...
pub fn xp_for_level(level: u32) -> u32 {
    50 * level * level.saturating_sub(1)
}

pub fn level_for_xp(xp: u32) -> u32 {
    (1..=MAX_LEVEL)
        .rev()
        .find(|&l| xp >= xp_for_level(l))
        .unwrap_or(1)
}

/// 0..=3 for levels 1-4, 5-10, 11-16, 17-20.
pub fn tier(level: u32) -> usize {
    match level {
        0..=4 => 0,
        5..=10 => 1,
        11..=16 => 2,
        _ => 3,
    }
}

/// XP for a call: 1 per 6 seconds (10 a minute), 5 for casting, 25 for a
/// natural 20 on the opening roll.
pub fn call_xp(secs: u64, opening_roll: u32) -> u32 {
    let time = (secs / 6).min(10_000) as u32;
    time + 5 + if opening_roll == 20 { 25 } else { 0 }
}

/// What the opening d20 means. Purely cosmetic: the call is already up.
pub fn omen(roll: u32) -> &'static str {
    match roll {
        20 => "NATURAL 20! Your Sending arrives with a peal of distant bells.",
        1 => "Natural 1. Your Sending arrives smelling faintly of onions. (It works fine.)",
        2..=5 => "The spell sputters, then catches. Close enough.",
        6..=10 => "The spell takes hold.",
        11..=15 => "The spell takes hold cleanly.",
        _ => "A strong casting. The words arrive crisp as frost.",
    }
}

// ---------------------------------------------------------------- hero ---

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Hero {
    pub name: String,
    pub ancestry: Ancestry,
    pub class: Class,
    /// The six rolls, in the order they were made. Rolled once, kept forever.
    pub rolls: Vec<StatRoll>,
    /// Rolled totals assigned to abilities, before ancestry bonuses.
    /// `None` while the roll is made but not yet assigned.
    pub base: Option<[u8; 6]>,
    pub xp: u32,
    pub casts: u32,
    pub natural_20s: u32,
    /// Which procedural mark the desktop window draws. Not sent on the wire.
    pub sigil: u8,
    /// Chosen ink, `rrggbb` in the sheet. Not sent on the wire.
    pub ink: [u8; 3],
}

/// Outcome of finishing a call.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reward {
    pub xp: u32,
    pub old_level: u32,
    pub new_level: u32,
}

/// Names: letters, digits, spaces, and ' - . — nothing a terminal or the card
/// format could misread.
pub fn valid_name_char(c: char) -> bool {
    c.is_alphanumeric() || matches!(c, ' ' | '\'' | '-' | '.')
}

pub fn clean_name(s: &str) -> String {
    let s: String = s
        .chars()
        .filter(|&c| valid_name_char(c))
        .take(MAX_NAME)
        .collect();
    s.trim().to_string()
}

impl Hero {
    pub fn new(name: &str, ancestry: Ancestry, class: Class) -> Result<Self> {
        let name = clean_name(name);
        if name.is_empty() {
            bail!("every hero needs a name");
        }
        Ok(Hero {
            name,
            ancestry,
            class,
            rolls: Vec::new(),
            base: None,
            xp: 0,
            casts: 0,
            natural_20s: 0,
            sigil: (class.index() as u8) % SIGIL_COUNT,
            ink: class_ink(class),
        })
    }

    /// A finished hero: stats rolled once and assigned the way the class likes.
    pub fn seat(
        name: &str,
        ancestry: Ancestry,
        class: Class,
        sigil: u8,
        ink: [u8; 3],
        dice: &mut dyn Dice,
    ) -> Result<Self> {
        let mut hero = Self::new(name, ancestry, class)?;
        hero.sigil = sigil % SIGIL_COUNT;
        hero.ink = ink;
        hero.roll_stats(dice)?;
        let order = hero.suggested_order();
        hero.assign(order)?;
        Ok(hero)
    }

    /// Short line under the name on a card: "Elf Bard 1 (Rhymer)".
    pub fn blurb(&self) -> String {
        format!(
            "{} {} {} ({})",
            self.ancestry.name(),
            self.class.name(),
            self.level(),
            self.title()
        )
    }

    /// Roll all six abilities. Refuses if they were already rolled.
    pub fn roll_stats(&mut self, d: &mut dyn Dice) -> Result<()> {
        if !self.rolls.is_empty() {
            bail!("the dice have spoken; stats are rolled once");
        }
        self.rolls = (0..6).map(|_| StatRoll::roll(d)).collect();
        Ok(())
    }

    /// Assign roll `order[i]` to ability `i`. Each roll must be used once.
    pub fn assign(&mut self, order: [usize; 6]) -> Result<()> {
        if self.rolls.len() != 6 {
            bail!("roll your stats first");
        }
        let mut seen = [false; 6];
        for &r in &order {
            if r >= 6 || seen[r] {
                bail!("each roll must be used exactly once");
            }
            seen[r] = true;
        }
        self.base = Some(order.map(|r| self.rolls[r].total()));
        Ok(())
    }

    /// Best roll to the class's most important ability, and so on down.
    pub fn suggested_order(&self) -> [usize; 6] {
        let mut by_total: Vec<usize> = (0..self.rolls.len().min(6)).collect();
        by_total.sort_by_key(|&r| std::cmp::Reverse(self.rolls[r].total()));
        let mut order = [0usize; 6];
        for (rank, &ability) in self.class.priority().iter().enumerate() {
            order[ability] = by_total.get(rank).copied().unwrap_or(rank);
        }
        order
    }

    pub fn is_complete(&self) -> bool {
        self.base.is_some()
    }

    /// Final ability scores (base + ancestry bonus, max 20).
    pub fn scores(&self) -> [u8; 6] {
        let base = self.base.unwrap_or([10; 6]);
        let bonus = self.ancestry.bonus();
        std::array::from_fn(|i| (base[i] + bonus[i]).min(20))
    }

    pub fn level(&self) -> u32 {
        level_for_xp(self.xp)
    }

    pub fn title(&self) -> &'static str {
        self.class.titles()[tier(self.level())]
    }

    /// Max HP: full hit die at level 1, then the average per level.
    pub fn hp(&self) -> u32 {
        let con = modifier(self.scores()[CON]);
        let die = self.class.hit_die() as i32;
        let first = (die + con).max(1);
        let per = (die / 2 + 1 + con).max(1);
        (first + per * (self.level() as i32 - 1)) as u32
    }

    /// Armour-free AC: 10 + DEX.
    pub fn ac(&self) -> i32 {
        10 + modifier(self.scores()[DEX])
    }

    /// One-line summary, e.g. "Thalia, Elf Bard 3 (Troubadour)".
    pub fn summary(&self) -> String {
        format!(
            "{}, {} {} {} ({})",
            self.name,
            self.ancestry.name(),
            self.class.name(),
            self.level(),
            self.title()
        )
    }

    pub fn award(&mut self, call_secs: u64, opening_roll: u32) -> Reward {
        let old_level = self.level();
        let xp = call_xp(call_secs, opening_roll);
        self.xp = self.xp.saturating_add(xp);
        self.casts += 1;
        if opening_roll == 20 {
            self.natural_20s += 1;
        }
        Reward {
            xp,
            old_level,
            new_level: self.level(),
        }
    }

    /// More time on a casting that reconnected after a drop: time XP only
    /// (the cast, its roll and any natural-20 bonus were counted already).
    pub fn award_more(&mut self, call_secs: u64) -> Reward {
        let old_level = self.level();
        let xp = (call_secs / 6).min(10_000) as u32;
        self.xp = self.xp.saturating_add(xp);
        Reward {
            xp,
            old_level,
            new_level: self.level(),
        }
    }

    // ----- persistence: a small key=value file next to identity.key -----

    pub fn to_file_string(&self) -> String {
        let rolls = self
            .rolls
            .iter()
            .map(|r| r.dice.map(|d| d.to_string()).join(","))
            .collect::<Vec<_>>()
            .join(" ");
        let mut s = format!(
            "# {} character sheet. Stats are rolled once; editing this file is cheating.\n\
             name={}\nancestry={}\nclass={}\nrolls={}\n",
            crate::APP_NAME,
            self.name,
            self.ancestry.key(),
            self.class.key(),
            rolls
        );
        if let Some(b) = self.base {
            s.push_str(&format!("base={}\n", b.map(|x| x.to_string()).join(",")));
        }
        s.push_str(&format!(
            "xp={}\ncasts={}\nnatural_20s={}\nsigil={}\nink={}\n",
            self.xp,
            self.casts,
            self.natural_20s,
            self.sigil % SIGIL_COUNT,
            ink_hex(self.ink)
        ));
        s
    }

    pub fn from_file_string(s: &str) -> Result<Self> {
        let get = |k: &str| {
            s.lines()
                .filter_map(|l| l.split_once('='))
                .find(|(key, _)| key.trim() == k)
                .map(|(_, v)| v.trim().to_string())
        };
        let num = |k: &str| -> Result<u32> {
            get(k)
                .map(|v| v.parse::<u32>().with_context(|| format!("bad {k}")))
                .unwrap_or(Ok(0))
        };
        let name = clean_name(&get("name").context("no name")?);
        if name.is_empty() {
            bail!("no name");
        }
        let ancestry =
            Ancestry::from_key(&get("ancestry").unwrap_or_default()).context("unknown ancestry")?;
        let class = Class::from_key(&get("class").unwrap_or_default()).context("unknown class")?;
        let mut rolls = Vec::new();
        for r in get("rolls").unwrap_or_default().split_whitespace() {
            let d: Vec<u8> = r
                .split(',')
                .map(|x| x.parse::<u8>())
                .collect::<Result<_, _>>()
                .context("bad rolls")?;
            let dice: [u8; 4] = d.try_into().map_err(|_| anyhow::anyhow!("bad rolls"))?;
            if dice.iter().any(|&x| !(1..=6).contains(&x)) {
                bail!("bad rolls");
            }
            rolls.push(StatRoll { dice });
        }
        if !rolls.is_empty() && rolls.len() != 6 {
            bail!("bad rolls");
        }
        let base = match get("base") {
            Some(b) if !b.is_empty() => {
                let v: Vec<u8> = b
                    .split(',')
                    .map(|x| x.trim().parse::<u8>())
                    .collect::<Result<_, _>>()
                    .context("bad base")?;
                let arr: [u8; 6] = v.try_into().map_err(|_| anyhow::anyhow!("bad base"))?;
                // The scores must be a permutation of the rolled totals.
                let mut want: Vec<u8> = rolls.iter().map(|r| r.total()).collect();
                let mut got = arr.to_vec();
                want.sort_unstable();
                got.sort_unstable();
                if want != got {
                    bail!("base scores don't match the rolls");
                }
                Some(arr)
            }
            _ => None,
        };
        let sigil = get("sigil")
            .and_then(|v| v.parse::<u8>().ok())
            .filter(|n| *n < SIGIL_COUNT)
            .unwrap_or((class.index() as u8) % SIGIL_COUNT);
        let ink = get("ink")
            .and_then(|v| parse_ink(&v))
            .unwrap_or_else(|| class_ink(class));
        Ok(Hero {
            name,
            ancestry,
            class,
            rolls,
            base,
            xp: num("xp")?,
            casts: num("casts")?,
            natural_20s: num("natural_20s")?,
            sigil,
            ink,
        })
    }

    pub fn load(path: &Path) -> Result<Option<Self>> {
        if !path.exists() {
            return Ok(None);
        }
        let s = fs::read_to_string(path)?;
        Ok(Some(Hero::from_file_string(&s).with_context(|| {
            format!("{} is damaged", path.display())
        })?))
    }

    // ----- the card a friend sees -----

    /// `card-v1|name|ancestry|class|level|s,s,s,s,s,s|hp|d20`
    pub fn card(&self, opening_roll: u32) -> String {
        format!(
            "card-v1|{}|{}|{}|{}|{}|{}|{}",
            self.name,
            self.ancestry.key(),
            self.class.key(),
            self.level(),
            self.scores().map(|x| x.to_string()).join(","),
            self.hp(),
            opening_roll
        )
    }
}

/// A friend's card, as received. Everything in it came from the network, so
/// it is validated and the name is scrubbed before it is ever drawn.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PeerCard {
    pub name: String,
    pub ancestry: Ancestry,
    pub class: Class,
    pub level: u32,
    pub scores: [u8; 6],
    pub hp: u32,
    pub roll: u32,
}

impl PeerCard {
    pub fn parse(s: &str) -> Option<Self> {
        let f: Vec<&str> = s.split('|').collect();
        if f.len() != 8 || f[0] != "card-v1" {
            return None;
        }
        let name = clean_name(f[1]);
        if name.is_empty() {
            return None;
        }
        let scores: Vec<u8> = f[5]
            .split(',')
            .map(|x| x.parse::<u8>().ok().filter(|v| (1..=30).contains(v)))
            .collect::<Option<_>>()?;
        Some(PeerCard {
            name,
            ancestry: Ancestry::from_key(f[2])?,
            class: Class::from_key(f[3])?,
            level: f[4].parse().ok().filter(|l| (1..=MAX_LEVEL).contains(l))?,
            scores: scores.try_into().ok()?,
            hp: f[6].parse().ok().filter(|&h: &u32| h <= 999)?,
            roll: f[7].parse().ok().filter(|r| (1..=20).contains(r))?,
        })
    }

    pub fn title(&self) -> &'static str {
        self.class.titles()[tier(self.level)]
    }

    pub fn blurb(&self) -> String {
        format!(
            "{} {} {} ({})",
            self.ancestry.name(),
            self.class.name(),
            self.level,
            self.title()
        )
    }
}

/// Elder Futhark runes for the safety-number seal (decoration; the digits are
/// what you read aloud).
const RUNES: [char; 24] = [
    'ᚠ', 'ᚢ', 'ᚦ', 'ᚨ', 'ᚱ', 'ᚲ', 'ᚷ', 'ᚹ', 'ᚺ', 'ᚾ', 'ᛁ', 'ᛃ', 'ᛇ', 'ᛈ', 'ᛉ', 'ᛊ', 'ᛏ', 'ᛒ', 'ᛖ',
    'ᛗ', 'ᛚ', 'ᛜ', 'ᛞ', 'ᛟ',
];

/// One rune per 5-digit group of a safety number.
pub fn runes(safety_number: &str) -> String {
    safety_number
        .split_whitespace()
        .filter_map(|g| g.parse::<u32>().ok())
        .map(|n| RUNES[(n % 24) as usize])
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Plays back a fixed list of rolls.
    struct Loaded(Vec<u32>, usize);
    impl Dice for Loaded {
        fn roll(&mut self, sides: u32) -> u32 {
            let v = self.0[self.1 % self.0.len()];
            self.1 += 1;
            assert!(v >= 1 && v <= sides);
            v
        }
    }

    #[test]
    fn four_d6_drops_the_lowest() {
        let r = StatRoll { dice: [3, 1, 6, 1] };
        assert_eq!(r.dropped(), 1);
        assert_eq!(r.total(), 10);
        assert_eq!(StatRoll { dice: [6; 4] }.total(), 18);
        assert_eq!(StatRoll { dice: [1; 4] }.total(), 3);
    }

    #[test]
    fn os_dice_cover_every_face_and_nothing_else() {
        let mut seen = [0u32; 21];
        for _ in 0..4000 {
            seen[OsDice.roll(20) as usize] += 1;
        }
        assert_eq!(seen[0], 0);
        assert!(seen[1..].iter().all(|&n| n > 0));
        for _ in 0..200 {
            let t = StatRoll::roll(&mut OsDice).total();
            assert!((3..=18).contains(&t));
        }
    }

    #[test]
    fn modifiers_round_down() {
        assert_eq!(modifier(3), -4);
        assert_eq!(modifier(9), -1);
        assert_eq!(modifier(10), 0);
        assert_eq!(modifier(11), 0);
        assert_eq!(modifier(18), 4);
        assert_eq!(signed(2), "+2");
        assert_eq!(signed(-1), "-1");
    }

    fn rolled_hero() -> Hero {
        let mut h = Hero::new("Thalia", Ancestry::Elf, Class::Bard).unwrap();
        // Totals: 15, 14, 13, 12, 10, 8.
        let mut d = Loaded(
            vec![
                5, 5, 5, 1, 5, 5, 4, 1, 5, 4, 4, 1, 4, 4, 4, 1, 4, 3, 3, 1, 3, 3, 2, 1,
            ],
            0,
        );
        h.roll_stats(&mut d).unwrap();
        h
    }

    #[test]
    fn stats_are_rolled_once_and_assigned_once_each() {
        let mut h = rolled_hero();
        let totals: Vec<u8> = h.rolls.iter().map(|r| r.total()).collect();
        assert_eq!(totals, vec![15, 14, 13, 12, 10, 8]);
        assert!(h.roll_stats(&mut OsDice).is_err(), "no rerolls");
        assert!(h.assign([0, 0, 1, 2, 3, 4]).is_err());
        assert!(h.assign([0, 1, 2, 3, 4, 9]).is_err());
        // Bard: CHA first, then DEX, CON, WIS, INT, STR.
        let order = h.suggested_order();
        h.assign(order).unwrap();
        assert_eq!(h.base, Some([8, 14, 13, 10, 12, 15]));
        // Elf +2 DEX.
        assert_eq!(h.scores(), [8, 16, 13, 10, 12, 15]);
        assert_eq!(h.ac(), 13);
        assert_eq!(h.hp(), 9); // d8 + CON(+1)
    }

    #[test]
    fn levels_and_rewards() {
        assert_eq!(level_for_xp(0), 1);
        assert_eq!(level_for_xp(99), 1);
        assert_eq!(level_for_xp(100), 2);
        assert_eq!(level_for_xp(300), 3);
        assert_eq!(level_for_xp(u32::MAX), MAX_LEVEL);
        assert_eq!(call_xp(60, 7), 15);
        assert_eq!(call_xp(60, 20), 40);
        let mut h = rolled_hero();
        h.assign(h.suggested_order()).unwrap();
        let r = h.award(600, 20); // ten minutes, natural 20
        assert_eq!(r.xp, 130);
        assert_eq!((r.old_level, r.new_level), (1, 2));
        assert_eq!(h.casts, 1);
        assert_eq!(h.natural_20s, 1);
        assert_eq!(h.title(), "Rhymer");
        h.xp = xp_for_level(5);
        assert_eq!(h.title(), "Troubadour");
    }

    #[test]
    fn sheet_roundtrips_and_rejects_tampering() {
        let mut h = rolled_hero();
        let draft = Hero::from_file_string(&h.to_file_string()).unwrap();
        assert_eq!(draft, h);
        assert!(!draft.is_complete());
        h.assign(h.suggested_order()).unwrap();
        h.xp = 420;
        let s = h.to_file_string();
        assert_eq!(Hero::from_file_string(&s).unwrap(), h);
        let cheat = s.replace("base=8,14,13,10,12,15", "base=18,18,18,18,18,18");
        assert!(Hero::from_file_string(&cheat).is_err());
    }

    #[test]
    fn names_are_scrubbed() {
        assert_eq!(clean_name("  Sir Galen\x1b[31m|x  "), "Sir Galen31mx");
        assert_eq!(clean_name(&"a".repeat(50)).len(), MAX_NAME);
        assert!(Hero::new("\x07|", Ancestry::Human, Class::Rogue).is_err());
    }

    #[test]
    fn cards_roundtrip_and_hostile_cards_are_rejected() {
        let mut h = rolled_hero();
        h.assign(h.suggested_order()).unwrap();
        let card = h.card(17);
        assert!(card.len() <= sending_proto::packet::MAX_CARD);
        let p = PeerCard::parse(&card).unwrap();
        assert_eq!(p.name, "Thalia");
        assert_eq!(p.class, Class::Bard);
        assert_eq!(p.scores, h.scores());
        assert_eq!(p.roll, 17);
        assert_eq!(p.title(), "Rhymer");
        assert!(
            PeerCard::parse("").is_none(),
            "an empty card means 'not shared'"
        );
        assert!(PeerCard::parse("card-v2|x|elf|bard|1|1,1,1,1,1,1|1|1").is_none());
        assert!(PeerCard::parse("card-v1|x|lich|bard|1|1,1,1,1,1,1|1|1").is_none());
        assert!(PeerCard::parse("card-v1|x|elf|bard|99|1,1,1,1,1,1|1|1").is_none());
        assert!(PeerCard::parse("card-v1|x|elf|bard|1|1,1,1|1|1").is_none());
        let evil =
            PeerCard::parse("card-v1|\x1b]0;pwned\x07Bob|elf|bard|1|9,9,9,9,9,9|5|3").unwrap();
        assert_eq!(evil.name, "0pwnedBob");
    }

    #[test]
    fn hostile_cards_never_panic_and_names_stay_clean() {
        let mut x: u64 = 0x1234_5678_9abc_def1;
        let mut rnd = move || {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            x
        };
        let pieces = [
            "card-v1",
            "|",
            "elf",
            "bard",
            "human",
            "wizard",
            "1",
            "20",
            "30",
            "999",
            "0",
            "9,9,9,9,9,9",
            ",",
            "\u{1b}[2J",
            "\u{202e}",
            "名前",
            "Ayla",
            "-",
            "'",
            "\n",
            "",
        ];
        let mut h = rolled_hero();
        h.assign(h.suggested_order()).unwrap();
        let real = h.card(7);
        for i in 0..50_000 {
            let s: String = if i % 2 == 0 {
                (0..(rnd() % 14))
                    .map(|_| pieces[(rnd() as usize) % pieces.len()])
                    .collect()
            } else {
                let mut c: Vec<char> = real.chars().collect();
                let at = (rnd() as usize) % c.len();
                c[at] = ['|', ',', '9', 'x', '\u{0}', 'é'][(rnd() as usize) % 6];
                c.into_iter().collect()
            };
            if let Some(p) = PeerCard::parse(&s) {
                assert!(!p.name.is_empty() && p.name.chars().all(valid_name_char));
                assert!((1..=MAX_LEVEL).contains(&p.level) && (1..=20).contains(&p.roll));
            }
        }
    }

    #[test]
    fn damaged_sheets_are_refused_never_panic() {
        let mut h = rolled_hero();
        h.assign(h.suggested_order()).unwrap();
        let good = h.to_file_string();
        assert!(Hero::from_file_string(&good).is_ok());
        let mut x: u64 = 0x0123_4567_89ab_cdef;
        let mut rnd = move || {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            x
        };
        let bytes: Vec<char> = "0123456789=,\n -abcxyz\u{1b}é99999999999999999999"
            .chars()
            .collect();
        for _ in 0..30_000 {
            let mut c: Vec<char> = good.chars().collect();
            for _ in 0..(1 + rnd() % 4) {
                let at = (rnd() as usize) % c.len();
                match rnd() % 3 {
                    0 => c[at] = bytes[(rnd() as usize) % bytes.len()],
                    1 => {
                        c.remove(at);
                    }
                    _ => c.insert(at, bytes[(rnd() as usize) % bytes.len()]),
                }
                if c.is_empty() {
                    break;
                }
            }
            let s: String = c.into_iter().collect();
            if let Ok(back) = Hero::from_file_string(&s) {
                // Whatever is accepted has sane scores.
                assert!(back.scores().iter().all(|v| (1..=30).contains(v)), "{s}");
            }
        }
    }

    #[test]
    fn a_reconnect_earns_time_but_not_another_cast() {
        let mut h = rolled_hero();
        h.assign(h.suggested_order()).unwrap();
        let first = h.award(60, 20);
        assert_eq!(first.xp, 10 + 5 + 25);
        let (casts, nat20s, xp) = (h.casts, h.natural_20s, h.xp);
        let more = h.award_more(60);
        assert_eq!(more.xp, 10, "only the time");
        assert_eq!((h.casts, h.natural_20s, h.xp), (casts, nat20s, xp + 10));
    }

    #[test]
    fn a_seat_keeps_its_look_and_old_sheets_still_open() {
        let mut dice = Loaded(
            vec![
                6, 5, 4, 3, 6, 5, 4, 3, 6, 5, 4, 3, 6, 5, 4, 3, 6, 5, 4, 3, 6, 5, 4, 3,
            ],
            0,
        );
        let hero = Hero::seat(
            "Ada",
            Ancestry::Human,
            Class::Wizard,
            4,
            [1, 2, 3],
            &mut dice,
        )
        .unwrap();
        assert!(hero.is_complete());
        assert_eq!(hero.sigil, 4);
        assert_eq!(hero.ink, [1, 2, 3]);
        assert_eq!(
            Hero::from_file_string(&hero.to_file_string()).unwrap(),
            hero
        );
        let old = hero
            .to_file_string()
            .lines()
            .filter(|l| !l.starts_with("sigil=") && !l.starts_with("ink="))
            .collect::<Vec<_>>()
            .join("\n");
        let bare = Hero::from_file_string(&old).unwrap();
        assert_eq!(bare.sigil, Class::Wizard.index() as u8);
        assert_eq!(bare.ink, class_ink(Class::Wizard));
        assert_eq!(bare.scores(), hero.scores());
        assert_eq!(roll_line("Ada", 20, 20), "Ada rolls 1d20: 20. Natural 20.");
        assert_eq!(roll_line("Ada", 20, 1), "Ada rolls 1d20: 1. Natural 1.");
        assert_eq!(roll_line("Ada", 6, 4), "Ada rolls 1d6: 4.");
        assert_eq!(mark_for("Ada"), mark_for("Ada"));
        assert!(mark_for("Ada") < SIGIL_COUNT);
    }

    #[test]
    fn seal_has_one_rune_per_group() {
        let sn = "40417 88213 09256 61190 37702 15548 92031 77460 21985 63307 48122 05519";
        assert_eq!(runes(sn).chars().count(), 12);
        assert_eq!(runes(sn), runes(sn));
    }
}
