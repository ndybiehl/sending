//! The hero on this computer. The sheet is the same file the terminal app
//! reads. A portrait and an ink colour stay in that file and never go on
//! the wire: the card format is unchanged, so older clients still parse it.

use sending::config::{write_private, Home};
use sending::hero::{self, Ancestry, Class, Dice, Hero, OsDice, SIGIL_COUNT};

/// What the creation screen is editing.
#[derive(Clone, Debug)]
pub struct Draft {
    pub name: String,
    pub ancestry: Ancestry,
    pub class: Class,
    pub sigil: u8,
    pub ink: [u8; 3],
    /// True when a finished sheet is being revised. Rolls and XP stay.
    pub editing: bool,
}

impl Draft {
    pub fn fresh() -> Self {
        let class = Class::Bard;
        Draft {
            name: String::new(),
            ancestry: Ancestry::Human,
            class,
            sigil: class.index() as u8,
            ink: hero::class_ink(class),
            editing: false,
        }
    }

    pub fn from_hero(hero: &Hero) -> Self {
        Draft {
            name: hero.name.clone(),
            ancestry: hero.ancestry,
            class: hero.class,
            sigil: hero.sigil,
            ink: hero.ink,
            editing: hero.is_complete(),
        }
    }
}

/// A sheet the call screen can send. `ready` is false until the hero is
/// finished (name, ancestry, class, and assigned rolls).
#[derive(Clone, Debug)]
pub struct Seated {
    pub card: String,
    pub name: String,
    pub ready: bool,
    pub roll: u32,
    pub sigil: u8,
    pub ink: [u8; 3],
    pub blurb: String,
}

pub fn seated(home: &Home) -> Seated {
    let empty = Seated {
        card: String::new(),
        name: String::new(),
        ready: false,
        roll: 0,
        sigil: 0,
        ink: hero::class_ink(Class::Bard),
        blurb: String::new(),
    };
    let Ok(Some(hero)) = Hero::load(&home.sheet_path()) else {
        return empty;
    };
    if !hero.is_complete() {
        return Seated {
            name: hero.name,
            ..empty
        };
    }
    let roll = OsDice.roll(20);
    Seated {
        card: hero.card(roll),
        name: hero.name.clone(),
        ready: true,
        roll,
        sigil: hero.sigil,
        ink: hero.ink,
        blurb: hero.blurb(),
    }
}

/// Write the draft. An existing finished hero keeps the rolls, the XP, and
/// the level. A missing or damaged sheet is replaced with a new one.
pub fn save(home: &Home, draft: &Draft) -> Result<Hero, String> {
    let name = hero::clean_name(&draft.name);
    if name.is_empty() {
        return Err("Every hero needs a name.".into());
    }
    let path = home.sheet_path();
    let existing = Hero::load(&path)
        .ok()
        .flatten()
        .filter(|h| h.is_complete() && !h.rolls.is_empty());
    let hero = if let Some(mut hero) = existing {
        hero.name = name;
        hero.ancestry = draft.ancestry;
        hero.class = draft.class;
        hero.sigil = draft.sigil % SIGIL_COUNT;
        hero.ink = draft.ink;
        if hero.base.is_none() {
            let order = hero.suggested_order();
            hero.assign(order).map_err(|e| e.to_string())?;
        }
        hero
    } else {
        let mut dice = OsDice;
        Hero::seat(
            &name,
            draft.ancestry,
            draft.class,
            draft.sigil,
            draft.ink,
            &mut dice,
        )
        .map_err(|e| e.to_string())?
    };
    write_private(&path, &hero.to_file_string()).map_err(|e| e.to_string())?;
    Ok(hero)
}

/// What a finished quest paid out.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Paid {
    pub xp: u32,
    pub old_level: u32,
    pub new_level: u32,
}

/// Add quest XP to the sheet on disk. `None` without a finished hero.
pub fn award_xp(home: &Home, xp: u32) -> Option<Paid> {
    let path = home.sheet_path();
    let mut hero = Hero::load(&path).ok().flatten().filter(Hero::is_complete)?;
    let old_level = hero.level();
    hero.xp = hero.xp.saturating_add(xp);
    write_private(&path, &hero.to_file_string()).ok()?;
    Some(Paid {
        xp,
        old_level,
        new_level: hero.level(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use sending::config::Home;

    fn home() -> (Home, std::path::PathBuf) {
        let dir = std::env::temp_dir().join(format!(
            "sending-hero-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        (Home { dir: dir.clone() }, dir)
    }

    #[test]
    fn a_new_hero_rolls_once_and_an_edit_keeps_the_rolls() {
        let (home, dir) = home();
        let mut draft = Draft::fresh();
        draft.name = "Thalia".into();
        draft.class = Class::Wizard;
        draft.sigil = 4;
        draft.ink = [10, 20, 30];
        let made = save(&home, &draft).unwrap();
        assert!(made.is_complete());
        assert_eq!(made.rolls.len(), 6);
        assert_eq!(made.sigil, 4);
        assert_eq!(made.ink, [10, 20, 30]);
        let rolls = made.rolls.clone();
        let xp = made.xp;

        draft.name = "Thalia Storm".into();
        draft.ancestry = Ancestry::Elf;
        let again = save(&home, &draft).unwrap();
        assert_eq!(again.name, "Thalia Storm");
        assert_eq!(again.ancestry, Ancestry::Elf);
        assert_eq!(again.rolls, rolls);
        assert_eq!(again.xp, xp);
        assert!(again.to_file_string().contains("sigil="));

        std::fs::write(home.sheet_path(), "this is not a sheet\n").unwrap();
        draft.name = "Reed".into();
        let replaced = save(&home, &draft).unwrap();
        assert_eq!(replaced.name, "Reed");
        assert!(replaced.is_complete());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn quest_xp_lands_on_the_sheet_and_can_level_a_hero() {
        let (home, dir) = home();
        assert_eq!(award_xp(&home, 50), None, "no sheet, no award");
        let mut draft = Draft::fresh();
        draft.name = "Thalia".into();
        let made = save(&home, &draft).unwrap();
        let paid = award_xp(&home, 400).unwrap();
        assert_eq!(paid.xp, 400);
        assert_eq!(paid.old_level, made.level());
        assert!(paid.new_level > paid.old_level);
        let after = Hero::load(&home.sheet_path()).unwrap().unwrap();
        assert_eq!(after.xp, made.xp + 400);
        assert_eq!(after.rolls, made.rolls);
        let _ = std::fs::remove_dir_all(dir);
    }
}
