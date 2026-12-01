//! What the window shows, with no window and no audio. The call screen uses
//! the same words as the terminal app (`SPEAKING`, `MIC OFF`, and the rest).

use std::time::Duration;

/// Which full-screen page is up.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Screen {
    Lobby,
    Waiting,
    Live,
    Ended,
}

/// Words on the waiting page. Letter-spaced in the window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WaitingKind {
    Attuning,
    Calling,
    Reconnecting,
}

impl WaitingKind {
    pub fn headline(self) -> &'static str {
        match self {
            WaitingKind::Attuning => "ATTUNING",
            WaitingKind::Calling => "CALLING",
            WaitingKind::Reconnecting => "RECONNECTING",
        }
    }

    /// The big word on the waiting page. The small line under it stays
    /// [`Self::headline`], which is what the colour key is matched on.
    pub fn flavor(self) -> &'static str {
        match self {
            WaitingKind::Attuning => "Attuning",
            WaitingKind::Calling => "Calling",
            WaitingKind::Reconnecting => "Reconnecting",
        }
    }
}

/// Live-call switches that decide the big headline. Same order as the
/// terminal's `voice_of`: a word is never carried by colour alone.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CallFlags {
    pub muted: bool,
    pub deafened: bool,
    pub ptt: bool,
    pub talk: bool,
    pub transmitting: bool,
}

/// Table words for the big line. The plain [`headline`] stays underneath
/// so the colour still means the same thing it does in the terminal.
pub fn flavor(f: &CallFlags) -> &'static str {
    let talking = f.transmitting && !f.muted;
    let ready = f.ptt && !f.talk && !f.muted;
    if talking {
        "Casting"
    } else if f.muted {
        "Silenced"
    } else if f.deafened {
        "Muffled"
    } else if ready {
        "Ready"
    } else {
        "In the circle"
    }
}

pub fn headline(f: &CallFlags) -> &'static str {
    let talking = f.transmitting && !f.muted;
    let ready = f.ptt && !f.talk && !f.muted;
    if talking {
        "SPEAKING"
    } else if f.muted && f.deafened {
        "SILENT"
    } else if f.muted {
        "MIC OFF"
    } else if f.deafened {
        "SOUND OFF"
    } else if ready {
        "READY"
    } else {
        "LIVE"
    }
}

pub fn mic_word(f: &CallFlags) -> &'static str {
    let talking = f.transmitting && !f.muted;
    let ready = f.ptt && !f.talk && !f.muted;
    if f.muted {
        "MIC OFF"
    } else if ready {
        "MIC READY"
    } else if talking {
        "MIC LIVE"
    } else {
        "MIC OPEN"
    }
}

pub fn sound_word(deafened: bool) -> &'static str {
    if deafened {
        "SOUND OFF"
    } else {
        "SOUND ON"
    }
}

/// Ease a meter toward `target`. Same curve as the terminal level bars.
pub fn glide(shown: f32, target: f32) -> f32 {
    let target = target.clamp(0.0, 1.0);
    let k = if target > shown { 0.55 } else { 0.30 };
    let n = shown + (target - shown) * k;
    if (n - target).abs() < 0.004 {
        target
    } else {
        n
    }
}

pub fn clock(d: Duration) -> String {
    let s = d.as_secs();
    format!("{}:{:02}", s / 60, s % 60)
}

/// One row in the who's-talking list.
#[derive(Clone, Debug, PartialEq)]
pub struct PersonLevel {
    pub name: String,
    pub level: f32,
    pub me: bool,
}

/// Mic level for you, jitter level for everyone else. An empty roster (a
/// 1:1 call before any list arrives) is you plus the one peer.
pub fn people_meters(
    roster: &[(u8, String)],
    levels: &[(u8, f32)],
    my_id: Option<u8>,
    mic: f32,
    fallback_peer: &str,
    speaker: f32,
) -> Vec<PersonLevel> {
    if roster.is_empty() {
        let mut rows = vec![PersonLevel {
            name: "You".into(),
            level: mic,
            me: true,
        }];
        if !fallback_peer.is_empty() {
            rows.push(PersonLevel {
                name: fallback_peer.into(),
                level: speaker,
                me: false,
            });
        }
        return rows;
    }
    let mut rows: Vec<PersonLevel> = roster
        .iter()
        .map(|(id, name)| {
            let me = my_id == Some(*id);
            let level = if me {
                mic
            } else {
                levels
                    .iter()
                    .find(|(i, _)| *i == *id)
                    .map(|(_, level)| *level)
                    .unwrap_or(0.0)
            };
            PersonLevel {
                name: if me { "You".into() } else { name.clone() },
                level,
                me,
            }
        })
        .collect();
    if my_id.is_none() {
        rows.insert(
            0,
            PersonLevel {
                name: "You".into(),
                level: mic,
                me: true,
            },
        );
    }
    rows
}

/// Show a row per person when more than two people are on the line, or when
/// more than one remote voice is metered (a group, even before names land).
pub fn show_people(roster_len: usize, remote_voices: usize) -> bool {
    roster_len > 2 || remote_voices > 1
}

/// One character card on the call screen.
#[derive(Clone, Debug, PartialEq)]
pub struct Face {
    pub name: String,
    pub subtitle: String,
    pub meter: f32,
    pub me: bool,
    pub sigil: u8,
    pub ink: [u8; 3],
}

/// How the local hero is drawn. Portrait and ink are not on the wire.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MeLook {
    pub name: String,
    pub blurb: String,
    pub sigil: u8,
    pub ink: [u8; 3],
}

/// A card we have already parsed from someone on the call.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KnownFace {
    pub name: String,
    pub blurb: String,
    pub sigil: u8,
    pub ink: [u8; 3],
}

/// An incoming file still waiting for a yes or no.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Offer {
    pub leg: u8,
    pub id: u32,
    pub name: String,
    pub size: u64,
}

/// `Alice (3)` is the same person as the card named `Alice`.
pub fn same_person(roster_name: &str, card_name: &str) -> bool {
    let roster = roster_name.trim();
    let card = card_name.trim();
    if card.is_empty() {
        return false;
    }
    if roster.eq_ignore_ascii_case(card) {
        return true;
    }
    let n = card.len();
    if roster.len() > n + 2 && roster.is_char_boundary(n) {
        let (head, tail) = roster.split_at(n);
        if head.eq_ignore_ascii_case(card) && tail.starts_with(" (") && tail.ends_with(')') {
            return true;
        }
    }
    false
}

/// One card per person already on the meter list, including a 1:1 call.
pub fn party_faces(people: &[PersonLevel], known: &[KnownFace], me: &MeLook) -> Vec<Face> {
    people
        .iter()
        .map(|p| {
            if p.me {
                Face {
                    name: if me.name.is_empty() {
                        "You".into()
                    } else {
                        me.name.clone()
                    },
                    subtitle: me.blurb.clone(),
                    meter: p.level,
                    me: true,
                    sigil: me.sigil,
                    ink: me.ink,
                }
            } else if let Some(k) = known.iter().find(|k| same_person(&p.name, &k.name)) {
                Face {
                    name: p.name.clone(),
                    subtitle: k.blurb.clone(),
                    meter: p.level,
                    me: false,
                    sigil: k.sigil,
                    ink: k.ink,
                }
            } else {
                Face {
                    name: p.name.clone(),
                    subtitle: String::new(),
                    meter: p.level,
                    me: false,
                    sigil: sending::hero::mark_for(&p.name),
                    ink: [120, 96, 64],
                }
            }
        })
        .collect()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ThemeChoice {
    Light,
    Dark,
}

impl ThemeChoice {
    fn parse(s: &str) -> Option<Self> {
        match s {
            "light" | "parchment" => Some(ThemeChoice::Light),
            "dark" | "obsidian" => Some(ThemeChoice::Dark),
            _ => None,
        }
    }

    fn as_str(self) -> &'static str {
        match self {
            ThemeChoice::Light => "light",
            ThemeChoice::Dark => "dark",
        }
    }
}

/// Saved next to the identity. The relay itself lives in `relay.txt`, which
/// the terminal app already reads.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GuiSettings {
    /// `None` is the obsidian war-room (the default). `Light` is parchment.
    pub theme: Option<ThemeChoice>,
    pub input: Option<String>,
    pub output: Option<String>,
    pub ptt: bool,
    pub denoise: bool,
    pub echo_cancel: bool,
    /// Bring a quiet microphone up. On unless the file says otherwise.
    pub agc: bool,
    /// Short tones for a roll, a level, and an incoming file. Off until asked.
    pub cues: bool,
    /// Watch a key while another app is in front. Off until asked, because
    /// some systems only allow that read after an extra permission.
    pub global_ptt: bool,
    /// `alt`, `ctrl`, `space`, or `f13`. See [`crate::hotkey::GlobalKey`].
    pub global_key: String,
    /// Folder for accepted files. Empty uses Downloads.
    pub save_dir: Option<String>,
    /// Still the window even when the system allows motion.
    pub calm: bool,
    /// Friends you have shared a table with, newest first, with the Unix
    /// time you last saw them.
    pub recent: Vec<(String, u64)>,
    /// The gear last carried into a quest, by key.
    pub quest_gear: Option<String>,
}

/// How many friends the home page remembers.
pub const RECENT_MAX: usize = 12;

impl Default for GuiSettings {
    fn default() -> Self {
        GuiSettings {
            theme: None,
            input: None,
            output: None,
            // Open mic by default: nothing to learn before the first word.
            ptt: false,
            denoise: true,
            echo_cancel: true,
            agc: true,
            cues: false,
            global_ptt: false,
            global_key: "alt".into(),
            save_dir: None,
            calm: false,
            recent: Vec::new(),
            quest_gear: None,
        }
    }
}

/// Move `name` to the front of the recent list, stamped `now`.
pub fn touch_recent(list: &mut Vec<(String, u64)>, name: &str, now: u64) -> bool {
    let name = name.trim();
    if name.is_empty() || name.contains(char::is_whitespace) {
        return false;
    }
    if list
        .first()
        .is_some_and(|(n, t)| n == name && now.saturating_sub(*t) < 60)
    {
        return false;
    }
    list.retain(|(n, _)| !n.eq_ignore_ascii_case(name));
    list.insert(0, (name.to_string(), now));
    list.truncate(RECENT_MAX);
    true
}

/// "just now", "5 minutes ago", "yesterday", "3 days ago", "2 weeks ago".
pub fn ago(then: u64, now: u64) -> String {
    let s = now.saturating_sub(then);
    let plural = |n: u64, one: &str| {
        if n == 1 {
            format!("1 {one} ago")
        } else {
            format!("{n} {one}s ago")
        }
    };
    match s {
        0..=89 => "just now".into(),
        90..=3_599 => plural(s / 60, "minute"),
        3_600..=86_399 => plural(s / 3_600, "hour"),
        86_400..=172_799 => "yesterday".into(),
        172_800..=1_209_599 => plural(s / 86_400, "day"),
        1_209_600..=5_183_999 => plural(s / 604_800, "week"),
        _ => "a while ago".into(),
    }
}

impl GuiSettings {
    pub fn parse(text: &str) -> Self {
        let mut s = GuiSettings::default();
        for line in text.lines() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let Some((k, v)) = line.split_once('=') else {
                continue;
            };
            let v = v.trim();
            match k.trim() {
                "theme" => s.theme = ThemeChoice::parse(v),
                "input" => s.input = nonempty(v),
                "output" => s.output = nonempty(v),
                "ptt" => s.ptt = flag(v, s.ptt),
                "denoise" => s.denoise = flag(v, s.denoise),
                "echo" => s.echo_cancel = flag(v, s.echo_cancel),
                "agc" => s.agc = flag(v, s.agc),
                "cues" => s.cues = flag(v, s.cues),
                "global_ptt" => s.global_ptt = flag(v, s.global_ptt),
                "global_key" => {
                    if !v.is_empty() {
                        s.global_key = v.to_string();
                    }
                }
                "save_dir" => s.save_dir = nonempty(v),
                "calm" => s.calm = flag(v, s.calm),
                "quest_gear" => {
                    s.quest_gear = nonempty(v).filter(|k| {
                        k.len() <= 32 && k.chars().all(|c| c.is_ascii_lowercase() || c == '-')
                    })
                }
                "recent" => {
                    if let Some((name, when)) = v.rsplit_once(' ') {
                        if let Ok(when) = when.parse::<u64>() {
                            let name = name.trim();
                            if !name.is_empty()
                                && !name.contains(char::is_whitespace)
                                && s.recent.len() < RECENT_MAX
                                && !s.recent.iter().any(|(n, _)| n == name)
                            {
                                s.recent.push((name.to_string(), when));
                            }
                        }
                    }
                }
                _ => {}
            }
        }
        s.recent.sort_by(|a, b| b.1.cmp(&a.1));
        s
    }

    pub fn to_file(&self) -> String {
        let mut out = String::from("# Sending desktop settings\n");
        if let Some(theme) = self.theme {
            out.push_str(&format!("theme={}\n", theme.as_str()));
        }
        if let Some(input) = &self.input {
            out.push_str(&format!("input={input}\n"));
        }
        if let Some(output) = &self.output {
            out.push_str(&format!("output={output}\n"));
        }
        out.push_str(&format!("ptt={}\n", bit(self.ptt)));
        out.push_str(&format!("denoise={}\n", bit(self.denoise)));
        out.push_str(&format!("echo={}\n", bit(self.echo_cancel)));
        out.push_str(&format!("agc={}\n", bit(self.agc)));
        out.push_str(&format!("cues={}\n", bit(self.cues)));
        out.push_str(&format!("global_ptt={}\n", bit(self.global_ptt)));
        out.push_str(&format!("global_key={}\n", self.global_key));
        if let Some(dir) = &self.save_dir {
            out.push_str(&format!("save_dir={dir}\n"));
        }
        out.push_str(&format!("calm={}\n", bit(self.calm)));
        if let Some(key) = &self.quest_gear {
            out.push_str(&format!("quest_gear={key}\n"));
        }
        for (name, when) in &self.recent {
            out.push_str(&format!("recent={name} {when}\n"));
        }
        out
    }
}

fn nonempty(v: &str) -> Option<String> {
    if v.is_empty() {
        None
    } else {
        Some(v.to_string())
    }
}

fn flag(v: &str, default: bool) -> bool {
    match v {
        "1" | "true" | "yes" | "on" => true,
        "0" | "false" | "no" | "off" => false,
        _ => default,
    }
}

fn bit(v: bool) -> u8 {
    if v {
        1
    } else {
        0
    }
}

/// What the peer box holds, after a pasted install message is unwrapped.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FieldKind {
    Empty,
    Name,
    Invite,
}

pub fn field_kind(who: &str) -> FieldKind {
    if who.is_empty() {
        FieldKind::Empty
    } else if who.contains("sending:") || who.contains('@') || who.contains('#') {
        FieldKind::Invite
    } else {
        FieldKind::Name
    }
}

/// Pull a party name or an invite out of whatever was pasted.
pub fn extract_who(raw: &str) -> String {
    let s = raw.trim();
    if s.is_empty() {
        return String::new();
    }
    if let Some(i) = s.find("sending:") {
        let tail = &s[i..];
        let end = tail
            .find(|c: char| c.is_whitespace() || c == '\'' || c == '"')
            .unwrap_or(tail.len());
        return tail[..end].to_string();
    }
    s.strip_prefix("sending join")
        .or_else(|| s.strip_prefix("sending-gui join"))
        .unwrap_or(s)
        .trim()
        .trim_matches(|c| c == '\'' || c == '"')
        .trim()
        .to_string()
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Planned {
    Call(String),
    WaitAll,
    WaitFor(String),
}

pub fn plan(field: &str, call: bool) -> Result<Planned, &'static str> {
    let who = extract_who(field);
    if call {
        if who.is_empty() {
            return Err("Type a name, or paste the join line a friend sent you.");
        }
        return Ok(Planned::Call(who));
    }
    match field_kind(&who) {
        FieldKind::Invite => {
            Err("That is a join line. Press Call to use it, or clear the box and press Wait.")
        }
        FieldKind::Empty => Ok(Planned::WaitAll),
        FieldKind::Name => Ok(Planned::WaitFor(who)),
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RelayEdit {
    Off,
    Host(String),
    Invalid(&'static str),
}

/// Empty, `off`, or `host` (port 7601 if they left it out).
pub fn normalize_relay(raw: &str) -> RelayEdit {
    let s = raw.trim();
    if s.is_empty() || s.eq_ignore_ascii_case("off") || s.eq_ignore_ascii_case("none") {
        return RelayEdit::Off;
    }
    if s.contains([',', '=', ' ', '/']) {
        return RelayEdit::Invalid(
            "Write the relay as host:port, for example relay.example.com:7601.",
        );
    }
    if s.contains(':') {
        RelayEdit::Host(s.to_string())
    } else {
        RelayEdit::Host(format!("{s}:7601"))
    }
}

/// The operating system's light or dark appearance. The window itself
/// defaults to obsidian until someone picks parchment.
pub fn os_prefers_dark() -> bool {
    #[cfg(target_os = "macos")]
    {
        std::process::Command::new("defaults")
            .args(["read", "-g", "AppleInterfaceStyle"])
            .output()
            .ok()
            .filter(|o| o.status.success())
            .is_some_and(|o| {
                String::from_utf8_lossy(&o.stdout)
                    .to_ascii_lowercase()
                    .contains("dark")
            })
    }
    #[cfg(target_os = "windows")]
    {
        // AppsUseLightTheme = 0x0 means dark.
        let out = std::process::Command::new("reg")
            .args([
                "query",
                r"HKCU\Software\Microsoft\Windows\CurrentVersion\Themes\Personalize",
                "/v",
                "AppsUseLightTheme",
            ])
            .output();
        match out {
            Ok(o) if o.status.success() => {
                let s = String::from_utf8_lossy(&o.stdout);
                s.contains("0x0")
            }
            _ => false,
        }
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        if std::env::var("GTK_THEME")
            .ok()
            .is_some_and(|t| t.to_ascii_lowercase().contains("dark"))
        {
            return true;
        }
        let out = std::process::Command::new("gsettings")
            .args(["get", "org.gnome.desktop.interface", "color-scheme"])
            .output();
        match out {
            Ok(o) if o.status.success() => String::from_utf8_lossy(&o.stdout)
                .to_ascii_lowercase()
                .contains("dark"),
            _ => false,
        }
    }
    #[cfg(not(any(unix, windows)))]
    {
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn flags(muted: bool, deafened: bool, ptt: bool, talk: bool, transmitting: bool) -> CallFlags {
        CallFlags {
            muted,
            deafened,
            ptt,
            talk,
            transmitting,
        }
    }

    #[test]
    fn headlines_match_the_terminal_words() {
        assert_eq!(headline(&flags(false, false, true, true, true)), "SPEAKING");
        assert_eq!(headline(&flags(true, true, true, false, false)), "SILENT");
        assert_eq!(
            headline(&flags(true, false, false, false, false)),
            "MIC OFF"
        );
        assert_eq!(
            headline(&flags(false, true, false, false, false)),
            "SOUND OFF"
        );
        assert_eq!(headline(&flags(false, false, true, false, false)), "READY");
        assert_eq!(headline(&flags(false, false, false, false, false)), "LIVE");
        assert_eq!(flavor(&flags(false, false, true, true, true)), "Casting");
        assert_eq!(flavor(&flags(true, false, true, false, false)), "Silenced");
        assert_eq!(flavor(&flags(false, true, false, false, false)), "Muffled");
        assert_eq!(flavor(&flags(false, false, true, false, false)), "Ready");
        assert_eq!(
            flavor(&flags(false, false, false, false, false)),
            "In the circle"
        );
        assert_eq!(WaitingKind::Attuning.flavor(), "Attuning");
        // Mute wins over a stale "transmitting" flag.
        assert_eq!(headline(&flags(true, false, true, true, true)), "MIC OFF");
        assert_eq!(
            mic_word(&flags(false, false, true, false, false)),
            "MIC READY"
        );
        assert_eq!(mic_word(&flags(false, false, true, true, true)), "MIC LIVE");
        assert_eq!(
            mic_word(&flags(false, false, false, false, false)),
            "MIC OPEN"
        );
        assert_eq!(sound_word(true), "SOUND OFF");
        assert_eq!(sound_word(false), "SOUND ON");
    }

    #[test]
    fn glide_eases_toward_the_level() {
        let up = glide(0.0, 1.0);
        assert!(up > 0.4 && up < 0.7, "{up}");
        let down = glide(1.0, 0.0);
        assert!(down > 0.6 && down < 0.8, "{down}");
        assert_eq!(glide(0.5, 0.502), 0.502);
        assert_eq!(glide(0.2, 2.0), glide(0.2, 1.0));
    }

    #[test]
    fn clock_is_minutes_and_seconds() {
        assert_eq!(clock(Duration::from_secs(0)), "0:00");
        assert_eq!(clock(Duration::from_secs(75)), "1:15");
    }

    #[test]
    fn people_meters_cover_a_pair_and_a_group() {
        let pair = people_meters(&[], &[], None, 0.4, "Ada", 0.2);
        assert_eq!(pair.len(), 2);
        assert!(pair[0].me);
        assert_eq!(pair[0].level, 0.4);
        assert_eq!(pair[1].name, "Ada");
        assert!(!show_people(0, 1));

        let roster = vec![(0, "You".into()), (1, "Ada".into()), (2, "Bea".into())];
        let levels = vec![(1, 0.5), (2, 0.1)];
        let rows = people_meters(&roster, &levels, Some(0), 0.8, "", 0.0);
        assert_eq!(rows.len(), 3);
        assert_eq!(rows[0].name, "You");
        assert_eq!(rows[0].level, 0.8);
        assert_eq!(rows[1].level, 0.5);
        assert_eq!(rows[2].name, "Bea");
        assert!(show_people(3, 2));
    }

    #[test]
    fn settings_roundtrip_and_ignore_junk() {
        let s = GuiSettings {
            theme: Some(ThemeChoice::Dark),
            input: Some("Built-in Mic".into()),
            output: None,
            ptt: false,
            denoise: true,
            echo_cancel: false,
            agc: false,
            cues: true,
            global_ptt: true,
            global_key: "f13".into(),
            save_dir: Some("/tmp/sending".into()),
            calm: true,
            recent: vec![
                ("Mira".into(), 1_700_000_500),
                ("Torin".into(), 1_700_000_000),
            ],
            quest_gear: Some("oak-staff".into()),
        };
        let back = GuiSettings::parse(&s.to_file());
        assert_eq!(back, s);
        let loose = GuiSettings::parse("# hi\nnope\ntheme=light\ninput=\nptt=yes\necho=off\n");
        assert_eq!(loose.theme, Some(ThemeChoice::Light));
        assert_eq!(
            GuiSettings::parse("theme=obsidian\n").theme,
            Some(ThemeChoice::Dark)
        );
        assert_eq!(
            GuiSettings::parse("theme=parchment\n").theme,
            Some(ThemeChoice::Light)
        );
        assert_eq!(loose.input, None);
        assert!(loose.ptt);
        assert!(!loose.echo_cancel);
        assert!(loose.denoise);
        assert!(loose.agc);
        assert!(!loose.cues);
        assert!(!loose.global_ptt);
        assert_eq!(loose.global_key, "alt");
        assert!(!loose.calm);
        assert!(loose.recent.is_empty());
        assert_eq!(loose.quest_gear, None);
        assert_eq!(GuiSettings::parse("quest_gear=Bad Key!\n").quest_gear, None);
        assert_eq!(
            GuiSettings::parse("quest_gear=thieves-tools\n")
                .quest_gear
                .as_deref(),
            Some("thieves-tools")
        );
    }

    #[test]
    fn a_fresh_install_talks_with_an_open_mic_but_old_files_keep_their_choice() {
        assert!(!GuiSettings::default().ptt);
        assert!(!GuiSettings::parse("").ptt);
        assert!(GuiSettings::parse("ptt=1\n").ptt);
    }

    #[test]
    fn recent_friends_are_newest_first_and_capped() {
        let parsed = GuiSettings::parse(
            "recent=Torin 100\nrecent=Mira 300\nrecent=bad name 200\nrecent=Mira 50\nrecent=Orrin x\n",
        );
        assert_eq!(
            parsed.recent,
            vec![("Mira".to_string(), 300), ("Torin".to_string(), 100)]
        );

        let mut list = Vec::new();
        assert!(touch_recent(&mut list, "Mira", 1_000));
        assert!(touch_recent(&mut list, "Torin", 1_100));
        assert!(touch_recent(&mut list, "mira", 1_200));
        assert_eq!(list[0], ("mira".to_string(), 1_200));
        assert_eq!(list.len(), 2);
        // Seen again within a minute: nothing to save.
        assert!(!touch_recent(&mut list, "mira", 1_230));
        assert!(!touch_recent(&mut list, "two words", 1_300));
        assert!(!touch_recent(&mut list, "", 1_300));
        for i in 0..20 {
            touch_recent(&mut list, &format!("f{i}"), 2_000 + i);
        }
        assert_eq!(list.len(), RECENT_MAX);
        assert_eq!(list[0].0, "f19");
    }

    #[test]
    fn ago_reads_like_a_person() {
        let now = 10_000_000;
        assert_eq!(ago(now, now), "just now");
        assert_eq!(ago(now - 60, now), "just now");
        assert_eq!(ago(now - 120, now), "2 minutes ago");
        assert_eq!(ago(now - 3_600, now), "1 hour ago");
        assert_eq!(ago(now - 90_000, now), "yesterday");
        assert_eq!(ago(now - 3 * 86_400, now), "3 days ago");
        assert_eq!(ago(now - 15 * 86_400, now), "2 weeks ago");
        assert_eq!(ago(now - 90 * 86_400, now), "a while ago");
        // A clock that went backwards is still "just now".
        assert_eq!(ago(now + 50, now), "just now");
    }

    #[test]
    fn faces_follow_the_roster_and_match_a_suffixed_name() {
        assert!(same_person("Alice (3)", "Alice"));
        assert!(same_person("alice", "Alice"));
        assert!(!same_person("Alicia", "Ali"));
        let people = vec![
            PersonLevel {
                name: "You".into(),
                level: 0.4,
                me: true,
            },
            PersonLevel {
                name: "Alice (2)".into(),
                level: 0.7,
                me: false,
            },
        ];
        let known = vec![KnownFace {
            name: "Alice".into(),
            blurb: "Elf Bard 1 (Rhymer)".into(),
            sigil: 3,
            ink: [1, 2, 3],
        }];
        let me = MeLook {
            name: "Thalia".into(),
            blurb: "Human Wizard 1 (Adept)".into(),
            sigil: 9,
            ink: [9, 8, 7],
        };
        let faces = party_faces(&people, &known, &me);
        assert_eq!(faces[0].name, "Thalia");
        assert_eq!(faces[0].sigil, 9);
        assert_eq!(faces[1].subtitle, "Elf Bard 1 (Rhymer)");
        assert_eq!(faces[1].ink, [1, 2, 3]);
        assert!((faces[1].meter - 0.7).abs() < f32::EPSILON);
    }

    #[test]
    fn extract_and_plan_a_name_or_a_pasted_invite() {
        assert_eq!(extract_who("  Ada  "), "Ada");
        assert_eq!(
            extract_who("sending join 'sending:abcd@10.0.0.2:7600#zzzz'"),
            "sending:abcd@10.0.0.2:7600#zzzz"
        );
        let pasted = "1) Install\n2) Join me:\n   sending join 'sending:abcd@10.0.0.2:7600#zzzz'\n";
        assert_eq!(extract_who(pasted), "sending:abcd@10.0.0.2:7600#zzzz");
        assert_eq!(
            plan("", true),
            Err("Type a name, or paste the join line a friend sent you.")
        );
        assert_eq!(plan("Ada", true), Ok(Planned::Call("Ada".into())));
        assert_eq!(plan("", false), Ok(Planned::WaitAll));
        assert_eq!(plan("Ada", false), Ok(Planned::WaitFor("Ada".into())));
        assert!(plan("sending:abcd@10.0.0.2:7600", false).is_err());
        assert!(matches!(
            plan("sending:abcd@10.0.0.2:7600", true),
            Ok(Planned::Call(_))
        ));
    }

    #[test]
    fn relay_field_normalizes() {
        assert_eq!(normalize_relay("  "), RelayEdit::Off);
        assert_eq!(normalize_relay("off"), RelayEdit::Off);
        assert_eq!(
            normalize_relay("relay.example.com"),
            RelayEdit::Host("relay.example.com:7601".into())
        );
        assert_eq!(
            normalize_relay("relay.example.com:7601"),
            RelayEdit::Host("relay.example.com:7601".into())
        );
        assert!(matches!(normalize_relay("a,b"), RelayEdit::Invalid(_)));
    }
}
