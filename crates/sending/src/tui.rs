//! A tiny full-screen terminal toolkit on top of crossterm: a cell grid that
//! only redraws what changed (no flicker, even in terminals without
//! synchronized updates), a few drawing helpers, and the colour palette.
//!
//! Colours are truecolor when the terminal says it can do that
//! (`COLORTERM=truecolor` / `24bit`, or `TERM` containing `truecolor` or
//! `direct`), and a hand-picked 256-colour fallback otherwise, so macOS
//! Terminal still looks right. `SENDING_COLOR=truecolor` or `256` overrides
//! the detection. `SENDING_THEME=light` or `dark` overrides the background
//! guess (`COLORFGBG`, else dark).
//!
//! Every cell has a background, so the same screen stays high-contrast on a
//! light terminal and a dark one. The call headline sits on its own dark
//! band either way. Nothing in the palette is the only carrier of a fact:
//! meters have a track and a number, and states are words.
//!
//! Anything that came from the network goes through [`clean`] before it is
//! drawn, so a friend's message can never smuggle terminal escape codes.

use crossterm::cursor::{Hide, MoveTo, Show};
use crossterm::event::{
    self, DisableBracketedPaste, DisableFocusChange, DisableMouseCapture, EnableBracketedPaste,
    EnableFocusChange, EnableMouseCapture, Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers,
    MouseButton, MouseEventKind,
};
use crossterm::style::{
    Attribute, Color, Print, SetAttribute, SetBackgroundColor, SetForegroundColor,
};
use crossterm::terminal::SetTitle;
use crossterm::terminal::{self, EnterAlternateScreen, LeaveAlternateScreen};
use crossterm::{execute, queue};
use std::cell::Cell as TlCell;
use std::io::{self, Write};
use std::time::Duration;

/// A palette entry. Resolved to truecolor or a 256-colour index at draw time.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Swatch(u8);

pub const GOLD: Swatch = Swatch(0);
pub const PARCHMENT: Swatch = Swatch(1);
pub const INK: Swatch = Swatch(2);
pub const DIM: Swatch = Swatch(3);
pub const BLOOD: Swatch = Swatch(4);
pub const ARCANE: Swatch = Swatch(5);
pub const EMERALD: Swatch = Swatch(6);
pub const SKY: Swatch = Swatch(7);
pub const EMBER: Swatch = Swatch(8);
pub const TIER4: Swatch = Swatch(9);
/// Quiet starfield marks.
pub const NIGHT: Swatch = Swatch(10);
pub const STAR: Swatch = Swatch(11);
/// Dropped dice, and other text that should recede.
pub const ASH: Swatch = Swatch(12);
pub const BUTTON: Swatch = Swatch(13);
pub const BUTTON_FG: Swatch = Swatch(14);
/// Page background. Text defaults to this, so a light terminal cannot wash
/// the ink out.
pub const PAPER: Swatch = Swatch(15);
pub const WHITE: Swatch = Swatch(16);
pub const BLACK: Swatch = Swatch(17);
pub const MUTED_BG: Swatch = Swatch(18);
pub const LIVE_BG: Swatch = Swatch(19);
pub const READY_BG: Swatch = Swatch(20);
pub const HEAR_BG: Swatch = Swatch(21);
/// Dark band behind the call-state headline (same on light and dark pages).
pub const HUD: Swatch = Swatch(22);
pub const HUD_FG: Swatch = Swatch(23);
pub const HUD_DIM: Swatch = Swatch(24);
pub const HUD_GOLD: Swatch = Swatch(25);
pub const MISSIVE: Swatch = Swatch(26);
/// Empty meter track.
pub const TRACK: Swatch = Swatch(27);
pub const LINE: Swatch = Swatch(28);

/// Name colour by tier (levels 1-4, 5-10, 11-16, 17-20). Unlocked by levelling.
pub const TIER_COLORS: [Swatch; 4] = [EMERALD, SKY, ARCANE, TIER4];

const SWATCHES: usize = 29;

/// `(r, g, b, ansi256)` for the dark page, then the light page.
/// Bars, buttons, and the headline band are the same in both: they bring
/// their own background.
const DARK: [(u8, u8, u8, u8); SWATCHES] = [
    (255, 208, 64, 220),  // GOLD
    (255, 236, 214, 230), // PARCHMENT
    (236, 240, 245, 255), // INK
    (176, 186, 198, 249), // DIM
    (255, 102, 102, 203), // BLOOD
    (214, 184, 255, 183), // ARCANE
    (96, 230, 156, 84),   // EMERALD
    (126, 200, 255, 117), // SKY
    (255, 168, 88, 215),  // EMBER
    (255, 184, 64, 214),  // TIER4
    (88, 96, 112, 240),   // NIGHT
    (110, 118, 134, 242), // STAR
    (120, 126, 140, 244), // ASH
    (36, 42, 54, 236),    // BUTTON
    (255, 214, 120, 220), // BUTTON_FG
    (16, 20, 28, 234),    // PAPER
    (255, 255, 255, 231), // WHITE
    (16, 16, 16, 16),     // BLACK
    (58, 62, 74, 238),    // MUTED_BG
    (168, 28, 36, 160),   // LIVE_BG
    (255, 186, 40, 214),  // READY_BG
    (64, 200, 128, 78),   // HEAR_BG
    (14, 18, 28, 234),    // HUD
    (236, 240, 245, 255), // HUD_FG
    (168, 178, 194, 249), // HUD_DIM
    (255, 204, 72, 220),  // HUD_GOLD
    (214, 176, 110, 179), // MISSIVE
    (70, 78, 92, 238),    // TRACK
    (214, 176, 96, 178),  // LINE
];

const LIGHT: [(u8, u8, u8, u8); SWATCHES] = [
    (128, 72, 0, 130),    // GOLD
    (42, 36, 30, 235),    // PARCHMENT
    (22, 24, 30, 234),    // INK
    (62, 68, 80, 238),    // DIM
    (164, 24, 24, 124),   // BLOOD
    (96, 40, 150, 91),    // ARCANE
    (0, 110, 62, 28),     // EMERALD
    (0, 78, 150, 25),     // SKY
    (168, 68, 0, 130),    // EMBER
    (140, 78, 0, 130),    // TIER4
    (150, 140, 124, 144), // NIGHT
    (130, 120, 104, 137), // STAR
    (110, 102, 90, 95),   // ASH
    (36, 32, 26, 235),    // BUTTON
    (255, 220, 150, 222), // BUTTON_FG
    (244, 239, 230, 230), // PAPER
    (255, 255, 255, 231), // WHITE
    (16, 16, 16, 16),     // BLACK
    (58, 62, 74, 238),    // MUTED_BG
    (168, 28, 36, 160),   // LIVE_BG
    (255, 186, 40, 214),  // READY_BG
    (64, 200, 128, 78),   // HEAR_BG
    (14, 18, 28, 234),    // HUD
    (236, 240, 245, 255), // HUD_FG
    (168, 178, 194, 249), // HUD_DIM
    (255, 204, 72, 220),  // HUD_GOLD
    (120, 72, 0, 94),     // MISSIVE
    (180, 172, 158, 145), // TRACK
    (120, 72, 0, 94),     // LINE
];

thread_local! {
    static MODE: TlCell<Option<(bool, bool)>> = const { TlCell::new(None) };
}

/// `(light theme, truecolor)`.
fn mode() -> (bool, bool) {
    MODE.with(|m| {
        if let Some(v) = m.get() {
            return v;
        }
        let v = detect_mode();
        m.set(Some(v));
        v
    })
}

fn detect_mode() -> (bool, bool) {
    let light = match std::env::var("SENDING_THEME") {
        Ok(v) if v.eq_ignore_ascii_case("light") => true,
        Ok(_) => false,
        Err(_) => std::env::var("COLORFGBG").ok().is_some_and(|v| {
            // "fg;bg". 7 and 15 are the white / bright-white backgrounds.
            v.split(';')
                .nth(1)
                .is_some_and(|bg| bg == "7" || bg == "15")
        }),
    };
    let truecolor = match std::env::var("SENDING_COLOR") {
        Ok(v) if v.eq_ignore_ascii_case("truecolor") || v == "24bit" || v == "24" => true,
        Ok(_) => false,
        Err(_) => {
            let ct = std::env::var("COLORTERM")
                .unwrap_or_default()
                .to_ascii_lowercase();
            let term = std::env::var("TERM")
                .unwrap_or_default()
                .to_ascii_lowercase();
            ct == "truecolor"
                || ct == "24bit"
                || term.contains("truecolor")
                || term.contains("direct")
        }
    };
    (light, truecolor)
}

/// Pin the palette for a test. The next frame on this thread uses it.
pub fn force_palette(light: bool, truecolor: bool) {
    MODE.with(|m| m.set(Some((light, truecolor))));
}

/// Forget a pinned palette so the next frame detects the terminal again.
pub fn reset_palette() {
    MODE.with(|m| m.set(None));
}

/// Resolved sRGB and the 256-colour index for `s` on the given page.
pub fn swatch_spec(light: bool, s: Swatch) -> (u8, u8, u8, u8) {
    let table = if light { &LIGHT } else { &DARK };
    table[s.0 as usize]
}

fn resolve(s: Swatch) -> Color {
    let (light, truecolor) = mode();
    let (r, g, b, ansi) = swatch_spec(light, s);
    if truecolor {
        Color::Rgb { r, g, b }
    } else {
        Color::AnsiValue(ansi)
    }
}

/// Foreground on the headline band.
pub fn on_hud(fg: Swatch, bold: bool) -> Style {
    Style {
        fg,
        bold,
        bg: Some(HUD),
    }
}

/// Remove control characters (ESC, BEL, CR, ...) so text from a peer cannot
/// move the cursor, retitle the window, or forge parts of the screen, and
/// invisible formatting characters (zero-width, bidi overrides like U+202E)
/// that could make a name or message read differently from what it is.
pub fn clean(s: &str) -> String {
    s.chars()
        .map(|c| if c == '\t' { ' ' } else { c })
        .filter(|&c| !c.is_control() && !is_invisible_format(c))
        .collect()
}

/// Zero-width and text-direction characters: invisible, but they can hide or
/// reorder the text around them ("photo\u{202E}gpj.exe" shows as
/// "photoexe.jpg").
pub fn is_invisible_format(c: char) -> bool {
    matches!(c,
        '\u{00ad}' | '\u{034f}' | '\u{061c}' | '\u{115f}' | '\u{1160}' | '\u{17b4}' | '\u{17b5}'
        | '\u{180b}'..='\u{180f}'
        | '\u{200b}'..='\u{200f}'
        | '\u{2028}'..='\u{202e}'
        | '\u{2060}'..='\u{206f}'
        | '\u{3164}' | '\u{fe00}'..='\u{fe0f}' | '\u{feff}' | '\u{ffa0}'
        | '\u{fff0}'..='\u{fffb}'
        | '\u{e0000}'..='\u{e0fff}')
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Style {
    pub fg: Swatch,
    pub bold: bool,
    /// Background. `None` is the page ([`PAPER`]), never the terminal's own
    /// colour, so light and dark terminals both stay readable.
    pub bg: Option<Swatch>,
}

impl Style {
    pub const fn fg(fg: Swatch) -> Self {
        Style {
            fg,
            bold: false,
            bg: Some(PAPER),
        }
    }
    pub const fn bold(fg: Swatch) -> Self {
        Style {
            fg,
            bold: true,
            bg: Some(PAPER),
        }
    }
    /// Same style on a solid background.
    pub const fn on(self, bg: Swatch) -> Self {
        Style {
            bg: Some(bg),
            ..self
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Cell {
    ch: char,
    style: Style,
}

/// Marks the right half of a double-width character (never drawn itself).
const WIDE_PAD: char = '\u{0}';

/// Characters terminals draw two columns wide: CJK ideographs, kana,
/// Hangul, fullwidth forms and most emoji. (Ambiguous-width symbols, like
/// the app's own ✦ ● ♪, are drawn narrow by Western terminals.)
pub fn is_wide(c: char) -> bool {
    matches!(c as u32,
        0x1100..=0x115F
        | 0x2E80..=0x303E
        | 0x3041..=0x33FF
        | 0x3400..=0x4DBF
        | 0x4E00..=0x9FFF
        | 0xA000..=0xA4CF
        | 0xAC00..=0xD7A3
        | 0xF900..=0xFAFF
        | 0xFE30..=0xFE4F
        | 0xFF00..=0xFF60
        | 0xFFE0..=0xFFE6
        | 0x1F300..=0x1F64F
        | 0x1F900..=0x1F9FF
        | 0x20000..=0x3FFFD)
}

/// How many columns `s` takes on screen.
pub fn display_width(s: &str) -> usize {
    s.chars().map(|c| if is_wide(c) { 2 } else { 1 }).sum()
}

const BLANK: Cell = Cell {
    ch: ' ',
    style: Style::fg(INK),
};

/// What clicking a region of the screen does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hit {
    /// Acts exactly like pressing this key.
    Key(KeyCode),
    /// A row in a list (e.g. a party member).
    Row(u16),
}

/// One frame. Draw into it, then [`Term::present`] it.
#[derive(Clone)]
pub struct Canvas {
    pub w: u16,
    pub h: u16,
    cells: Vec<Cell>,
    /// Clickable regions: (x, y, w, h, what).
    hits: Vec<(u16, u16, u16, u16, Hit)>,
}

impl Canvas {
    pub(crate) fn new(w: u16, h: u16) -> Self {
        Canvas {
            w,
            h,
            hits: Vec::new(),
            cells: vec![BLANK; w as usize * h as usize],
        }
    }

    /// Write `text` at (x, y), clipped to the screen. Returns the column after it.
    pub fn text(&mut self, x: u16, y: u16, text: &str, style: Style) -> u16 {
        let mut cx = x;
        if y >= self.h {
            return x;
        }
        for ch in text.chars() {
            if cx >= self.w {
                break;
            }
            let ch = if ch.is_control() { ' ' } else { ch };
            if is_wide(ch) {
                if cx + 1 >= self.w {
                    self.put(cx, y, Cell { ch: ' ', style });
                    cx += 1;
                    break;
                }
                self.put(cx, y, Cell { ch, style });
                self.put(
                    cx + 1,
                    y,
                    Cell {
                        ch: WIDE_PAD,
                        style,
                    },
                );
                cx += 2;
            } else {
                self.put(cx, y, Cell { ch, style });
                cx += 1;
            }
        }
        cx
    }

    /// Set one cell, blanking the other half of any wide character it cuts.
    fn put(&mut self, x: u16, y: u16, cell: Cell) {
        let row = y as usize * self.w as usize;
        let i = row + x as usize;
        if self.cells[i].ch == WIDE_PAD && cell.ch != WIDE_PAD && x > 0 {
            self.cells[i - 1].ch = ' ';
        }
        if x + 1 < self.w && self.cells[i + 1].ch == WIDE_PAD && !is_wide(cell.ch) {
            self.cells[i + 1].ch = ' ';
        }
        self.cells[i] = cell;
    }

    /// Centre `text` on row `y`.
    pub fn center(&mut self, y: u16, text: &str, style: Style) {
        let n = display_width(text) as u16;
        self.text(self.w.saturating_sub(n) / 2, y, text, style);
    }

    /// Centre `text` within the columns `x..x+w`.
    /// Text wider than the columns is cut short with "…" rather than
    /// spilling over whatever frame surrounds them.
    pub fn center_in(&mut self, x: u16, w: u16, y: u16, text: &str, style: Style) {
        let n = display_width(text);
        if n > w as usize {
            let mut cut = String::new();
            let mut used = 0;
            for ch in text.chars() {
                let cw = if is_wide(ch) { 2 } else { 1 };
                if used + cw + 1 > w as usize {
                    break;
                }
                cut.push(ch);
                used += cw;
            }
            cut.push('…');
            self.text(x, y, &cut, style);
            return;
        }
        self.text(x + (w - n as u16) / 2, y, text, style);
    }

    /// A box with a title in its top edge. Its inside is cleared, so a
    /// backdrop drawn earlier doesn't show through the text in it.
    pub fn frame(&mut self, x: u16, y: u16, w: u16, h: u16, title: &str, style: Style) {
        if w < 2 || h < 2 {
            return;
        }
        let inner = (w - 2) as usize;
        self.text(x, y, &format!("╔{}╗", "═".repeat(inner)), style);
        let blank = " ".repeat(inner);
        for row in 1..h - 1 {
            self.text(x, y + row, "║", style);
            self.text(x + 1, y + row, &blank, BLANK.style);
            self.text(x + w - 1, y + row, "║", style);
        }
        self.text(x, y + h - 1, &format!("╚{}╝", "═".repeat(inner)), style);
        if !title.is_empty() {
            let t = format!("╡ {title} ╞");
            self.center_in(x, w, y, &t, Style::bold(style.fg));
        }
    }

    /// Word-wrap `text` into the given width; returns the lines.
    pub fn wrap(text: &str, width: usize) -> Vec<String> {
        let mut lines = Vec::new();
        let mut line = String::new();
        for word in text.split_whitespace() {
            let need = line.chars().count() + word.chars().count() + usize::from(!line.is_empty());
            if need > width && !line.is_empty() {
                lines.push(std::mem::take(&mut line));
            }
            if !line.is_empty() {
                line.push(' ');
            }
            // Hard-split words longer than the width.
            let mut w = word.to_string();
            while w.chars().count() > width {
                let head: String = w.chars().take(width).collect();
                w = w.chars().skip(width).collect();
                lines.push(head);
            }
            line.push_str(&w);
        }
        if !line.is_empty() {
            lines.push(line);
        }
        lines
    }

    /// Draw wrapped text; returns the number of rows used.
    pub fn para(&mut self, x: u16, y: u16, width: u16, text: &str, style: Style) -> u16 {
        let lines = Self::wrap(text, width.max(1) as usize);
        for (i, l) in lines.iter().enumerate() {
            self.text(x, y + i as u16, l, style);
        }
        lines.len() as u16
    }

    /// Make a rectangle clickable. Later regions win where they overlap.
    pub fn hit(&mut self, x: u16, y: u16, w: u16, h: u16, what: Hit) {
        self.hits.push((x, y, w, h, what));
    }

    fn hit_at(&self, x: u16, y: u16) -> Option<Hit> {
        self.hits
            .iter()
            .rev()
            .find(|(hx, hy, hw, hh, _)| x >= *hx && x < hx + hw && y >= *hy && y < hy + hh)
            .map(|h| h.4)
    }

    /// A clickable key button: ` key ` highlighted, then the label.
    /// Clicking it is the same as pressing `code`. Returns the x after it.
    pub fn button(&mut self, x: u16, y: u16, key: &str, label: &str, code: KeyCode) -> u16 {
        let start = x;
        let mut end = self.text(x, y, &format!(" {key} "), Style::bold(BUTTON_FG).on(BUTTON));
        end = self.text(end + 1, y, label, Style::fg(PARCHMENT));
        self.hit(start, y, end - start, 1, Hit::Key(code));
        end + 2
    }

    /// A row of buttons that wraps within `width`. Returns rows used.
    pub fn buttons(&mut self, x: u16, y: u16, width: u16, items: &[(&str, &str, KeyCode)]) -> u16 {
        let (mut cx, mut cy) = (x, y);
        for (key, label, code) in items {
            let need = (key.chars().count() + label.chars().count() + 5) as u16;
            if cx > x && cx + need > x + width {
                cx = x;
                cy += 1;
            }
            cx = self.button(cx, cy, key, label, *code);
        }
        cy - y + 1
    }

    /// A row of buttons centred on the screen (wraps if it doesn't fit).
    pub fn buttons_centered(&mut self, y: u16, items: &[(&str, &str, KeyCode)]) -> u16 {
        let total: u16 = items
            .iter()
            .map(|(k, l, _)| (k.chars().count() + l.chars().count() + 5) as u16)
            .sum::<u16>()
            .saturating_sub(2);
        if total <= self.w {
            // Clear the strip first so nothing behind shows between buttons.
            let x = (self.w - total) / 2;
            self.text(x, y, &" ".repeat(total as usize), BLANK.style);
            self.buttons(x, y, total + 2, items)
        } else {
            self.buttons(1, y, self.w.saturating_sub(2), items)
        }
    }

    /// Fill a rectangle with spaces in `style` (use a style with a background).
    pub fn fill(&mut self, x: u16, y: u16, w: u16, h: u16, style: Style) {
        let blank = " ".repeat(w as usize);
        for r in 0..h {
            self.text(x, y + r, &blank, style);
        }
    }

    /// A horizontal bar `filled` of `width`, in eighth-block steps so a level
    /// can move by an eighth of a cell instead of jumping a whole block.
    /// The empty track is `░`, so the length is visible without colour.
    pub fn bar(&mut self, x: u16, y: u16, width: u16, frac: f32, on: Style) {
        let s = eighth_bar(frac, width as usize);
        let track = Style {
            fg: TRACK,
            bold: false,
            bg: on.bg,
        };
        let mut cx = x;
        for ch in s.chars() {
            let st = if ch == '░' { track } else { on };
            cx = self.text(cx, y, &ch.to_string(), st);
        }
    }

    /// The frame as plain text (one row per line, trailing spaces removed).
    /// Wide characters keep a single column in the string; this is for tests
    /// and text captures, not for measuring the terminal.
    pub fn plain(&self) -> String {
        let mut lines = Vec::with_capacity(self.h as usize);
        for y in 0..self.h {
            let mut s = String::new();
            let mut x = 0usize;
            while x < self.w as usize {
                let ch = self.cells[y as usize * self.w as usize + x].ch;
                if ch != WIDE_PAD {
                    s.push(ch);
                }
                x += 1;
            }
            while s.ends_with(' ') {
                s.pop();
            }
            lines.push(s);
        }
        while lines.last().is_some_and(|l| l.is_empty()) {
            lines.pop();
        }
        lines.join("\n")
    }

    /// How many cells differ. A full repaint when the size changed.
    pub fn diff_count(&self, prev: &Canvas) -> usize {
        if self.w != prev.w || self.h != prev.h {
            return self.cells.len();
        }
        self.cells
            .iter()
            .zip(&prev.cells)
            .filter(|(a, b)| a != b)
            .count()
    }
}

/// Smooth level bar. `frac` is 0.0 to 1.0 across `width` cells, each cell
/// one of eight block steps (`▏▎▍▌▋▊▉█`) with `░` for the empty track.
pub fn eighth_bar(frac: f32, width: usize) -> String {
    if width == 0 {
        return String::new();
    }
    let steps = (frac.clamp(0.0, 1.0) * (width * 8) as f32).round() as usize;
    let steps = steps.min(width * 8);
    let full = steps / 8;
    let rem = steps % 8;
    // Index 0 is unused (an empty cell is the track, drawn below).
    const PART: [char; 8] = ['░', '▏', '▎', '▍', '▌', '▋', '▊', '▉'];
    let mut s = String::with_capacity(width);
    for i in 0..width {
        if i < full {
            s.push('█');
        } else if i == full && rem > 0 {
            s.push(PART[rem]);
        } else {
            s.push('░');
        }
    }
    s
}

/// The terminal in full-screen mode. Restores it on drop, even on panic-unwind.
pub struct Term {
    out: io::Stdout,
    prev: Option<Canvas>,
    /// True if the terminal reports key releases (real hold-to-talk).
    pub key_release: bool,
}

impl Term {
    pub fn enter() -> io::Result<Term> {
        terminal::enable_raw_mode()?;
        let mut out = io::stdout();
        execute!(
            out,
            EnterAlternateScreen,
            Hide,
            EnableBracketedPaste,
            EnableMouseCapture,
            // So a held push-to-talk key can be let go when you switch away
            // (the release then goes to another window).
            EnableFocusChange
        )?;
        let key_release = terminal::supports_keyboard_enhancement().unwrap_or(false);
        if key_release {
            let _ = execute!(
                out,
                event::PushKeyboardEnhancementFlags(
                    event::KeyboardEnhancementFlags::REPORT_EVENT_TYPES
                )
            );
        }
        Ok(Term {
            out,
            prev: None,
            key_release,
        })
    }

    /// A blank canvas the size of the terminal.
    pub fn canvas(&self) -> Canvas {
        let (w, h) = terminal::size().unwrap_or((80, 24));
        Canvas::new(w, h)
    }

    /// Show a frame, sending only the cells that changed since the last one.
    /// An identical frame writes nothing, so a quiet screen does not flicker.
    pub fn present(&mut self, c: Canvas) -> io::Result<()> {
        let full = self.prev.as_ref().is_none_or(|p| p.w != c.w || p.h != c.h);
        let mut dirty = full;
        if full {
            queue!(self.out, terminal::Clear(terminal::ClearType::All))?;
        }
        let mut cur: Option<Style> = None;
        for y in 0..c.h {
            let mut x = 0u16;
            while x < c.w {
                let i = y as usize * c.w as usize + x as usize;
                let cell = c.cells[i];
                let changed = full || self.prev.as_ref().is_some_and(|p| p.cells[i] != cell);
                // The right half of a wide character: drawn with its left half.
                if !changed || cell.ch == WIDE_PAD {
                    x += 1;
                    continue;
                }
                dirty = true;
                // Position explicitly for every run, and again after any
                // non-ASCII glyph, so a glyph a font draws double-width can
                // never shift the rest of the row.
                queue!(self.out, MoveTo(x, y))?;
                loop {
                    let i = y as usize * c.w as usize + x as usize;
                    let cell = c.cells[i];
                    if cur != Some(cell.style) {
                        queue!(
                            self.out,
                            SetAttribute(Attribute::Reset),
                            SetForegroundColor(resolve(cell.style.fg)),
                            SetBackgroundColor(resolve(cell.style.bg.unwrap_or(PAPER)))
                        )?;
                        if cell.style.bold {
                            queue!(self.out, SetAttribute(Attribute::Bold))?;
                        }
                        cur = Some(cell.style);
                    }
                    queue!(self.out, Print(cell.ch))?;
                    x += 1;
                    if x >= c.w || !cell.ch.is_ascii() {
                        break;
                    }
                    let j = y as usize * c.w as usize + x as usize;
                    let next_changed =
                        full || self.prev.as_ref().is_some_and(|p| p.cells[j] != c.cells[j]);
                    if !next_changed {
                        break;
                    }
                }
            }
        }
        if dirty {
            queue!(self.out, SetAttribute(Attribute::Reset))?;
            self.out.flush()?;
        }
        self.prev = Some(c);
        Ok(())
    }

    /// Set the terminal window/tab title (shows even when the window is behind others).
    pub fn title(&mut self, t: &str) {
        let _ = execute!(self.out, SetTitle(clean(t)));
    }

    /// Wait for input like [`poll`], turning clicks on buttons into the key
    /// presses they stand for, and clicks on list rows into [`Input::Row`].
    pub fn input(&mut self, timeout: Duration) -> io::Result<Option<Input>> {
        let i = poll(timeout)?;
        if let Some(Input::Click { x, y }) = &i {
            match self.prev.as_ref().and_then(|c| c.hit_at(*x, *y)) {
                Some(Hit::Key(code)) => {
                    return Ok(Some(Input::Key(KeyEvent::new(code, KeyModifiers::NONE))))
                }
                Some(Hit::Row(n)) => return Ok(Some(Input::Row(n))),
                None => {}
            }
        }
        Ok(i)
    }

    /// Force the next frame to repaint everything.
    pub fn invalidate(&mut self) {
        self.prev = None;
    }
}

impl Drop for Term {
    fn drop(&mut self) {
        if self.key_release {
            let _ = execute!(self.out, event::PopKeyboardEnhancementFlags);
        }
        let _ = execute!(
            self.out,
            DisableFocusChange,
            DisableBracketedPaste,
            DisableMouseCapture,
            SetTitle(""),
            SetAttribute(Attribute::Reset),
            Show,
            LeaveAlternateScreen
        );
        let _ = terminal::disable_raw_mode();
    }
}

/// What a screen cares about from the keyboard.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Input {
    Key(KeyEvent),
    Paste(String),
    /// Left click somewhere that isn't a button.
    Click {
        x: u16,
        y: u16,
    },
    /// Click on a list row.
    Row(u16),
    Resize,
    /// The terminal window lost keyboard focus (where it can tell us).
    FocusLost,
    /// Ctrl-C: always means "get me out of here".
    Quit,
}

/// Wait up to `timeout` for input. Key repeats count as presses.
pub fn poll(timeout: Duration) -> io::Result<Option<Input>> {
    if !event::poll(timeout)? {
        return Ok(None);
    }
    Ok(match event::read()? {
        Event::Key(k) => {
            if k.modifiers.contains(KeyModifiers::CONTROL) && k.code == KeyCode::Char('c') {
                Some(Input::Quit)
            } else {
                Some(Input::Key(k))
            }
        }
        Event::Paste(s) => Some(Input::Paste(s)),
        Event::Mouse(m) if m.kind == MouseEventKind::Down(MouseButton::Left) => {
            Some(Input::Click {
                x: m.column,
                y: m.row,
            })
        }
        Event::Resize(..) => Some(Input::Resize),
        Event::FocusLost => Some(Input::FocusLost),
        _ => None,
    })
}

/// Read a secret from the terminal without echoing it (outside full-screen
/// mode). Esc or Ctrl-C cancels.
pub fn read_secret(prompt: &str) -> io::Result<zeroize::Zeroizing<String>> {
    use std::io::IsTerminal;
    if !io::stdin().is_terminal() {
        return Err(io::Error::other(
            "a passphrase is needed; run this in a terminal",
        ));
    }
    eprint!("{prompt}");
    io::stderr().flush()?;
    terminal::enable_raw_mode()?;
    // Room up front, so typing doesn't reallocate and leave copies of the
    // passphrase behind in freed memory.
    let mut s = zeroize::Zeroizing::new(String::with_capacity(1024));
    let result = loop {
        match event::read() {
            Ok(Event::Key(k)) if k.kind != KeyEventKind::Release => match k.code {
                KeyCode::Enter => break Ok(()),
                KeyCode::Backspace => {
                    s.pop();
                }
                KeyCode::Esc => break Err(io::Error::other("cancelled")),
                KeyCode::Char('c') if k.modifiers.contains(KeyModifiers::CONTROL) => {
                    break Err(io::Error::other("cancelled"))
                }
                KeyCode::Char(c) if s.len() + 4 <= s.capacity() => s.push(c),
                _ => {}
            },
            Ok(Event::Paste(p)) => {
                let p = zeroize::Zeroizing::new(p);
                if s.len() + p.len() <= s.capacity() {
                    s.push_str(&p);
                }
            }
            Ok(_) => {}
            Err(e) => break Err(e),
        }
    };
    let _ = terminal::disable_raw_mode();
    eprintln!();
    result.map(|_| s)
}

/// Keys the call screen already uses, which can't be the push-to-talk key.
pub const RESERVED_KEYS: &[char] = &['m', 's', 'v', 'e', 'n', 't', 'f', 'q', 'y', 'x', 'w', 'g'];

/// Human name for a key, also the form stored in `ptt-key.txt`.
pub fn key_name(k: KeyCode) -> String {
    match k {
        KeyCode::Char(' ') => "space".into(),
        KeyCode::Char(c) => c.to_string(),
        KeyCode::Tab => "tab".into(),
        KeyCode::F(n) => format!("f{n}"),
        KeyCode::Insert => "insert".into(),
        KeyCode::Home => "home".into(),
        KeyCode::End => "end".into(),
        KeyCode::PageUp => "pageup".into(),
        KeyCode::PageDown => "pagedown".into(),
        KeyCode::Up => "up".into(),
        KeyCode::Down => "down".into(),
        KeyCode::Left => "left".into(),
        KeyCode::Right => "right".into(),
        other => format!("{other:?}").to_lowercase(),
    }
}

/// Parse a key name (`space`, `f13`, `` ` ``, `tab`, ...). Refuses keys the
/// call screen already uses, and Esc/Enter.
pub fn parse_key(s: &str) -> Option<KeyCode> {
    let s = s.trim();
    let k = match s.to_lowercase().as_str() {
        "space" | " " => KeyCode::Char(' '),
        "tab" => KeyCode::Tab,
        "insert" => KeyCode::Insert,
        "home" => KeyCode::Home,
        "end" => KeyCode::End,
        "pageup" => KeyCode::PageUp,
        "pagedown" => KeyCode::PageDown,
        "up" => KeyCode::Up,
        "down" => KeyCode::Down,
        "left" => KeyCode::Left,
        "right" => KeyCode::Right,
        l if l.len() > 1 && l.starts_with('f') => {
            KeyCode::F(l[1..].parse().ok().filter(|n| (1..=24).contains(n))?)
        }
        _ => {
            let mut it = s.chars();
            let c = it.next()?;
            if it.next().is_some() || c.is_control() {
                return None;
            }
            KeyCode::Char(c)
        }
    };
    ptt_key_allowed(k).then_some(k)
}

pub fn ptt_key_allowed(k: KeyCode) -> bool {
    match k {
        KeyCode::Char(c) => !RESERVED_KEYS.contains(&c.to_ascii_lowercase()),
        KeyCode::Esc | KeyCode::Enter | KeyCode::Backspace | KeyCode::Null => false,
        _ => true,
    }
}

/// Wait for one key press outside full-screen mode (for choosing a key).
pub fn read_one_key() -> io::Result<Option<KeyCode>> {
    terminal::enable_raw_mode()?;
    let r = loop {
        match event::read() {
            Ok(Event::Key(k))
                if k.kind == KeyEventKind::Press || k.kind == KeyEventKind::Repeat =>
            {
                if k.code == KeyCode::Esc
                    || (k.modifiers.contains(KeyModifiers::CONTROL) && k.code == KeyCode::Char('c'))
                {
                    break Ok(None);
                }
                break Ok(Some(k.code));
            }
            Ok(_) => {}
            Err(e) => break Err(e),
        }
    };
    let _ = terminal::disable_raw_mode();
    r
}

/// A key press (not a release), as a plain code.
pub fn pressed(i: &Input) -> Option<KeyCode> {
    match i {
        Input::Key(k) if k.kind != KeyEventKind::Release => Some(k.code),
        // A click on nothing in particular still counts for "press any key".
        Input::Click { .. } => Some(KeyCode::Null),
        _ => None,
    }
}

/// A one-line text field.
#[derive(Default)]
pub struct Field {
    pub value: String,
    pub max: usize,
}

impl Field {
    pub fn new(max: usize) -> Self {
        Field {
            value: String::new(),
            max,
        }
    }
    /// Feed input; returns true if Enter was pressed.
    pub fn feed(&mut self, i: &Input, allow: impl Fn(char) -> bool) -> bool {
        match i {
            Input::Paste(s) => {
                for c in clean(s).chars().filter(|&c| allow(c)) {
                    if self.value.chars().count() < self.max {
                        self.value.push(c);
                    }
                }
            }
            _ => match pressed(i) {
                Some(KeyCode::Enter) => return true,
                Some(KeyCode::Backspace) => {
                    self.value.pop();
                }
                Some(KeyCode::Char(c)) if allow(c) && self.value.chars().count() < self.max => {
                    self.value.push(c)
                }
                _ => {}
            },
        }
        false
    }
    /// Draw with a blinking-ish cursor block.
    pub fn draw(&self, c: &mut Canvas, x: u16, y: u16, width: u16, tick: u64) {
        let shown: String = {
            let n = self.value.chars().count();
            let w = width.saturating_sub(1) as usize;
            self.value.chars().skip(n.saturating_sub(w)).collect()
        };
        let end = c.text(x, y, &shown, Style::bold(PARCHMENT));
        if tick % 10 < 6 {
            c.text(end, y, "▏", Style::fg(GOLD));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clean_strips_escape_sequences() {
        assert_eq!(clean("hi\x1b[2J\x07there\r\n"), "hi[2Jthere");
        assert_eq!(clean("a\tb"), "a b");
        assert_eq!(clean("zero\u{200b}width"), "zerowidth");
        // Bidi overrides would make "photo<RLO>gpj.exe" read "photoexe.jpg".
        assert_eq!(clean("photo\u{202e}gpj.exe"), "photogpj.exe");
        assert_eq!(clean("a\u{2066}b\u{2069}c\u{feff}d"), "abcd");
        assert_eq!(clean("José ✦ 名前"), "José ✦ 名前");
    }

    #[test]
    fn wrap_respects_width() {
        let l = Canvas::wrap("the quick brown fox jumps over the lazy dog", 10);
        assert!(l.iter().all(|x| x.chars().count() <= 10));
        assert_eq!(l.join(" "), "the quick brown fox jumps over the lazy dog");
        assert_eq!(
            Canvas::wrap("abcdefghijkl", 5),
            vec!["abcde", "fghij", "kl"]
        );
    }

    #[test]
    fn buttons_are_clickable_and_act_like_keys() {
        let mut c = Canvas::new(80, 5);
        let end = c.button(2, 1, "m", "mic", KeyCode::Char('m'));
        assert!(end > 8);
        c.hit(0, 3, 80, 1, Hit::Row(4));
        assert_eq!(c.hit_at(3, 1), Some(Hit::Key(KeyCode::Char('m'))));
        assert_eq!(c.hit_at(end + 5, 1), None);
        assert_eq!(c.hit_at(40, 3), Some(Hit::Row(4)));
        // A click on empty space still counts as "any key".
        assert_eq!(pressed(&Input::Click { x: 1, y: 1 }), Some(KeyCode::Null));
    }

    #[test]
    fn ptt_keys_parse_and_reserved_ones_are_refused() {
        assert_eq!(parse_key("space"), Some(KeyCode::Char(' ')));
        assert_eq!(parse_key("F13"), Some(KeyCode::F(13)));
        assert_eq!(parse_key("`"), Some(KeyCode::Char('`')));
        assert_eq!(parse_key("m"), None, "m is mute");
        assert_eq!(parse_key("w"), None, "w shows the next safety number");
        assert_eq!(parse_key("Q"), None);
        assert_eq!(parse_key("f99"), None);
        for k in [
            KeyCode::Char(' '),
            KeyCode::F(5),
            KeyCode::Char('k'),
            KeyCode::Tab,
        ] {
            assert_eq!(parse_key(&key_name(k)), Some(k));
        }
    }

    #[test]
    fn centred_text_never_spills_over_a_frame() {
        let mut c = Canvas::new(20, 1);
        c.center_in(2, 10, 0, "a sentence much longer than ten", Style::fg(INK));
        let row: String = c.cells.iter().map(|cell| cell.ch).collect();
        assert_eq!(row, "  a sentenc…        ");
        let mut c = Canvas::new(20, 1);
        c.center_in(2, 10, 0, "short", Style::fg(INK));
        let row: String = c.cells.iter().map(|cell| cell.ch).collect();
        assert_eq!(row, "    short           ");
    }

    #[test]
    fn wide_characters_take_two_cells_and_never_leave_halves() {
        let mut c = Canvas::new(10, 1);
        let end = c.text(1, 0, "名前ab", Style::fg(INK));
        assert_eq!(end, 7);
        let row: Vec<char> = c.cells.iter().map(|cell| cell.ch).collect();
        assert_eq!(
            row,
            [' ', '名', WIDE_PAD, '前', WIDE_PAD, 'a', 'b', ' ', ' ', ' ']
        );
        // Writing over half of a wide character blanks the other half.
        c.text(2, 0, "x", Style::fg(INK));
        c.text(3, 0, "y", Style::fg(INK));
        let row: String = c
            .cells
            .iter()
            .map(|cell| if cell.ch == WIDE_PAD { '|' } else { cell.ch })
            .collect();
        assert_eq!(row, "  xy ab   ");
        // No room for a wide character at the last column.
        let mut c = Canvas::new(3, 1);
        assert_eq!(c.text(0, 0, "ab名", Style::fg(INK)), 3);
        assert_eq!(c.cells[2].ch, ' ');
        assert_eq!(display_width("名前 ok"), 7);
        assert!(!is_wide('✦') && !is_wide('●') && !is_wide('a'));
    }

    #[test]
    fn canvas_clips() {
        let mut c = Canvas::new(5, 2);
        assert_eq!(c.text(3, 0, "hello", Style::fg(INK)), 5);
        c.text(0, 9, "off-screen", Style::fg(INK));
        assert_eq!(c.cells[4].ch, 'e');
    }

    #[test]
    fn eighth_bars_move_by_an_eighth_and_keep_a_track() {
        assert_eq!(eighth_bar(0.0, 4), "░░░░");
        assert_eq!(eighth_bar(1.0, 4), "████");
        assert_eq!(eighth_bar(0.5, 4), "██░░");
        assert_eq!(eighth_bar(1.0 / 32.0, 4), "▏░░░");
        assert_eq!(eighth_bar(0.0, 0), "");
        let mut c = Canvas::new(6, 1);
        c.bar(0, 0, 6, 0.5, Style::fg(EMERALD));
        assert_eq!(c.plain(), "███░░░");
    }

    #[test]
    fn identical_frames_differ_by_nothing() {
        let mut a = Canvas::new(12, 2);
        a.text(1, 0, "LIVE", Style::bold(GOLD));
        let b = a.clone();
        assert_eq!(a.diff_count(&b), 0);
        a.text(1, 1, "x", Style::fg(INK));
        assert_eq!(a.diff_count(&b), 1);
        assert!(a.plain().contains("LIVE"));
    }

    #[test]
    fn truecolor_falls_back_to_256_and_themes_differ() {
        force_palette(false, true);
        match resolve(GOLD) {
            Color::Rgb { r, g, b } => assert_eq!((r, g, b), (255, 208, 64)),
            other => panic!("dark truecolor gold was {other:?}"),
        }
        force_palette(false, false);
        assert_eq!(resolve(GOLD), Color::AnsiValue(220));
        force_palette(true, true);
        match resolve(GOLD) {
            Color::Rgb { r, g, b: _ } => assert!(r < 180 && g < 100, "light gold should be dark"),
            other => panic!("light truecolor gold was {other:?}"),
        }
        reset_palette();
    }

    fn lin(c: u8) -> f64 {
        let s = c as f64 / 255.0;
        if s <= 0.04045 {
            s / 12.92
        } else {
            ((s + 0.055) / 1.055).powf(2.4)
        }
    }

    fn contrast(fg: (u8, u8, u8), bg: (u8, u8, u8)) -> f64 {
        let lum = |p: (u8, u8, u8)| 0.2126 * lin(p.0) + 0.7152 * lin(p.1) + 0.0722 * lin(p.2);
        let (a, b) = (lum(fg), lum(bg));
        let (hi, lo) = if a > b { (a, b) } else { (b, a) };
        (hi + 0.05) / (lo + 0.05)
    }

    fn rgb_of(spec: (u8, u8, u8, u8)) -> (u8, u8, u8) {
        (spec.0, spec.1, spec.2)
    }

    /// Approximate the 256-colour cell so the fallback is checked too.
    fn ansi_rgb(n: u8) -> (u8, u8, u8) {
        if (16..=231).contains(&n) {
            let mut i = n - 16;
            let r = i / 36;
            i %= 36;
            let g = i / 6;
            let b = i % 6;
            let level = [0, 95, 135, 175, 215, 255];
            (level[r as usize], level[g as usize], level[b as usize])
        } else if (232..=255).contains(&n) {
            let v = 8 + 10 * (n - 232);
            (v, v, v)
        } else {
            (0, 0, 0)
        }
    }

    #[test]
    fn text_colours_clear_wcag_aa_on_both_themes_and_in_256() {
        // Body text on the page, and the self-contained chips (headline, bars).
        let body = [
            INK, DIM, GOLD, PARCHMENT, BLOOD, ARCANE, EMERALD, SKY, EMBER, TIER4, LINE,
        ];
        let chips = [
            (WHITE, LIVE_BG),
            (BLACK, READY_BG),
            (BLACK, HEAR_BG),
            (WHITE, MUTED_BG),
            (HUD_FG, HUD),
            (HUD_DIM, HUD),
            (HUD_GOLD, HUD),
            (BUTTON_FG, BUTTON),
        ];
        for light in [false, true] {
            let paper = rgb_of(swatch_spec(light, PAPER));
            let paper_ansi = ansi_rgb(swatch_spec(light, PAPER).3);
            for s in body {
                let spec = swatch_spec(light, s);
                let name = s.0;
                assert!(
                    contrast(rgb_of(spec), paper) >= 4.5,
                    "swatch {name} on paper, light={light}"
                );
                assert!(
                    contrast(ansi_rgb(spec.3), paper_ansi) >= 4.5,
                    "256 swatch {name} on paper, light={light}"
                );
            }
            for (fg, bg) in chips {
                let f = swatch_spec(light, fg);
                let b = swatch_spec(light, bg);
                assert!(
                    contrast(rgb_of(f), rgb_of(b)) >= 4.5,
                    "chip {} on {}, light={light}",
                    fg.0,
                    bg.0
                );
                assert!(
                    contrast(ansi_rgb(f.3), ansi_rgb(b.3)) >= 4.5,
                    "256 chip {} on {}, light={light}",
                    fg.0,
                    bg.0
                );
            }
        }
    }
}
