//! Quests and monsters as data. Everything the Dungeon Master says lives in
//! JSON files under `quests/`, so a new adventure is a new file and no new
//! code. [`Library::validate`] is the contract those files must keep.

use super::kit::Skill;
use sending::hero::Class;
use serde::Deserialize;
use std::collections::HashSet;
use std::path::Path;

/// Words a quest may use between braces. [`crate::quest::dm`] fills them in.
pub const TOKENS: [&str; 8] = [
    "npc", "npc2", "monster", "monster2", "loot", "gold", "leader", "twist",
];

pub const MAX_CHOICES: usize = 4;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum End {
    Win,
    Partial,
    Lose,
}

impl End {
    pub fn code(self) -> u8 {
        match self {
            End::Win => 0,
            End::Partial => 1,
            End::Lose => 2,
        }
    }

    pub fn from_code(c: u8) -> Option<End> {
        match c {
            0 => Some(End::Win),
            1 => Some(End::Partial),
            2 => Some(End::Lose),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Twist {
    pub text: String,
    /// Added to every difficulty class in the quest.
    #[serde(default)]
    pub dc: i32,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Check {
    pub skill: String,
    pub dc: i32,
}

impl Check {
    pub fn skill(&self) -> Skill {
        Skill::from_key(&self.skill).unwrap_or(Skill::Perception)
    }
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Fight {
    /// A bestiary id, or `$monster` / `$monster2` for this run's picks.
    pub monster: String,
    /// What the DM says if the whole party falls.
    pub defeat: String,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Outcome {
    pub text: String,
    /// Hit points lost, before level scaling. Never lethal outside a fight.
    #[serde(default)]
    pub hurt: u32,
    /// Everyone is hurt, not just whoever rolled.
    #[serde(default)]
    pub hurt_all: bool,
    /// Percent of maximum hit points the whole party gets back.
    #[serde(default)]
    pub heal: u32,
    #[serde(default)]
    pub goto: Option<String>,
    #[serde(default)]
    pub end: Option<End>,
    #[serde(default)]
    pub fight: Option<Fight>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Choice {
    pub label: String,
    /// Class keys. Empty means anyone. Otherwise somebody in the party must
    /// be one of these classes, and that person makes the roll.
    #[serde(default)]
    pub gate: Vec<String>,
    #[serde(default)]
    pub check: Option<Check>,
    pub pass: Outcome,
    #[serde(default)]
    pub fail: Option<Outcome>,
}

impl Choice {
    pub fn gate_classes(&self) -> Vec<Class> {
        self.gate
            .iter()
            .filter_map(|k| Class::from_key(k))
            .collect()
    }
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Scene {
    pub id: String,
    pub title: String,
    pub text: String,
    pub choices: Vec<Choice>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Quest {
    pub id: String,
    pub title: String,
    pub blurb: String,
    /// Bump when the file changes. Players on different revisions can't
    /// share a table, because their scene lists would not match.
    pub rev: u32,
    pub start: String,
    /// Bestiary ids the run picks `$monster` and `$monster2` from.
    pub monsters: Vec<String>,
    /// Optional lists that replace the built-in names and treasures.
    #[serde(default)]
    pub npcs: Vec<String>,
    #[serde(default)]
    pub loot: Vec<String>,
    pub twists: Vec<Twist>,
    pub scenes: Vec<Scene>,
}

impl Quest {
    pub fn scene_index(&self, id: &str) -> Option<usize> {
        self.scenes.iter().position(|s| s.id == id)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MoveKind {
    Strike,
    Heavy,
    Sweep,
    Drain,
    Brace,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MoveDef {
    pub name: String,
    pub kind: MoveKind,
    /// What the DM says the monster is about to do. `{target}` is filled in.
    pub tell: String,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Monster {
    pub id: String,
    pub name: String,
    pub blurb: String,
    /// Hit points for one level-1 hero.
    pub hp: i32,
    pub ac: i32,
    pub to_hit: i32,
    pub damage: i32,
    pub moves: Vec<MoveDef>,
}

#[derive(Deserialize)]
struct BestiaryFile {
    monsters: Vec<Monster>,
}

#[derive(Clone, Debug, Default)]
pub struct Library {
    pub quests: Vec<Quest>,
    pub monsters: Vec<Monster>,
}

const BESTIARY: &str = include_str!("../../quests/bestiary.json");
const SHIPPED: [&str; 6] = [
    include_str!("../../quests/goblin_cave.json"),
    include_str!("../../quests/haunted_mill.json"),
    include_str!("../../quests/missing_caravan.json"),
    include_str!("../../quests/tavern_brawl.json"),
    include_str!("../../quests/dragon_egg.json"),
    include_str!("../../quests/drowned_shrine.json"),
];

impl Library {
    /// The adventures that ship with the app. Checked by the tests, so a
    /// broken file never reaches a release.
    pub fn builtin() -> Library {
        Library::parse(BESTIARY, &SHIPPED).expect("the shipped quests are valid")
    }

    pub fn parse(bestiary: &str, quests: &[&str]) -> Result<Library, String> {
        let file: BestiaryFile =
            serde_json::from_str(bestiary).map_err(|e| format!("bestiary: {e}"))?;
        let mut lib = Library {
            quests: Vec::new(),
            monsters: file.monsters,
        };
        for (i, text) in quests.iter().enumerate() {
            let q: Quest =
                serde_json::from_str(text).map_err(|e| format!("quest #{}: {e}", i + 1))?;
            lib.quests.push(q);
        }
        let problems = lib.validate();
        if problems.is_empty() {
            Ok(lib)
        } else {
            Err(problems.join("; "))
        }
    }

    /// Add every valid `*.json` quest in a folder. A bad file is skipped and
    /// named in the returned notes; it never takes the others down.
    pub fn add_folder(&mut self, dir: &Path) -> Vec<String> {
        let mut notes = Vec::new();
        let Ok(rd) = std::fs::read_dir(dir) else {
            return notes;
        };
        let mut files: Vec<_> = rd
            .filter_map(Result::ok)
            .map(|e| e.path())
            .filter(|p| p.extension().is_some_and(|x| x == "json"))
            .collect();
        files.sort();
        for path in files {
            let label = path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            let Ok(text) = std::fs::read_to_string(&path) else {
                notes.push(format!("{label}: unreadable"));
                continue;
            };
            let quest: Quest = match serde_json::from_str(&text) {
                Ok(q) => q,
                Err(e) => {
                    notes.push(format!("{label}: {e}"));
                    continue;
                }
            };
            if self.quest(&quest.id).is_some() {
                notes.push(format!("{label}: id {} is already taken", quest.id));
                continue;
            }
            self.quests.push(quest);
            let problems = self.problems_of(self.quests.len() - 1);
            if !problems.is_empty() {
                self.quests.pop();
                notes.push(format!("{label}: {}", problems.join("; ")));
            }
        }
        notes
    }

    pub fn quest(&self, id: &str) -> Option<&Quest> {
        self.quests.iter().find(|q| q.id == id)
    }

    pub fn monster(&self, id: &str) -> Option<&Monster> {
        self.monsters.iter().find(|m| m.id == id)
    }

    pub fn validate(&self) -> Vec<String> {
        let mut out = Vec::new();
        let mut ids = HashSet::new();
        for m in &self.monsters {
            if !ids.insert(m.id.as_str()) {
                out.push(format!("monster {} appears twice", m.id));
            }
            if m.hp < 1 || m.ac < 5 || m.damage < 1 || m.moves.is_empty() {
                out.push(format!("monster {} has silly numbers or no moves", m.id));
            }
            for mv in &m.moves {
                if let Some(t) = bad_token(&mv.tell, &["target", "monster"]) {
                    out.push(format!("monster {} move {}: {t}", m.id, mv.name));
                }
            }
        }
        let mut quest_ids = HashSet::new();
        for (i, q) in self.quests.iter().enumerate() {
            if !quest_ids.insert(q.id.as_str()) {
                out.push(format!("quest {} appears twice", q.id));
            }
            out.extend(self.problems_of(i));
        }
        out
    }

    fn problems_of(&self, qi: usize) -> Vec<String> {
        let q = &self.quests[qi];
        let at = |s: &str| format!("{}: {s}", q.id);
        let mut out = Vec::new();
        if q.id.is_empty()
            || !q
                .id
                .chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
            || q.id.len() > 24
        {
            out.push(at("id must be short lowercase letters, digits, or _"));
        }
        if q.title.is_empty() || q.blurb.is_empty() {
            out.push(at("needs a title and a blurb"));
        }
        if q.twists.len() < 2 {
            out.push(at("needs at least two twists"));
        }
        if q.monsters.is_empty() {
            out.push(at("needs at least one monster"));
        }
        for m in &q.monsters {
            if self.monster(m).is_none() {
                out.push(at(&format!("unknown monster {m}")));
            }
        }
        for text in std::iter::once(&q.blurb)
            .chain(q.twists.iter().map(|t| &t.text))
            .chain(q.npcs.iter())
            .chain(q.loot.iter())
        {
            if let Some(t) = bad_token(text, &TOKENS) {
                out.push(at(&t));
            }
        }
        if q.scenes.is_empty() || q.scenes.len() > 8 {
            out.push(at("needs between 1 and 8 scenes"));
        }
        let mut seen = HashSet::new();
        for s in &q.scenes {
            if !seen.insert(s.id.as_str()) {
                out.push(at(&format!("scene {} appears twice", s.id)));
            }
        }
        if q.scene_index(&q.start).is_none() {
            out.push(at("start scene does not exist"));
        }
        for s in &q.scenes {
            self.scene_problems(q, s, &mut out);
        }
        if out.is_empty() {
            graph_problems(q, &mut out);
        }
        out
    }

    fn scene_problems(&self, q: &Quest, s: &Scene, out: &mut Vec<String>) {
        let at = |m: &str| format!("{}/{}: {m}", q.id, s.id);
        if s.title.is_empty() || s.text.is_empty() || s.text.chars().count() > 900 {
            out.push(at("needs a title and 1-900 characters of text"));
        }
        if let Some(t) = bad_token(&s.text, &TOKENS) {
            out.push(at(&t));
        }
        if !(2..=MAX_CHOICES).contains(&s.choices.len()) {
            out.push(at("needs 2 to 4 choices"));
        }
        if !s.choices.iter().any(|c| c.gate.is_empty()) {
            out.push(at("needs at least one choice anyone can take"));
        }
        for (ci, c) in s.choices.iter().enumerate() {
            let at = |m: &str| format!("{}/{}#{}: {m}", q.id, s.id, ci + 1);
            if c.label.is_empty() || c.label.chars().count() > 70 {
                out.push(at("label must be 1-70 characters"));
            }
            if let Some(t) = bad_token(&c.label, &TOKENS) {
                out.push(at(&t));
            }
            for k in &c.gate {
                if Class::from_key(k).is_none() {
                    out.push(at(&format!("unknown class {k}")));
                }
            }
            match (&c.check, &c.fail) {
                (Some(ch), Some(_)) => {
                    if Skill::from_key(&ch.skill).is_none() {
                        out.push(at(&format!("unknown skill {}", ch.skill)));
                    }
                    if !(5..=25).contains(&ch.dc) {
                        out.push(at("dc must be 5 to 25"));
                    }
                }
                (Some(_), None) => out.push(at("a check needs a fail outcome")),
                (None, Some(_)) => out.push(at("a fail outcome needs a check")),
                (None, None) => {}
            }
            for o in std::iter::once(&c.pass).chain(c.fail.iter()) {
                self.outcome_problems(q, o, &at, out);
            }
        }
    }

    fn outcome_problems(
        &self,
        q: &Quest,
        o: &Outcome,
        at: &dyn Fn(&str) -> String,
        out: &mut Vec<String>,
    ) {
        if o.text.is_empty() || o.text.chars().count() > 700 {
            out.push(at("outcome text must be 1-700 characters"));
        }
        if let Some(t) = bad_token(&o.text, &TOKENS) {
            out.push(at(&t));
        }
        match (&o.goto, &o.end) {
            (Some(g), None) => {
                if q.scene_index(g).is_none() {
                    out.push(at(&format!("goto {g} does not exist")));
                }
            }
            (None, Some(_)) => {}
            _ => out.push(at("an outcome needs exactly one of goto or end")),
        }
        if o.hurt > 20 || o.heal > 100 {
            out.push(at("hurt is at most 20 and heal at most 100"));
        }
        if let Some(f) = &o.fight {
            let known = f.monster == "$monster"
                || f.monster == "$monster2"
                || self.monster(&f.monster).is_some();
            if !known {
                out.push(at(&format!("unknown monster {}", f.monster)));
            }
            if f.defeat.is_empty() {
                out.push(at("a fight needs defeat text"));
            }
            if let Some(t) = bad_token(&f.defeat, &TOKENS) {
                out.push(at(&t));
            }
        }
    }
}

/// Everything must be reachable, nothing may loop, and the story must be
/// able to end well and to end badly.
fn graph_problems(q: &Quest, out: &mut Vec<String>) {
    let edges = |si: usize| -> Vec<usize> {
        let mut v = Vec::new();
        for c in &q.scenes[si].choices {
            for o in std::iter::once(&c.pass).chain(c.fail.iter()) {
                if let Some(i) = o.goto.as_deref().and_then(|g| q.scene_index(g)) {
                    v.push(i);
                }
            }
        }
        v
    };
    let start = q.scene_index(&q.start).unwrap_or(0);
    let mut seen = vec![false; q.scenes.len()];
    let mut stack = vec![start];
    while let Some(i) = stack.pop() {
        if std::mem::replace(&mut seen[i], true) {
            continue;
        }
        stack.extend(edges(i));
    }
    for (i, s) in q.scenes.iter().enumerate() {
        if !seen[i] {
            out.push(format!("{}: scene {} can never be reached", q.id, s.id));
        }
    }
    // 0 = unvisited, 1 = on the path, 2 = done.
    fn walk(i: usize, state: &mut [u8], edges: &dyn Fn(usize) -> Vec<usize>) -> bool {
        state[i] = 1;
        for n in edges(i) {
            if state[n] == 1 || (state[n] == 0 && walk(n, state, edges)) {
                return true;
            }
        }
        state[i] = 2;
        false
    }
    let mut state = vec![0u8; q.scenes.len()];
    if walk(start, &mut state, &edges) {
        out.push(format!("{}: the scenes loop back on themselves", q.id));
    }
    let mut ends = Vec::new();
    for s in &q.scenes {
        for c in &s.choices {
            for o in std::iter::once(&c.pass).chain(c.fail.iter()) {
                if let Some(e) = o.end {
                    ends.push(e);
                }
            }
        }
    }
    if !ends.contains(&End::Win) {
        out.push(format!("{}: there is no winning ending", q.id));
    }
    if !ends.contains(&End::Lose) && !ends.contains(&End::Partial) {
        out.push(format!("{}: there is no way to lose", q.id));
    }
}

/// `None` when every `{word}` in the text is allowed and braces balance.
pub fn bad_token(text: &str, allowed: &[&str]) -> Option<String> {
    let mut rest = text;
    while let Some(i) = rest.find(['{', '}']) {
        if rest.as_bytes()[i] == b'}' {
            return Some("stray } in text".into());
        }
        let tail = &rest[i + 1..];
        let Some(j) = tail.find('}') else {
            return Some("unclosed { in text".into());
        };
        let word = &tail[..j];
        if !allowed.contains(&word) {
            return Some(format!("unknown token {{{word}}}"));
        }
        rest = &tail[j + 1..];
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mini(extra: &str) -> String {
        format!(
            r#"{{"id":"mini","title":"Mini","blurb":"b","rev":1,"start":"a",
            "monsters":["goblin"],"twists":[{{"text":"x"}},{{"text":"y","dc":1}}],
            "scenes":[{{"id":"a","title":"A","text":"t","choices":[
              {{"label":"one","pass":{{"text":"ok","end":"win"}}}},
              {extra}
            ]}}]}}"#
        )
    }

    const BEASTS: &str = r#"{"monsters":[{"id":"goblin","name":"Goblin","blurb":"b","hp":10,"ac":11,"to_hit":3,"damage":4,
        "moves":[{"name":"Stab","kind":"strike","tell":"{monster} lunges at {target}."}]}]}"#;

    #[test]
    fn a_small_valid_quest_loads() {
        let q = mini(r#"{"label":"two","pass":{"text":"no","end":"lose"}}"#);
        let lib = Library::parse(BEASTS, &[&q]).unwrap();
        assert_eq!(lib.quests.len(), 1);
        assert_eq!(lib.quest("mini").unwrap().scene_index("a"), Some(0));
        assert!(lib.monster("goblin").is_some());
    }

    #[test]
    fn validation_catches_each_kind_of_mistake() {
        let bad =
            |extra: &str| Library::parse(BEASTS, &[&mini(extra)]).expect_err("should be rejected");
        assert!(
            bad(r#"{"label":"two","pass":{"text":"no","goto":"nowhere"}}"#)
                .contains("does not exist")
        );
        assert!(bad(r#"{"label":"two","pass":{"text":"no"}}"#).contains("exactly one"));
        assert!(
            bad(r#"{"label":"two","check":{"skill":"stealth","dc":10},"pass":{"text":"no","end":"lose"}}"#)
                .contains("needs a fail")
        );
        assert!(bad(
            r#"{"label":"two","check":{"skill":"juggling","dc":10},"pass":{"text":"a","end":"win"},"fail":{"text":"b","end":"lose"}}"#
        )
        .contains("unknown skill"));
        assert!(
            bad(r#"{"label":"two","gate":["jester"],"pass":{"text":"a","end":"lose"}}"#)
                .contains("unknown class")
        );
        assert!(
            bad(r#"{"label":"two","pass":{"text":"{wat}","end":"lose"}}"#)
                .contains("unknown token")
        );
        assert!(
            bad(r#"{"label":"two","pass":{"text":"a","end":"lose","fight":{"monster":"dragonzilla","defeat":"d"}}}"#)
                .contains("unknown monster")
        );
        assert!(
            bad(r#"{"label":"two","pass":{"text":"a","end":"win"}}"#).contains("no way to lose")
        );
        let only_one = mini("").replace(",\n              \n", "\n");
        assert!(Library::parse(BEASTS, &[&only_one]).is_err());
    }

    #[test]
    fn every_shipped_quest_is_valid() {
        let lib = Library::builtin();
        assert!(lib.quests.len() >= 5);
        assert_eq!(lib.validate(), Vec::<String>::new());
        for q in &lib.quests {
            assert!((3..=5).contains(&q.scenes.len()), "{} scene count", q.id);
            assert!(q.twists.len() >= 2 && q.monsters.len() >= 2 || q.id == "tavern_brawl");
            assert!(
                q.scenes
                    .iter()
                    .any(|s| s.choices.iter().any(|c| !c.gate.is_empty())),
                "{} has no class-gated choice",
                q.id
            );
            assert!(
                q.scenes
                    .iter()
                    .flat_map(|s| &s.choices)
                    .any(|c| c.check.is_some()),
                "{} has no skill check",
                q.id
            );
        }
    }

    #[test]
    fn unreachable_and_looping_scenes_are_rejected() {
        let looping = r#"{"id":"loop","title":"L","blurb":"b","rev":1,"start":"a","monsters":["goblin"],
          "twists":[{"text":"x"},{"text":"y"}],
          "scenes":[
           {"id":"a","title":"A","text":"t","choices":[
             {"label":"on","pass":{"text":"x","goto":"b"}},
             {"label":"end","pass":{"text":"x","end":"lose"}}]},
           {"id":"b","title":"B","text":"t","choices":[
             {"label":"back","pass":{"text":"x","goto":"a"}},
             {"label":"win","pass":{"text":"x","end":"win"}}]}]}"#;
        let err = Library::parse(BEASTS, &[looping]).unwrap_err();
        assert!(err.contains("loop"), "{err}");
        let orphan = r#"{"id":"orph","title":"L","blurb":"b","rev":1,"start":"a","monsters":["goblin"],
          "twists":[{"text":"x"},{"text":"y"}],
          "scenes":[
           {"id":"a","title":"A","text":"t","choices":[
             {"label":"win","pass":{"text":"x","end":"win"}},
             {"label":"end","pass":{"text":"x","end":"lose"}}]},
           {"id":"b","title":"B","text":"t","choices":[
             {"label":"win","pass":{"text":"x","end":"win"}},
             {"label":"end","pass":{"text":"x","end":"lose"}}]}]}"#;
        assert!(Library::parse(BEASTS, &[orphan])
            .unwrap_err()
            .contains("never be reached"));
    }

    #[test]
    fn tokens_are_checked() {
        assert_eq!(bad_token("hello {npc} and {monster}", &TOKENS), None);
        assert!(bad_token("hello {nope}", &TOKENS).is_some());
        assert!(bad_token("oops {npc", &TOKENS).is_some());
        assert!(bad_token("oops }", &TOKENS).is_some());
        assert_eq!(bad_token("plain", &TOKENS), None);
    }

    #[test]
    fn extra_quests_load_from_a_folder_and_bad_ones_are_named() {
        let dir = std::env::temp_dir().join(format!("sending-quests-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let good = mini(r#"{"label":"two","pass":{"text":"no","end":"lose"}}"#)
            .replace("\"mini\"", "\"extra_one\"");
        std::fs::write(dir.join("a_good.json"), good).unwrap();
        std::fs::write(dir.join("b_broken.json"), "{ nope").unwrap();
        std::fs::write(dir.join("c_notes.txt"), "ignored").unwrap();
        let mut lib = Library::parse(BEASTS, &[]).unwrap();
        let notes = lib.add_folder(&dir);
        assert!(lib.quest("extra_one").is_some());
        assert_eq!(notes.len(), 1);
        assert!(notes[0].starts_with("b_broken.json"));
        let again = lib.add_folder(&dir);
        assert!(again.iter().any(|n| n.contains("already taken")));
        let _ = std::fs::remove_dir_all(dir);
        assert!(lib.add_folder(Path::new("/definitely/not/here")).is_empty());
    }
}
