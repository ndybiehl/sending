//! Character creation: name, ancestry, class, then roll 4d6-drop-lowest six
//! times and assign the results. The roll is written to disk *before* the
//! dice animation plays, so quitting mid-roll can't buy you a reroll.

use crate::hero::{
    clean_name, modifier, signed, valid_name_char, xp_for_level, Ancestry, Class, Dice, Hero,
    OsDice, ABILITIES, ABILITY_NAMES, MAX_NAME,
};
use crate::tui::*;
use anyhow::Result;
use crossterm::event::KeyCode;
use std::path::Path;
use std::time::{Duration, Instant};

const DIE_FACES: [char; 6] = ['⚀', '⚁', '⚂', '⚃', '⚄', '⚅'];

pub fn die_face(n: u8) -> char {
    DIE_FACES[(n.clamp(1, 6) - 1) as usize]
}

enum Step {
    Title,
    Name,
    Ancestry,
    Class,
    Seal,
    Rolling { start: Instant },
    Assign,
}

/// Run the wizard. `draft` resumes a character whose dice were already cast.
/// Returns `None` if the player walked away before finishing.
pub fn create(term: &mut Term, sheet: &Path, draft: Option<Hero>) -> Result<Option<Hero>> {
    let mut name = Field::new(MAX_NAME);
    let mut anc = 0usize;
    let mut cls = 1usize; // Bard: it is a voice spell, after all.
    let mut hero: Option<Hero> = None;
    let mut order = [0, 1, 2, 3, 4, 5];
    let mut cursor = 0usize;
    let mut note = String::new();
    let mut step = Step::Title;
    if let Some(d) = draft.filter(|d| d.rolls.len() == 6) {
        note = "Your dice were already cast. The bones remember.".into();
        order = d.suggested_order();
        hero = Some(d);
        step = Step::Assign;
    }
    let mut tick: u64 = 0;
    loop {
        tick += 1;
        let mut c = term.canvas();
        draw_backdrop(&mut c);
        match &step {
            Step::Title => draw_title(&mut c, tick),
            Step::Name => {
                let (x, y, w) = panel(&mut c, 60, 12, "I. WHO ARE YOU?");
                c.para(
                    x,
                    y,
                    w,
                    "Every Sending carries the caster's name. Speak yours, traveller.",
                    Style::fg(PARCHMENT),
                );
                c.text(x, y + 3, "Name: ", Style::fg(GOLD));
                name.draw(&mut c, x + 6, y + 3, w - 6, tick);
                c.text(x, y + 6, &note, Style::fg(BLOOD));
                c.buttons(
                    x,
                    y + 8,
                    w,
                    &[
                        ("Enter", "continue", KeyCode::Enter),
                        ("Esc", "back", KeyCode::Esc),
                    ],
                );
            }
            Step::Ancestry => draw_choice(
                &mut c,
                "II. YOUR ANCESTRY",
                &Ancestry::ALL.map(|a| (a.name().to_string(), a.blurb(), bonus_text(a))),
                anc,
            ),
            Step::Class => draw_choice(
                &mut c,
                "III. YOUR CALLING",
                &Class::ALL.map(|k| {
                    (
                        format!("{} {}", k.sigil(), k.name()),
                        k.blurb(),
                        format!("Hit die d{}", k.hit_die()),
                    )
                }),
                cls,
            ),
            Step::Seal => {
                let (x, y, w) = panel(&mut c, 62, 14, "IV. THE DICE");
                let who = format!(
                    "{}, {} {}",
                    clean_name(&name.value),
                    Ancestry::ALL[anc].name(),
                    Class::ALL[cls].name()
                );
                c.center_in(x, w, y, &who, Style::bold(GOLD));
                c.para(
                    x,
                    y + 2,
                    w,
                    "Roll four six-sided dice, drop the lowest, six times. \
                     As in the old games, you roll once and live with the result. \
                     There are no rerolls; your name, ancestry, and calling are \
                     sealed with the roll.",
                    Style::fg(PARCHMENT),
                );
                c.center_in(
                    x,
                    w,
                    y + 8,
                    "⚀ ⚁ ⚂ ⚃ ⚄ ⚅",
                    Style::bold(if tick % 8 < 4 { GOLD } else { EMBER }),
                );
                c.buttons(
                    x,
                    y + 10,
                    w,
                    &[
                        ("R", "roll the bones", KeyCode::Char('r')),
                        ("Esc", "back", KeyCode::Esc),
                    ],
                );
            }
            Step::Rolling { start } => {
                let h = hero.as_ref().expect("rolled");
                draw_rolling(&mut c, h, start.elapsed(), tick);
            }
            Step::Assign => {
                let h = hero.as_ref().expect("rolled");
                draw_assign(&mut c, h, &order, cursor, &note);
            }
        }
        term.present(c)?;

        let input = term.input(Duration::from_millis(60))?;
        if let Step::Rolling { start } = step {
            let done = start.elapsed() > rolling_time();
            if done && input.as_ref().and_then(pressed).is_some() {
                step = Step::Assign;
                order = [0, 1, 2, 3, 4, 5];
            }
            if matches!(input, Some(Input::Quit)) {
                return Ok(None);
            }
            continue;
        }
        let Some(input) = input else { continue };
        if input == Input::Quit {
            return Ok(None);
        }
        if input == Input::Resize {
            term.invalidate();
            continue;
        }
        let key = pressed(&input);
        match step {
            Step::Title => match key {
                Some(KeyCode::Esc) | Some(KeyCode::Char('q')) => return Ok(None),
                Some(_) => step = Step::Name,
                None => {}
            },
            Step::Name => {
                if key == Some(KeyCode::Esc) {
                    step = Step::Title;
                } else if name.feed(&input, valid_name_char) {
                    if clean_name(&name.value).is_empty() {
                        note = "Even a nameless wanderer needs a name.".into();
                    } else {
                        note.clear();
                        step = Step::Ancestry;
                    }
                }
            }
            Step::Ancestry => match key {
                Some(KeyCode::Up) | Some(KeyCode::Char('k')) => {
                    anc = (anc + Ancestry::ALL.len() - 1) % Ancestry::ALL.len()
                }
                Some(KeyCode::Down) | Some(KeyCode::Char('j')) => {
                    anc = (anc + 1) % Ancestry::ALL.len()
                }
                Some(KeyCode::Enter) => step = Step::Class,
                Some(KeyCode::Esc) => step = Step::Name,
                _ => {}
            },
            Step::Class => match key {
                Some(KeyCode::Up) | Some(KeyCode::Char('k')) => {
                    cls = (cls + Class::ALL.len() - 1) % Class::ALL.len()
                }
                Some(KeyCode::Down) | Some(KeyCode::Char('j')) => {
                    cls = (cls + 1) % Class::ALL.len()
                }
                Some(KeyCode::Enter) => step = Step::Seal,
                Some(KeyCode::Esc) => step = Step::Ancestry,
                _ => {}
            },
            Step::Seal => match key {
                Some(KeyCode::Enter) | Some(KeyCode::Char('r')) | Some(KeyCode::Char('R')) => {
                    let mut h = Hero::new(&name.value, Ancestry::ALL[anc], Class::ALL[cls])?;
                    h.roll_stats(&mut OsDice)?;
                    // Commit the roll before showing it: no peeking, no rerolls.
                    crate::config::write_private(sheet, &h.to_file_string())?;
                    hero = Some(h);
                    step = Step::Rolling {
                        start: Instant::now(),
                    };
                }
                Some(KeyCode::Esc) => step = Step::Class,
                _ => {}
            },
            Step::Rolling { .. } => {}
            Step::Assign => {
                let h = hero.as_mut().expect("rolled");
                match key {
                    Some(KeyCode::Up) | Some(KeyCode::Char('k')) => cursor = (cursor + 5) % 6,
                    Some(KeyCode::Down) | Some(KeyCode::Char('j')) => cursor = (cursor + 1) % 6,
                    Some(KeyCode::Left) | Some(KeyCode::Right) | Some(KeyCode::Char(' ')) => {
                        // Cycle this ability through the rolls, swapping with
                        // whichever ability held the roll it moves to.
                        let step = if key == Some(KeyCode::Left) { 5 } else { 1 };
                        let want = (order[cursor] + step) % 6;
                        let other = order.iter().position(|&r| r == want).unwrap();
                        order.swap(cursor, other);
                    }
                    Some(KeyCode::Char('s')) => {
                        order = h.suggested_order();
                        note = format!("Arranged as a {} would.", h.class.name());
                    }
                    Some(KeyCode::Enter) => {
                        h.assign(order)?;
                        crate::config::write_private(sheet, &h.to_file_string())?;
                        let done = h.clone();
                        show_sheet(term, &done, "Your adventure begins. Press any key.")?;
                        return Ok(Some(done));
                    }
                    _ => {}
                }
            }
        }
    }
}

fn rolling_time() -> Duration {
    Duration::from_millis(6 * 450 + 400)
}

fn bonus_text(a: Ancestry) -> String {
    let b = a.bonus();
    if b == [1; 6] {
        return "+1 to every ability".into();
    }
    b.iter()
        .enumerate()
        .filter(|(_, &v)| v > 0)
        .map(|(i, v)| format!("+{v} {}", ABILITIES[i]))
        .collect::<Vec<_>>()
        .join(", ")
}

/// Starfield-ish backdrop and a footer rune line.
pub fn draw_backdrop(c: &mut Canvas) {
    for y in 0..c.h {
        for x in (0..c.w).step_by(7) {
            let v = (x as u32 * 31 + y as u32 * 17) % 23;
            if v == 0 {
                c.text(x, y, "·", Style::fg(Color::AnsiValue(237)));
            } else if v == 7 {
                c.text(x + 3, y, "˙", Style::fg(Color::AnsiValue(239)));
            }
        }
    }
}

use crossterm::style::Color;

/// A centred panel; returns the inner (x, y, width).
pub fn panel(c: &mut Canvas, w: u16, h: u16, title: &str) -> (u16, u16, u16) {
    let w = w.min(c.w.saturating_sub(2)).max(20);
    let h = h.min(c.h).max(5);
    let x = c.w.saturating_sub(w) / 2;
    let y = c.h.saturating_sub(h) / 2;
    for row in y..y + h {
        c.text(x, row, &" ".repeat(w as usize), Style::fg(INK));
    }
    c.frame(x, y, w, h, title, Style::fg(GOLD));
    (x + 3, y + 2, w.saturating_sub(6))
}

fn draw_title(c: &mut Canvas, tick: u64) {
    let art = [
        r"  ___  ___  _  _  ___  ___  _  _   ___ ",
        r" / __|| __|| \| ||   \|_ _|| \| | / __|",
        r" \__ \| _| | .` || |) || | | .` || (_ |",
        r" |___/|___||_|\_||___/|___||_|\_| \___|",
    ];
    let top = c.h.saturating_sub(16) / 2;
    for (i, l) in art.iter().enumerate() {
        c.center(top + i as u16, l, Style::bold(GOLD));
    }
    c.center(
        top + 5,
        "~ a spell of private words between friends ~",
        Style::fg(PARCHMENT),
    );
    c.center(
        top + 7,
        "Before you may cast, you must become someone.",
        Style::fg(INK),
    );
    c.center(
        top + 8,
        "Choose your ancestry and calling, then roll for your fate.",
        Style::fg(INK),
    );
    let glow = if tick % 12 < 6 { GOLD } else { EMBER };
    c.center(
        top + 11,
        "[ press any key or click to begin ]",
        Style::bold(glow),
    );
    c.buttons_centered(top + 13, &[("Esc", "leave", KeyCode::Esc)]);
}

fn draw_choice(c: &mut Canvas, title: &str, items: &[(String, &str, String)], sel: usize) {
    let h = (items.len() as u16 + 9).min(c.h);
    let (x, y, w) = panel(c, 74, h, title);
    let list_w = 18u16;
    for (i, (label, _, _)) in items.iter().enumerate() {
        let selected = i == sel;
        let style = if selected {
            Style::bold(GOLD)
        } else {
            Style::fg(INK)
        };
        c.text(x, y + i as u16, if selected { "▶ " } else { "  " }, style);
        c.text(x + 2, y + i as u16, label, style);
    }
    let dx = x + list_w + 2;
    let dw = w.saturating_sub(list_w + 2);
    let (label, blurb, extra) = &items[sel];
    c.text(dx, y, label, Style::bold(PARCHMENT));
    let used = c.para(dx, y + 2, dw, blurb, Style::fg(INK));
    c.text(dx, y + 3 + used, extra, Style::fg(EMERALD));
    c.buttons(
        x,
        y + items.len() as u16 + 1,
        60,
        &[
            ("↑", "", KeyCode::Up),
            ("↓", "choose", KeyCode::Down),
            ("Enter", "confirm", KeyCode::Enter),
            ("Esc", "back", KeyCode::Esc),
        ],
    );
}

fn draw_rolling(c: &mut Canvas, h: &Hero, elapsed: Duration, tick: u64) {
    let (x, y, w) = panel(c, 56, 16, "ROLLING 4d6, DROP THE LOWEST");
    let per = 450u128;
    let ms = elapsed.as_millis();
    let mut shown = 0;
    for (i, r) in h.rolls.iter().enumerate() {
        let row = y + 1 + i as u16;
        let t0 = per * i as u128;
        if ms < t0 {
            break;
        }
        shown = i + 1;
        c.text(x, row, &format!("Roll {}  ", i + 1), Style::fg(DIM));
        let settled = ms >= t0 + per;
        for (d, &v) in r.dice.iter().enumerate() {
            let dx = x + 9 + d as u16 * 3;
            if settled {
                let dropped = d == r.dropped();
                c.text(
                    dx,
                    row,
                    &die_face(v).to_string(),
                    if dropped {
                        Style::fg(Color::AnsiValue(238))
                    } else {
                        Style::bold(PARCHMENT)
                    },
                );
            } else {
                // Tumbling: a deterministic shuffle of faces.
                let f = ((tick as usize + d * 3 + i * 5) % 6) as u8 + 1;
                c.text(dx, row, &die_face(f).to_string(), Style::fg(EMBER));
            }
        }
        if settled {
            let t = r.total();
            let style = match t {
                16..=18 => Style::bold(GOLD),
                3..=7 => Style::fg(BLOOD),
                _ => Style::bold(INK),
            };
            c.text(x + 23, row, &format!("→ {t:>2}"), style);
            let quip = match t {
                18 => "legendary!",
                16 | 17 => "heroic",
                3..=6 => "ouch",
                _ => "",
            };
            c.text(x + 30, row, quip, Style::fg(DIM));
        }
    }
    let _ = shown;
    if elapsed > rolling_time() {
        let totals: Vec<String> = h.rolls.iter().map(|r| r.total().to_string()).collect();
        c.center_in(
            x,
            w,
            y + 9,
            &format!("Your fate: {}", totals.join("  ")),
            Style::bold(GOLD),
        );
        c.center_in(
            x,
            w,
            y + 11,
            "The roll is sealed. Press any key to assign your scores.",
            Style::fg(PARCHMENT),
        );
    }
}

fn draw_assign(c: &mut Canvas, h: &Hero, order: &[usize; 6], cursor: usize, note: &str) {
    let (x, y, w) = panel(c, 70, 19, "V. ASSIGN YOUR SCORES");
    c.text(
        x,
        y,
        &format!("{} the {} {}", h.name, h.ancestry.name(), h.class.name()),
        Style::bold(GOLD),
    );
    let bonus = h.ancestry.bonus();
    let prio = h.class.priority();
    c.text(
        x,
        y + 2,
        "Ability         Roll  Bonus  Score  Mod",
        Style::fg(DIM),
    );
    for i in 0..6 {
        let row = y + 3 + i as u16;
        let sel = i == cursor;
        let roll = h.rolls[order[i]];
        let base = roll.total();
        let score = (base + bonus[i]).min(20);
        let style = if sel {
            Style::bold(GOLD)
        } else {
            Style::fg(INK)
        };
        c.text(x, row, if sel { "▶" } else { " " }, style);
        c.text(x + 2, row, ABILITY_NAMES[i], style);
        c.text(x + 16, row, &format!("{base:>3}"), style);
        c.text(
            x + 23,
            row,
            &if bonus[i] > 0 {
                format!("+{}", bonus[i])
            } else {
                "  ".into()
            },
            Style::fg(EMERALD),
        );
        c.text(x + 29, row, &format!("{score:>3}"), Style::bold(PARCHMENT));
        c.text(x + 35, row, &signed(modifier(score)), Style::fg(SKY));
        let dice: String = roll.dice.iter().flat_map(|&d| [die_face(d), ' ']).collect();
        c.text(x + 41, row, &dice, Style::fg(DIM));
        if prio[0] == i {
            c.text(x + 51, row, "★ key ability", Style::fg(EMBER));
        }
    }
    c.para(x, y + 10, w, note, Style::fg(EMERALD));
    c.text(
        x,
        y + 12,
        "↑/↓ ability   ←/→ swap in another roll   s: suggest for my class",
        Style::fg(DIM),
    );
    c.buttons(
        x,
        y + 13,
        70,
        &[
            ("↑", "", KeyCode::Up),
            ("↓", "ability", KeyCode::Down),
            ("←", "", KeyCode::Left),
            ("→", "swap", KeyCode::Right),
            ("s", "suggest", KeyCode::Char('s')),
            ("Enter", "these are my scores", KeyCode::Enter),
        ],
    );
}

/// The full character sheet, until a key is pressed.
pub fn show_sheet(term: &mut Term, h: &Hero, footer: &str) -> Result<()> {
    loop {
        let mut c = term.canvas();
        draw_backdrop(&mut c);
        draw_sheet(&mut c, h, footer);
        term.present(c)?;
        match term.input(Duration::from_millis(200))? {
            Some(Input::Resize) => term.invalidate(),
            Some(Input::Quit) => return Ok(()),
            Some(i) if pressed(&i).is_some() => return Ok(()),
            _ => {}
        }
    }
}

pub fn draw_sheet(c: &mut Canvas, h: &Hero, footer: &str) {
    let (x, y, w) = panel(c, 66, 21, "CHARACTER SHEET");
    let lvl = h.level();
    let color = TIER_COLORS[crate::hero::tier(lvl)];
    c.text(x, y, &h.name, Style::bold(color));
    c.text(
        x,
        y + 1,
        &format!(
            "{} {} · level {lvl} · {}",
            h.ancestry.name(),
            h.class.name(),
            h.title()
        ),
        Style::fg(PARCHMENT),
    );
    for (i, line) in h.class.portrait().iter().enumerate() {
        c.text(
            x + w.saturating_sub(10),
            y + i as u16,
            line,
            Style::fg(color),
        );
    }
    let s = h.scores();
    for i in 0..6 {
        let col = x + (i as u16 % 3) * 15;
        let row = y + 3 + (i as u16 / 3) * 3;
        c.text(col, row, ABILITIES[i], Style::fg(DIM));
        c.text(col + 4, row, &format!("{:>2}", s[i]), Style::bold(INK));
        c.text(
            col + 7,
            row,
            &format!("({})", signed(modifier(s[i]))),
            Style::fg(SKY),
        );
    }
    c.text(x, y + 10, &format!("HP {}", h.hp()), Style::bold(BLOOD));
    c.text(x + 10, y + 10, &format!("AC {}", h.ac()), Style::bold(SKY));
    c.text(
        x + 20,
        y + 10,
        &format!("Hit die d{}", h.class.hit_die()),
        Style::fg(DIM),
    );
    let (lo, hi) = (xp_for_level(lvl), xp_for_level(lvl + 1));
    c.text(x, y + 12, "XP", Style::fg(DIM));
    if lvl >= crate::hero::MAX_LEVEL {
        c.text(
            x + 4,
            y + 12,
            &format!("{} · max level", h.xp),
            Style::fg(GOLD),
        );
    } else {
        let frac = (h.xp - lo) as f32 / (hi - lo) as f32;
        c.bar(x + 4, y + 12, 30, frac, Style::fg(color));
        c.text(
            x + 36,
            y + 12,
            &format!("{} / {}", h.xp, hi),
            Style::fg(INK),
        );
    }
    c.text(
        x,
        y + 14,
        &format!(
            "Sendings cast: {}   Natural 20s: {}",
            h.casts, h.natural_20s
        ),
        Style::fg(INK),
    );
    let rolls: String = h
        .rolls
        .iter()
        .map(|r| r.total().to_string())
        .collect::<Vec<_>>()
        .join(" ");
    c.text(
        x,
        y + 15,
        &format!("Rolled once, for keeps: {rolls}"),
        Style::fg(DIM),
    );
    c.text(x, y + 17, footer, Style::fg(GOLD));
}

/// Roll a d20 with a short tumble on screen; returns the result.
pub fn roll_d20(d: &mut dyn Dice) -> u32 {
    d.roll(20)
}
