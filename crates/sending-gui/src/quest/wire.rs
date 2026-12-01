//! The words a table says to itself. Every quest message rides in an
//! ordinary call text that starts with [`PREFIX`], so it crosses the same
//! encrypted channel as chat and dice, group calls included, and older
//! builds simply never see it as anything but a stray line.
//!
//! Layout: `~Q1 <kind> <fields...> [payload]`. Fields are plain numbers
//! separated by spaces; only the last one (the payload) may hold anything
//! else. A snapshot is cut into chunks that each fit in one packet.

use super::engine::{Action, Run};
use super::kit::Profile;
use serde::{Deserialize, Serialize};

pub const PREFIX: &str = "~Q1 ";
/// The most payload bytes in one message. A call text holds 1000.
pub const CHUNK: usize = 760;
/// A snapshot is never cut into more pieces than this.
pub const MAX_CHUNKS: usize = 10;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Msg {
    /// One piece of a snapshot: game, revision, index, count, text.
    Snap {
        game: u32,
        rev: u32,
        i: u8,
        n: u8,
        text: String,
    },
    /// A guest asks for a seat.
    Join { game: u32, id: u32, hello: Hello },
    /// A player's action, numbered so a retry is harmless.
    Act {
        game: u32,
        id: u32,
        seq: u16,
        action: Action,
    },
    /// "Still here, and this is the newest state I have."
    Beat { game: u32, id: u32, rev: u32 },
    /// A guest is leaving.
    Bye { game: u32, id: u32 },
    /// The host could not do what was asked.
    No {
        game: u32,
        id: u32,
        seq: u16,
        why: u8,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Hello {
    #[serde(rename = "p")]
    pub profile: Profile,
    #[serde(rename = "g")]
    pub gear: u8,
}

pub fn is_quest_text(text: &str) -> bool {
    text.starts_with(PREFIX)
}

impl Msg {
    pub fn encode(&self) -> String {
        match self {
            Msg::Snap {
                game,
                rev,
                i,
                n,
                text,
            } => format!("{PREFIX}S {game} {rev} {i} {n} {text}"),
            Msg::Join { game, id, hello } => format!(
                "{PREFIX}J {game} {id} {}",
                serde_json::to_string(hello).unwrap_or_default()
            ),
            Msg::Act {
                game,
                id,
                seq,
                action,
            } => format!(
                "{PREFIX}A {game} {id} {seq} {}",
                serde_json::to_string(action).unwrap_or_default()
            ),
            Msg::Beat { game, id, rev } => format!("{PREFIX}H {game} {id} {rev}"),
            Msg::Bye { game, id } => format!("{PREFIX}X {game} {id}"),
            Msg::No { game, id, seq, why } => format!("{PREFIX}R {game} {id} {seq} {why}"),
        }
    }

    pub fn parse(text: &str) -> Option<Msg> {
        let body = text.strip_prefix(PREFIX)?;
        let (kind, rest) = body.split_once(' ')?;
        let mut parts = rest.splitn(
            match kind {
                "S" => 4,
                "J" => 3,
                "A" => 4,
                _ => 4,
            },
            ' ',
        );
        let mut num = || -> Option<u64> { parts.next()?.parse().ok() };
        match kind {
            "S" => {
                let game = u32::try_from(num()?).ok()?;
                let rev = u32::try_from(num()?).ok()?;
                let i = u8::try_from(num()?).ok()?;
                let tail = parts.next()?;
                let (n, text) = tail.split_once(' ').unwrap_or((tail, ""));
                let n: u8 = n.parse().ok()?;
                if n == 0 || usize::from(n) > MAX_CHUNKS || i >= n || text.len() > CHUNK + 16 {
                    return None;
                }
                Some(Msg::Snap {
                    game,
                    rev,
                    i,
                    n,
                    text: text.to_string(),
                })
            }
            "J" => {
                let game = u32::try_from(num()?).ok()?;
                let id = u32::try_from(num()?).ok()?;
                let hello: Hello = serde_json::from_str(parts.next()?).ok()?;
                Some(Msg::Join {
                    game,
                    id,
                    hello: Hello {
                        profile: hello.profile.sanitized(),
                        gear: hello.gear.min(2),
                    },
                })
            }
            "A" => {
                let game = u32::try_from(num()?).ok()?;
                let id = u32::try_from(num()?).ok()?;
                let seq = u16::try_from(num()?).ok()?;
                let action: Action = serde_json::from_str(parts.next()?).ok()?;
                Some(Msg::Act {
                    game,
                    id,
                    seq,
                    action,
                })
            }
            "H" => {
                let game = u32::try_from(num()?).ok()?;
                let id = u32::try_from(num()?).ok()?;
                let rev = u32::try_from(num()?).ok()?;
                Some(Msg::Beat { game, id, rev })
            }
            "X" => {
                let game = u32::try_from(num()?).ok()?;
                let id = u32::try_from(num()?).ok()?;
                Some(Msg::Bye { game, id })
            }
            "R" => {
                let game = u32::try_from(num()?).ok()?;
                let id = u32::try_from(num()?).ok()?;
                let seq = u16::try_from(num()?).ok()?;
                let why = u8::try_from(num()?).ok()?;
                Some(Msg::No { game, id, seq, why })
            }
            _ => None,
        }
    }
}

/// Cut a snapshot into messages that each fit one packet. `None` when it
/// would need too many (which a real table never produces).
pub fn chunks(run: &Run) -> Option<Vec<Msg>> {
    let json = serde_json::to_string(run).ok()?;
    let mut parts: Vec<&str> = Vec::new();
    let mut start = 0;
    while start < json.len() {
        let mut end = (start + CHUNK).min(json.len());
        while !json.is_char_boundary(end) {
            end -= 1;
        }
        parts.push(&json[start..end]);
        start = end;
    }
    if parts.is_empty() || parts.len() > MAX_CHUNKS {
        return None;
    }
    let n = parts.len() as u8;
    Some(
        parts
            .into_iter()
            .enumerate()
            .map(|(i, text)| Msg::Snap {
                game: run.game,
                rev: run.rev,
                i: i as u8,
                n,
                text: text.to_string(),
            })
            .collect(),
    )
}

/// Collects the pieces of one snapshot as they arrive, in any order.
#[derive(Debug, Default)]
pub struct Assembly {
    game: u32,
    rev: u32,
    parts: Vec<Option<String>>,
}

impl Assembly {
    /// Feed a piece. Returns the whole text when the last one lands.
    pub fn add(&mut self, game: u32, rev: u32, i: u8, n: u8, text: String) -> Option<String> {
        if self.game != game || self.rev != rev || self.parts.len() != usize::from(n) {
            self.game = game;
            self.rev = rev;
            self.parts = vec![None; usize::from(n)];
        }
        *self.parts.get_mut(usize::from(i))? = Some(text);
        if self.parts.iter().all(Option::is_some) {
            let whole: String = self.parts.iter().flatten().map(String::as_str).collect();
            self.parts.clear();
            self.rev = u32::MAX;
            return Some(whole);
        }
        None
    }
}

pub fn parse_run(text: &str) -> Option<Run> {
    serde_json::from_str(text).ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::quest::data::Library;
    use crate::quest::engine::Seat;
    use sending::hero::{Ancestry, Class};

    fn big_run(n: usize) -> Run {
        let lib = Library::builtin();
        let q = lib.quest("dragon_egg").unwrap();
        let seat = |i: usize| {
            Seat::new(
                4_000_000_000 + i as u32,
                Profile::new(
                    "Sixteen Chars Nm",
                    Some(Class::ALL[i % Class::ALL.len()]),
                    Some(Ancestry::ALL[i % Ancestry::ALL.len()]),
                    20,
                ),
                2,
            )
        };
        let mut run = Run::new(u32::MAX, q, u64::MAX, seat(0));
        for i in 1..n {
            run.join(seat(i)).unwrap();
        }
        for k in 0..crate::quest::engine::BEAT_WINDOW {
            run.recent.push(crate::quest::engine::Beat::Check {
                w: 5,
                k: 11,
                d: 20,
                m: -12,
                dc: 30,
                ok: k % 2 == 0,
                f: 127,
            });
        }
        run
    }

    #[test]
    fn every_message_round_trips_and_fits_a_packet() {
        let hello = Hello {
            profile: Profile::new("Thalia", Some(Class::Druid), Some(Ancestry::Elf), 3),
            gear: 1,
        };
        let msgs = [
            Msg::Join {
                game: 7,
                id: u32::MAX,
                hello,
            },
            Msg::Act {
                game: 7,
                id: 9,
                seq: u16::MAX,
                action: Action::Do(4, 2),
            },
            Msg::Act {
                game: 7,
                id: 9,
                seq: 1,
                action: Action::Roll(true),
            },
            Msg::Beat {
                game: 7,
                id: 9,
                rev: 33,
            },
            Msg::Bye { game: 7, id: 9 },
            Msg::No {
                game: 7,
                id: 9,
                seq: 2,
                why: 3,
            },
            Msg::Snap {
                game: 7,
                rev: 8,
                i: 1,
                n: 3,
                text: "{\"a\": [1, 2]} with spaces".into(),
            },
        ];
        for m in msgs {
            let text = m.encode();
            assert!(is_quest_text(&text));
            assert!(text.len() < 1000, "{text}");
            assert_eq!(Msg::parse(&text), Some(m));
        }
    }

    #[test]
    fn a_full_table_snapshot_is_cut_to_fit_and_put_back_together_in_any_order() {
        let run = big_run(6);
        let msgs = chunks(&run).expect("fits");
        assert!(msgs.len() >= 2 && msgs.len() <= MAX_CHUNKS);
        let mut asm = Assembly::default();
        let mut done = None;
        for m in msgs.iter().rev() {
            let text = m.encode();
            assert!(text.len() <= 1000, "{} bytes", text.len());
            let Some(Msg::Snap {
                game,
                rev,
                i,
                n,
                text,
            }) = Msg::parse(&text)
            else {
                panic!("not a snapshot")
            };
            done = asm.add(game, rev, i, n, text);
        }
        let back = parse_run(&done.expect("whole")).unwrap();
        assert_eq!(back, run);
    }

    #[test]
    fn a_name_with_accents_never_splits_inside_a_letter() {
        let mut run = big_run(2);
        run.seats[1].profile.name = "Zoë Çağlar Ñandú".into();
        let msgs = chunks(&run).unwrap();
        let mut asm = Assembly::default();
        let mut whole = None;
        for m in msgs {
            if let Msg::Snap {
                game,
                rev,
                i,
                n,
                text,
            } = m
            {
                assert!(text.len() <= CHUNK);
                whole = asm.add(game, rev, i, n, text).or(whole);
            }
        }
        assert_eq!(parse_run(&whole.unwrap()).unwrap(), run);
    }

    #[test]
    fn a_lost_piece_means_no_snapshot_and_a_newer_one_starts_fresh() {
        let run = big_run(5);
        let msgs = chunks(&run).unwrap();
        let mut asm = Assembly::default();
        for (k, m) in msgs.iter().enumerate() {
            if k == 1 {
                continue;
            }
            if let Msg::Snap {
                game,
                rev,
                i,
                n,
                text,
            } = m.clone()
            {
                assert_eq!(asm.add(game, rev, i, n, text), None);
            }
        }
        let mut newer = run.clone();
        newer.rev += 1;
        let mut done = None;
        for m in chunks(&newer).unwrap() {
            if let Msg::Snap {
                game,
                rev,
                i,
                n,
                text,
            } = m
            {
                done = asm.add(game, rev, i, n, text).or(done);
            }
        }
        assert_eq!(parse_run(&done.unwrap()).unwrap().rev, newer.rev);
    }

    #[test]
    fn junk_is_not_a_message() {
        for bad in [
            "hello",
            "~Q1 ",
            "~Q1 Z 1 2 3",
            "~Q1 S 1 2 3",
            "~Q1 S 1 2 9 3 x",
            "~Q1 S 1 2 0 0 x",
            "~Q1 S 1 2 0 99 x",
            "~Q1 J 1 2 {nope",
            "~Q1 A 1 2 99999999 {}",
            "~Q1 A 1 2 3 \"zzz\"",
            "~Q1 H 1 two 3",
            "~Q1 H -1 2 3",
            "~Q1 R 1 2 3 999",
        ] {
            assert_eq!(Msg::parse(bad), None, "{bad}");
        }
        assert!(!is_quest_text("a normal chat line"));
        assert!(is_quest_text("~Q1 H 1 2 3"));
    }

    #[test]
    fn a_wild_profile_in_a_join_is_cleaned() {
        let wild = r#"~Q1 J 5 6 {"p":{"n":"Ev|il\u0007 Name Way Too Long Indeed","c":99,"r":99,"l":250},"g":9}"#;
        let Some(Msg::Join { hello, .. }) = Msg::parse(wild) else {
            panic!("should parse")
        };
        assert_eq!(hello.gear, 2);
        assert_eq!(hello.profile.level, 20);
        assert_eq!(hello.profile.class(), None);
        assert!(hello.profile.name.chars().count() <= 16);
    }
}
