//! A snapshot off the wire is somebody else's data. Before the window draws
//! it, make sure every index in it points at something real.

use super::data::Library;
use super::engine::{Phase, Run, BEAT_WINDOW, MAX_SEATS};
use std::collections::HashSet;

impl Run {
    pub fn sane(&self, lib: &Library) -> bool {
        let Some(quest) = lib.quest(&self.quest) else {
            return false;
        };
        if self.seats.is_empty()
            || self.seats.len() > MAX_SEATS
            || self.recent.len() > BEAT_WINDOW
            || self.steps > 30
        {
            return false;
        }
        let mut ids = HashSet::new();
        for s in &self.seats {
            let max = s.sheet_checked().map_or(0, |sh| sh.max_hp);
            if !ids.insert(s.id)
                || s.profile.sanitized() != s.profile
                || s.gear > 2
                || max == 0
                || s.hp < 0
                || s.hp > max
                || s.potions > 3
            {
                return false;
            }
        }
        let seats = self.seats.len();
        match &self.phase {
            Phase::Gather => true,
            Phase::Scene { scene, votes } => {
                usize::from(*scene) < quest.scenes.len() && votes.len() <= seats
            }
            Phase::Check {
                scene,
                choice,
                roller,
            } => {
                quest
                    .scenes
                    .get(usize::from(*scene))
                    .and_then(|s| s.choices.get(usize::from(*choice)))
                    .is_some_and(|c| c.check.is_some())
                    && usize::from(*roller) < seats
            }
            Phase::Fight(f) => {
                let monster = lib.monster(&f.monster);
                monster.is_some_and(|m| usize::from(f.intent) < m.moves.len())
                    && usize::from(f.target) < seats
                    && f.acts.len() <= seats
                    && f.hp <= 4000
                    && quest
                        .scenes
                        .get(usize::from(f.from.0))
                        .is_some_and(|s| usize::from(f.from.1) < s.choices.len())
            }
            Phase::Epilogue { e, s, c, .. } => {
                *e <= 2
                    && (*s == super::kit::NO_CHOICE
                        || quest
                            .scenes
                            .get(usize::from(*s))
                            .is_some_and(|sc| usize::from(*c) < sc.choices.len()))
            }
        }
    }
}
