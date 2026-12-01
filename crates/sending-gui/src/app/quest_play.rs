//! The screens of a quest under way: gathering, a scene with choices, a
//! skill check, a fight, and the epilogue.

use super::quest::{Cx, Do, QuestUi, Stage};
use super::quest_ui::{self, CardText, Page};
use crate::look::{self, Icon, Tone};
use crate::quest::data::End;
use crate::quest::dm::{self as dm, Dm, ScriptedDm, View};
use crate::quest::engine::{scale, Action, FightState, Move, Phase, Run};
use crate::quest::kit::{Fx, NO_CHOICE};
use crate::quest::table::Role;
use crate::theme::{self, Palette};
use egui::{Align2, Color32, Id, Pos2, Rect, Ui, Vec2};

/// Each screen gets its own scroll position.
pub(super) fn scroll_key(run: Option<&Run>, stage: &Stage, role: Role) -> u32 {
    match run {
        Some(r) if role != Role::Idle => {
            let part = match &r.phase {
                Phase::Gather => 1,
                Phase::Scene { scene, .. } => 100 + u32::from(*scene),
                Phase::Check { .. } => 2,
                Phase::Fight(_) => 3,
                Phase::Epilogue { .. } => 4,
            };
            part + u32::from(r.steps) * 1000
        }
        _ => match stage {
            Stage::Menu => 10,
            Stage::Gear(_) => 11,
        },
    }
}

pub(super) fn notice(ui: &mut Ui, page: &mut Page, text: &str, pal: &Palette) -> Option<Do> {
    let inner = page.w - 28.0;
    let h = look::measure_wrapped(&page.painter, text, theme::ui_font(13.5), inner).y + 52.0;
    let rect = page.row(h);
    page.gap(10.0);
    quest_ui::card(&page.painter, rect, pal, false, 0.0, false);
    look::para(
        &page.painter,
        Pos2::new(rect.left() + 14.0, rect.top() + 12.0),
        inner,
        text,
        theme::ui_font(13.5),
        pal.text,
    );
    let b = Rect::from_min_size(
        Pos2::new(rect.right() - 106.0, rect.bottom() - 36.0),
        Vec2::new(96.0, 28.0),
    );
    look::button_at(
        ui,
        pal,
        b,
        Id::new("quest-notice"),
        "Dismiss",
        None,
        Tone::Ghost,
    )
    .clicked()
    .then_some(Do::ClearNotice)
}

pub(super) fn taking_a_seat(
    ui: &mut Ui,
    page: &mut Page,
    joining: bool,
    pal: &Palette,
) -> Option<Do> {
    page.kicker("Quest", pal);
    page.title("Taking a seat", 22.0, pal);
    page.text(
        if joining {
            "Waiting for the party leader to let you in."
        } else {
            "Looking for the quest."
        },
        theme::ui_font(14.0),
        pal.muted,
    );
    page.gap(14.0);
    quest_ui::wide(
        ui,
        pal,
        page,
        "cancel",
        "Never mind",
        Some(Icon::Back),
        Tone::Secondary,
        40.0,
    )
    .then_some(Do::Leave)
}

pub(super) fn play(ui: &mut Ui, page: &mut Page, cx: &Cx, qui: &mut QuestUi) -> Option<Do> {
    let Some(me) = cx.me else {
        page.kicker("Quest", cx.pal);
        page.title("You are not in this party", 20.0, cx.pal);
        return quest_ui::wide(
            ui,
            cx.pal,
            page,
            "out",
            "Back to the list",
            None,
            Tone::Secondary,
            40.0,
        )
        .then_some(Do::Leave);
    };
    let mut out = match &cx.run.phase {
        Phase::Gather => lobby(ui, page, cx),
        Phase::Scene { scene, votes } => scene_screen(ui, page, cx, me, *scene, votes),
        Phase::Check {
            scene,
            choice,
            roller,
        } => check_screen(ui, page, cx, qui, me, *scene, *choice, *roller),
        Phase::Fight(f) => fight_screen(ui, page, cx, qui, me, f),
        Phase::Epilogue { e, s, c, p, d } => epilogue(ui, page, cx, qui, me, (*e, *s, *c, *p, *d)),
    };
    if !matches!(cx.run.phase, Phase::Epilogue { .. }) {
        page.gap(6.0);
        let label = if cx.leader {
            if qui.sure.is_some_and(|t| cx.now - t < 4.0) {
                "Tap again to call it off for everyone"
            } else {
                "Call off the quest"
            }
        } else if qui.sure.is_some_and(|t| cx.now - t < 4.0) {
            "Tap again to leave the party"
        } else {
            "Leave the party"
        };
        if quest_ui::wide(
            ui,
            cx.pal,
            page,
            "leave",
            label,
            Some(Icon::Leave),
            Tone::Ghost,
            36.0,
        ) {
            if qui.sure.is_some_and(|t| cx.now - t < 4.0) {
                out = Some(Do::Leave);
            } else {
                qui.sure = Some(cx.now);
            }
        }
    }
    out
}

fn lobby(ui: &mut Ui, page: &mut Page, cx: &Cx) -> Option<Do> {
    let pal = cx.pal;
    let quest = cx.lib.quest(&cx.run.quest)?;
    page.kicker("Gathering the party", pal);
    page.title(&quest.title, 24.0, pal);
    page.text(
        &dm::fill(&quest.blurb, &View::new(cx.lib, cx.run)),
        theme::ui_font(14.0),
        pal.muted,
    );
    page.gap(14.0);
    for (i, seat) in cx.run.seats.iter().enumerate() {
        if seat.gone() {
            continue;
        }
        let rect = page.row(58.0);
        page.gap(6.0);
        let tag = if i == 0 {
            Some(("Leader", pal.gold))
        } else if Some(i) == cx.me {
            Some(("You", pal.ok))
        } else {
            None
        };
        quest_ui::party_row(&page.painter, rect, seat, pal, tag);
        let gear = seat.sheet().gear;
        page.text(
            &format!("Carrying: {}", gear.name),
            theme::ui_font(12.5),
            pal.faint,
        );
        page.gap(6.0);
    }
    page.gap(6.0);
    if cx.leader {
        let mut out = None;
        if quest_ui::wide(
            ui,
            pal,
            page,
            "begin",
            "Begin the quest",
            Some(Icon::Spark),
            Tone::Primary,
            48.0,
        ) {
            out = Some(Do::Act(Action::Begin));
        }
        page.text(
            "Friends on the call see an invite in this tab. Begin whenever the party is ready; \
             you can also go alone.",
            theme::ui_font(12.5),
            pal.faint,
        );
        out
    } else {
        page.text(
            &format!("Waiting for {} to begin.", seat_name(cx.run, 0)),
            theme::ui_font(14.0),
            pal.muted,
        );
        None
    }
}

fn seat_name(run: &Run, seat: usize) -> String {
    run.seats
        .get(seat)
        .map_or_else(|| "someone".to_string(), |s| s.profile.name.clone())
}

fn voters(run: &Run, votes: &[u8], choice: usize, me: usize) -> Option<(String, Color32, bool)> {
    let names: Vec<(usize, &str)> = votes
        .iter()
        .enumerate()
        .filter(|(i, v)| usize::from(**v) == choice && run.seats.get(*i).is_some_and(|s| !s.gone()))
        .map(|(i, _)| (i, run.seats[i].profile.name.as_str()))
        .collect();
    if names.is_empty() {
        return None;
    }
    let mine = names.iter().any(|(i, _)| *i == me);
    let mut label = names
        .iter()
        .take(2)
        .map(|(_, n)| *n)
        .collect::<Vec<_>>()
        .join(", ");
    if names.len() > 2 {
        label.push_str(&format!(" +{}", names.len() - 2));
    }
    Some((label, Color32::TRANSPARENT, mine))
}

fn scene_screen(
    ui: &mut Ui,
    page: &mut Page,
    cx: &Cx,
    me: usize,
    scene: u8,
    votes: &[u8],
) -> Option<Do> {
    let pal = cx.pal;
    let quest = cx.lib.quest(&cx.run.quest)?;
    let sc = quest.scenes.get(usize::from(scene))?;
    let view = View::new(cx.lib, cx.run);
    let dm = ScriptedDm;
    quest_ui::journal(page, cx.lines, 3, pal);
    page.kicker(&format!("Scene {}", cx.run.steps.saturating_add(1)), pal);
    let (title, text) = dm.scene(&view, usize::from(scene));
    page.title(&title, 24.0, pal);
    page.text(&text, theme::ui_font(15.0), pal.text);
    page.gap(14.0);
    let present = cx.run.present();
    page.text(
        if present > 1 {
            "Tap to vote. The most votes wins, and the leader can decide early."
        } else {
            "What do you do?"
        },
        theme::ui_font(12.5),
        pal.faint,
    );
    page.gap(8.0);
    let mine = votes.get(me).copied().unwrap_or(NO_CHOICE);
    let mut out = None;
    for (i, ch) in sc.choices.iter().enumerate() {
        let open = cx.run.gate_open(ch);
        let label = dm.choice(&view, usize::from(scene), i);
        let mut tags: Vec<(String, Color32)> = Vec::new();
        if let Some(c) = &ch.check {
            tags.push((
                format!(
                    "{} check, DC {}",
                    c.skill().name(),
                    cx.run.check_dc(quest, ch)
                ),
                pal.gold,
            ));
        }
        if !ch.gate.is_empty() {
            let names: Vec<&str> = ch.gate_classes().iter().map(|c| c.name()).collect();
            let who = names.join(" or ");
            tags.push(if open {
                (who, pal.ember_hi)
            } else {
                (format!("Needs a {who}"), pal.danger)
            });
        }
        if let Some((names, _, me_in)) = voters(cx.run, votes, i, me) {
            tags.push((
                format!("Picked by {names}"),
                if me_in { pal.ok } else { pal.muted },
            ));
        }
        let card = CardText {
            title: &label,
            body: "",
            tags: &tags,
        };
        if quest_ui::text_card(
            ui,
            pal,
            page,
            Id::new(("quest-choice", scene, i)),
            &card,
            usize::from(mine) == i,
            open,
        ) {
            out = Some(Do::Act(Action::Vote(i as u8)));
        }
    }
    if cx.leader && present > 1 && votes.iter().any(|v| *v != NO_CHOICE) {
        page.gap(2.0);
        if quest_ui::wide(
            ui,
            pal,
            page,
            "lock",
            "Decide now",
            Some(Icon::Check),
            Tone::Secondary,
            40.0,
        ) {
            out = Some(Do::Act(Action::Lock));
        }
    }
    out
}

#[allow(clippy::too_many_arguments)]
fn check_screen(
    ui: &mut Ui,
    page: &mut Page,
    cx: &Cx,
    qui: &mut QuestUi,
    me: usize,
    scene: u8,
    choice: u8,
    roller: u8,
) -> Option<Do> {
    let pal = cx.pal;
    let quest = cx.lib.quest(&cx.run.quest)?;
    let ch = quest
        .scenes
        .get(usize::from(scene))?
        .choices
        .get(usize::from(choice))?;
    let check = ch.check.as_ref()?;
    let view = View::new(cx.lib, cx.run);
    let dm = ScriptedDm;
    let seat = cx.run.seats.get(usize::from(roller))?;
    let sheet = seat.sheet();
    let skill = check.skill();
    let dc = cx.run.check_dc(quest, ch);
    let bonus = sheet.skill_mod(skill);
    quest_ui::journal(page, cx.lines, 2, pal);
    page.kicker("Skill check", pal);
    page.title(
        &dm.choice(&view, usize::from(scene), usize::from(choice)),
        20.0,
        pal,
    );
    let rect = page.row(64.0);
    page.gap(10.0);
    quest_ui::party_row(
        &page.painter,
        rect,
        seat,
        pal,
        Some((
            if usize::from(roller) == me {
                "You roll"
            } else {
                "Rolls"
            },
            pal.gold,
        )),
    );
    page.text(
        &format!(
            "{}: d20 {:+} against DC {}. You need a {} or better.",
            skill.name(),
            bonus,
            dc,
            (dc - bonus).clamp(2, 20)
        ),
        theme::strong(14.0),
        pal.text,
    );
    page.gap(12.0);
    if usize::from(roller) == me {
        let ability = sheet.kit.ability;
        if !seat.ability_used() {
            let rect = page.row(52.0);
            page.gap(8.0);
            let detail = if ability.domain.contains(&skill) {
                "A good fit here: you roll with advantage."
            } else {
                "A small boost on any check."
            };
            look::switch(
                ui,
                pal,
                rect,
                Id::new("quest-talent"),
                &mut qui.talent,
                &format!("Call on {}", ability.name),
                detail,
            );
        }
        if quest_ui::wide(
            ui,
            pal,
            page,
            "roll",
            "Roll the d20",
            Some(Icon::Dice),
            Tone::Primary,
            52.0,
        ) {
            return Some(Do::Act(Action::Roll(qui.talent && !seat.ability_used())));
        }
        None
    } else {
        page.text(
            &format!("Waiting for {} to roll.", seat.profile.name),
            theme::ui_font(14.0),
            pal.muted,
        );
        page.gap(10.0);
        if cx.leader
            && quest_ui::wide(
                ui,
                pal,
                page,
                "hurry",
                "Roll for them",
                Some(Icon::Dice),
                Tone::Secondary,
                38.0,
            )
        {
            return Some(Do::Act(Action::Hurry));
        }
        None
    }
}

fn status_of(cx: &Cx, f: &FightState, i: usize) -> (&'static str, Color32) {
    let seat = &cx.run.seats[i];
    let pal = cx.pal;
    if seat.gone() {
        ("Gone", pal.faint)
    } else if !seat.standing() {
        ("Down", pal.danger)
    } else if f.acts.get(i).is_some_and(|a| a.kind().is_some()) {
        ("Ready", pal.ok)
    } else {
        ("Deciding", pal.muted)
    }
}

fn fight_screen(
    ui: &mut Ui,
    page: &mut Page,
    cx: &Cx,
    qui: &mut QuestUi,
    me: usize,
    f: &FightState,
) -> Option<Do> {
    let pal = cx.pal;
    let view = View::new(cx.lib, cx.run);
    let dm = ScriptedDm;
    let monster = cx.lib.monster(&f.monster)?;
    let stats = scale(monster, i32::from(f.level), usize::from(f.party));
    quest_ui::journal(page, cx.lines, 2, pal);

    page.kicker(&format!("Combat, round {}", f.round), pal);
    let inner = page.w - 28.0;
    let blurb_h =
        look::measure_wrapped(&page.painter, &monster.blurb, theme::ui_font(13.0), inner).y;
    let card_h = 14.0 + 28.0 + blurb_h + 8.0 + 20.0 + 10.0 + 22.0 + 12.0;
    let rect = page.row(card_h);
    page.gap(10.0);
    quest_ui::card(&page.painter, rect, pal, false, 0.0, false);
    let x = rect.left() + 14.0;
    let mut y = rect.top() + 12.0;
    let r = look::text(
        &page.painter,
        Pos2::new(x, y),
        Align2::LEFT_TOP,
        &monster.name,
        theme::display(22.0),
        pal.text,
    );
    y = r.bottom() + 4.0;
    let r = look::para(
        &page.painter,
        Pos2::new(x, y),
        inner,
        &monster.blurb,
        theme::ui_font(13.0),
        pal.faint,
    );
    y = r.bottom() + 8.0;
    quest_ui::hp_bar(
        &page.painter,
        Rect::from_min_size(Pos2::new(x, y), Vec2::new(inner, 20.0)),
        f.hp,
        stats.hp,
        pal,
    );
    y += 30.0;
    let mut cx_x = x;
    let mut chips = vec![(format!("Armor {}", stats.ac + f.ward.min(0)), pal.gold)];
    if f.stunned {
        chips.push(("Stunned".to_string(), pal.ember_hi));
    }
    if f.braced {
        chips.push(("Braced".to_string(), pal.ember_hi));
    }
    for (label, color) in &chips {
        let r = look::chip(&page.painter, Pos2::new(cx_x, y + 10.0), label, *color, pal);
        cx_x = r.right() + 6.0;
    }

    let tell = dm.intent(&view, f);
    if !tell.is_empty() {
        let text = if f.stunned {
            "Stunned. It loses its turn.".to_string()
        } else {
            format!("Next: {tell}")
        };
        let h = look::measure_wrapped(&page.painter, &text, theme::strong(14.0), page.w - 52.0).y
            + 24.0;
        let rect = page.row(h);
        page.gap(12.0);
        look::gradient_rect(
            &page.painter,
            rect,
            12.0,
            theme::tint(pal.ember, 60),
            theme::tint(pal.ember_lo, 36),
        );
        page.painter.rect_stroke(
            rect,
            egui::CornerRadius::same(12),
            look::pen(1.0, theme::tint(pal.ember_hi, 150)),
            egui::StrokeKind::Inside,
        );
        look::paint_icon(
            &page.painter,
            Rect::from_center_size(
                Pos2::new(rect.left() + 20.0, rect.top() + 21.0),
                Vec2::splat(18.0),
            ),
            Icon::Shield,
            pal.ember_hi,
        );
        look::para(
            &page.painter,
            Pos2::new(rect.left() + 38.0, rect.top() + 12.0),
            rect.width() - 52.0,
            &text,
            theme::strong(14.0),
            pal.text,
        );
    }

    page.kicker("The party", pal);
    for (i, seat) in cx.run.seats.iter().enumerate() {
        if seat.gone() {
            continue;
        }
        let rect = page.row(52.0);
        page.gap(6.0);
        look::well(&page.painter, rect, pal, 12.0);
        let (sigil, ink) = quest_ui::seat_look(seat);
        look::medallion(
            &page.painter,
            Pos2::new(rect.left() + 26.0, rect.center().y),
            18.0,
            sigil,
            ink,
            pal,
        );
        let name_x = rect.left() + 54.0;
        let bar_w = 140.0;
        let size = look::fit(
            &page.painter,
            &seat.profile.name,
            rect.width() - 54.0 - bar_w - 24.0,
            15.0,
            11.0,
            theme::strong,
        );
        let label = if Some(i) == Some(me) {
            format!("{} (you)", seat.profile.name)
        } else {
            seat.profile.name.clone()
        };
        page.painter.text(
            Pos2::new(name_x, rect.center().y - 9.0),
            Align2::LEFT_CENTER,
            label,
            theme::strong(size),
            pal.text,
        );
        let mut note = String::new();
        if seat.guarding() {
            note.push_str("Guarding ");
        }
        if seat.potions > 0 {
            note.push_str(&format!("Potions {}", seat.potions));
        }
        page.painter.text(
            Pos2::new(name_x, rect.center().y + 10.0),
            Align2::LEFT_CENTER,
            note.trim(),
            theme::ui_font(12.0),
            pal.faint,
        );
        let bar = Rect::from_min_size(
            Pos2::new(rect.right() - bar_w - 12.0, rect.top() + 11.0),
            Vec2::new(bar_w, 16.0),
        );
        quest_ui::hp_bar(&page.painter, bar, seat.hp, seat.sheet().max_hp, pal);
        let (status, color) = status_of(cx, f, i);
        page.painter.text(
            Pos2::new(bar.right(), rect.bottom() - 13.0),
            Align2::RIGHT_CENTER,
            status,
            theme::strong(12.0),
            color,
        );
    }

    let seat = cx.run.seats.get(me)?;
    let mut out = None;
    page.gap(6.0);
    if !seat.standing() {
        page.text(
            "You are down. A friend can bring you back with a potion or by tending your wounds.",
            theme::ui_font(14.0),
            pal.muted,
        );
        page.gap(8.0);
    } else {
        out = action_panel(ui, page, cx, qui, me, f);
    }
    let waiting = cx
        .run
        .seats
        .iter()
        .enumerate()
        .any(|(i, s)| s.standing() && f.acts.get(i).is_none_or(|a| a.kind().is_none()));
    if cx.leader
        && waiting
        && cx.run.present() > 1
        && quest_ui::wide(
            ui,
            pal,
            page,
            "hurry",
            "Hurry the others",
            None,
            Tone::Secondary,
            36.0,
        )
    {
        out = Some(Do::Act(Action::Hurry));
    }
    out
}

fn move_label(m: Move) -> &'static str {
    match m {
        Move::Attack => "Attack",
        Move::Ability => "Talent",
        Move::Defend => "Defend",
        Move::Tend => "Tend wounds",
        Move::Potion => "Potion",
    }
}

fn action_panel(
    ui: &mut Ui,
    page: &mut Page,
    cx: &Cx,
    qui: &mut QuestUi,
    me: usize,
    f: &FightState,
) -> Option<Do> {
    let pal = cx.pal;
    let seat = &cx.run.seats[me];
    let sheet = seat.sheet();
    let ability = sheet.kit.ability;
    let chosen = f.acts.get(me).and_then(|a| a.kind());
    page.kicker("Your move", pal);
    let spent = seat.ability_used();
    let moves: [(Move, String, String, bool); 5] = [
        (
            Move::Attack,
            "Attack".into(),
            format!(
                "Swing your {} (d{}).",
                sheet.weapon_name(),
                sheet.weapon_die()
            ),
            true,
        ),
        (
            Move::Ability,
            if spent {
                format!("{} (used)", ability.name)
            } else {
                ability.name.to_string()
            },
            ability.blurb.to_string(),
            !spent,
        ),
        (
            Move::Defend,
            "Defend".into(),
            "Brace: hits on you hurt less this round.".into(),
            true,
        ),
        (
            Move::Tend,
            "Tend wounds".into(),
            format!("Patch up an ally for about {}.", sheet.tend()),
            true,
        ),
        (
            Move::Potion,
            format!("Potion ({})", seat.potions),
            format!("Heal an ally for about {}.", sheet.potion()),
            seat.potions > 0,
        ),
    ];
    let col_w = (page.w - 8.0) / 2.0;
    let mut out = None;
    for pair in moves.chunks(2) {
        let row = page.row(42.0);
        page.gap(8.0);
        for (k, (mv, label, tip, enabled)) in pair.iter().enumerate() {
            let rect = Rect::from_min_size(
                Pos2::new(row.left() + k as f32 * (col_w + 8.0), row.top()),
                Vec2::new(col_w, 42.0),
            );
            let tone = if chosen == Some(*mv) || qui.aiming == Some(*mv) {
                Tone::Primary
            } else if *enabled {
                Tone::Secondary
            } else {
                Tone::Ghost
            };
            let resp = look::button_at(
                ui,
                pal,
                rect,
                Id::new(("quest-move", mv.code())),
                label,
                None,
                tone,
            )
            .on_hover_text(tip);
            if resp.clicked() && *enabled {
                let aimed = matches!(mv, Move::Tend | Move::Potion)
                    || (*mv == Move::Ability && matches!(ability.fx, Fx::HealOne(_)));
                if aimed {
                    qui.aiming = Some(*mv);
                } else {
                    out = Some(Do::Act(Action::Do(mv.code(), 0)));
                }
            }
        }
    }
    if let Some(mv) = qui.aiming {
        page.text(
            &format!("{}: who?", move_label(mv)),
            theme::strong(13.5),
            pal.gold,
        );
        page.gap(6.0);
        for (i, ally) in cx.run.seats.iter().enumerate() {
            if ally.gone() {
                continue;
            }
            let rect = page.row(36.0);
            page.gap(6.0);
            let label = if i == me {
                format!("{} (yourself)", ally.profile.name)
            } else {
                ally.profile.name.clone()
            };
            if look::button_at(
                ui,
                pal,
                rect,
                Id::new(("quest-aim", i)),
                &label,
                None,
                Tone::Secondary,
            )
            .clicked()
            {
                out = Some(Do::Act(Action::Do(mv.code(), i as u8)));
            }
        }
    } else if let Some(mv) = chosen {
        page.text(
            &format!(
                "Chosen: {}. Waiting for the others; tap another move to change.",
                move_label(mv)
            ),
            theme::ui_font(13.0),
            pal.faint,
        );
        page.gap(8.0);
    }
    out
}

fn epilogue(
    ui: &mut Ui,
    page: &mut Page,
    cx: &Cx,
    qui: &QuestUi,
    me: usize,
    end: (u8, u8, u8, bool, bool),
) -> Option<Do> {
    let pal = cx.pal;
    let view = View::new(cx.lib, cx.run);
    let dm = ScriptedDm;
    let (e, s, ..) = end;
    let (head, color) = if s == NO_CHOICE {
        ("The quest was called off", pal.muted)
    } else {
        match End::from_code(e) {
            Some(End::Win) => ("Quest complete", pal.gold),
            Some(End::Partial) => ("A narrow escape", pal.ember_hi),
            _ => ("The quest is lost", pal.danger),
        }
    };
    page.kicker("Epilogue", pal);
    page.text(head, theme::display(26.0), color);
    page.gap(10.0);
    page.text(&dm.epilogue(&view), theme::ui_font(15.0), pal.text);
    page.gap(8.0);
    let spoils = dm.spoils(&view);
    if !spoils.is_empty() {
        page.text(&spoils, theme::strong(14.0), pal.gold);
        page.gap(8.0);
    }
    page.gap(8.0);
    let r = cx.run.reward(me);
    page.kicker("Your reward", pal);
    let mut rows: Vec<(String, u32)> = vec![("The quest".into(), r.base)];
    if r.checks > 0 {
        rows.push(("Skill checks passed".into(), r.checks));
    }
    if r.nat20s > 0 {
        rows.push(("Natural 20s".into(), r.nat20s));
    }
    if r.survived > 0 {
        rows.push(("Still standing".into(), r.survived));
    }
    let h = rows.len() as f32 * 24.0 + 52.0;
    let rect = page.row(h);
    page.gap(12.0);
    quest_ui::card(&page.painter, rect, pal, false, 0.0, false);
    let mut y = rect.top() + 14.0;
    for (label, n) in &rows {
        page.painter.text(
            Pos2::new(rect.left() + 16.0, y),
            Align2::LEFT_TOP,
            label,
            theme::ui_font(14.0),
            pal.muted,
        );
        page.painter.text(
            Pos2::new(rect.right() - 16.0, y),
            Align2::RIGHT_TOP,
            format!("+{n}"),
            theme::strong(14.0),
            pal.text,
        );
        y += 24.0;
    }
    page.painter.text(
        Pos2::new(rect.left() + 16.0, y + 4.0),
        Align2::LEFT_TOP,
        "Experience",
        theme::strong(15.0),
        pal.gold,
    );
    page.painter.text(
        Pos2::new(rect.right() - 16.0, y + 2.0),
        Align2::RIGHT_TOP,
        format!("{} XP", r.xp),
        theme::display(20.0),
        pal.gold,
    );
    if let Some(p) = qui.paid.filter(|p| p.new_level > p.old_level) {
        page.text(
            &format!("You reached level {}!", p.new_level),
            theme::display(20.0),
            pal.ember_hi,
        );
        page.gap(10.0);
    } else if !cx.made && r.xp > 0 {
        page.text(
            "Make a hero on the home page and your next quest will count toward a level.",
            theme::ui_font(13.0),
            pal.faint,
        );
        page.gap(10.0);
    }
    quest_ui::wide(
        ui,
        pal,
        page,
        "close",
        "Back to the quest list",
        Some(Icon::Check),
        Tone::Primary,
        48.0,
    )
    .then_some(Do::Close)
}
