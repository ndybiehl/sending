//! The road from the home page into a call, with no window: what a paste
//! means, what the share line says, and where each button leads.

use crate::session::JobIntent;
use crate::state::{extract_who, Screen};
use sending::hero;
use sending_proto::identity::{Invite, PublicId};

/// Pages that sit in front of the home page while no call is up.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Page {
    Home,
    Character,
    Settings,
}

/// Where a click leads.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Go {
    /// Open the door for anyone holding one of your invites, or a friend.
    Host,
    /// Call a friend by name, or use an invite someone sent.
    Join(String),
}

impl Go {
    pub fn intent(&self) -> JobIntent {
        match self {
            Go::Host => JobIntent::Wait { only: None },
            Go::Join(who) => JobIntent::Call { who: who.clone() },
        }
    }
}

/// What a paste turned out to hold.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Pasted {
    /// No invite anywhere in it.
    Nothing,
    /// A friend's invite. `from` is the name on the share line, if any.
    Invite { code: String, from: Option<String> },
    /// One of the invites this computer made.
    Own,
    /// Starts like an invite but does not parse.
    Torn,
}

const SHARE_MIDDLE: &str = " invites you to a Sending party: ";

/// The one line "Start a party" copies. Everything after the colon is the
/// invite, so the terminal app and an older window both read it too.
pub fn share_line(host: &str, code: &str) -> String {
    let host = hero::clean_name(host);
    let host = if host.is_empty() {
        "A friend".to_string()
    } else {
        host
    };
    format!("{host}{SHARE_MIDDLE}{code}")
}

fn inviter(text: &str) -> Option<String> {
    let at = text.find(SHARE_MIDDLE)?;
    let head = text[..at].lines().last()?.trim();
    let name = hero::clean_name(head);
    (!name.is_empty() && name != "A friend").then_some(name)
}

/// Read whatever was pasted or dropped on the window.
pub fn read_paste(text: &str, me: Option<&PublicId>) -> Pasted {
    if !text.contains("sending:") {
        return Pasted::Nothing;
    }
    let code = normalize_link(&extract_who(text));
    match Invite::parse(&code) {
        Ok(invite) if me == Some(&invite.id) => Pasted::Own,
        Ok(_) => Pasted::Invite {
            code,
            from: inviter(text),
        },
        Err(_) => Pasted::Torn,
    }
}

/// `sending:` links as a desktop hands them over: possibly written
/// `sending://`, possibly with `#` and `@` percent-escaped.
pub fn normalize_link(raw: &str) -> String {
    let s = raw.trim();
    let s = match s.strip_prefix("sending://") {
        Some(rest) => format!("sending:{}", rest.trim_end_matches('/')),
        None => s.to_string(),
    };
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            let hex = |b: u8| (b as char).to_digit(16);
            if let (Some(hi), Some(lo)) = (hex(bytes[i + 1]), hex(bytes[i + 2])) {
                let v = (hi * 16 + lo) as u8;
                if v.is_ascii_graphic() {
                    out.push(v);
                    i += 3;
                    continue;
                }
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// The first command-line argument that is a `sending:` link, as a desktop
/// URL handler passes it.
pub fn link_from_args(args: impl IntoIterator<Item = String>) -> Option<String> {
    args.into_iter()
        .find(|a| a.trim().starts_with("sending:"))
        .map(|a| normalize_link(&a))
}

/// An invite waiting for one more click.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Prompt {
    pub code: String,
    pub from: Option<String>,
}

impl Prompt {
    pub fn title(&self) -> String {
        match &self.from {
            Some(name) => format!("{name} invited you"),
            None => "You've been invited".into(),
        }
    }
}

/// What the person sees next after a paste with nothing joinable in it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PasteMiss {
    Empty,
    Own,
    Torn,
}

impl PasteMiss {
    pub fn words(self) -> &'static str {
        match self {
            PasteMiss::Empty => {
                "No invite on the clipboard. Copy the line your friend sent, then paste again."
            }
            PasteMiss::Own => "That's your own invite. Send it to a friend instead.",
            PasteMiss::Torn => "That invite looks torn. Ask your friend for a fresh one.",
        }
    }
}

/// Home-page state that decides the next call.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Flow {
    pub page: Page,
    pub prompt: Option<Prompt>,
    pub last: Option<Go>,
    /// True once the current attempt reached a live call.
    pub went_live: bool,
}

impl Default for Flow {
    fn default() -> Self {
        Flow {
            page: Page::Home,
            prompt: None,
            last: None,
            went_live: false,
        }
    }
}

impl Flow {
    fn go(&mut self, go: Go) -> Go {
        self.page = Page::Home;
        self.prompt = None;
        self.went_live = false;
        self.last = Some(go.clone());
        go
    }

    pub fn start_party(&mut self) -> Go {
        self.go(Go::Host)
    }

    pub fn join_friend(&mut self, name: &str) -> Go {
        self.go(Go::Join(name.to_string()))
    }

    /// A paste anywhere on the home page. A quiet paste (Ctrl+V with no
    /// invite in it) is ignored; a click on "Paste invite" says why.
    pub fn paste(&mut self, text: &str, me: Option<&PublicId>, asked: bool) -> Option<PasteMiss> {
        match read_paste(text, me) {
            Pasted::Invite { code, from } => {
                self.page = Page::Home;
                self.prompt = Some(Prompt { code, from });
                None
            }
            Pasted::Own => Some(PasteMiss::Own),
            Pasted::Torn => Some(PasteMiss::Torn),
            Pasted::Nothing if asked => Some(PasteMiss::Empty),
            Pasted::Nothing => None,
        }
    }

    /// "Join party" on the invite card.
    pub fn accept_prompt(&mut self) -> Option<Go> {
        let prompt = self.prompt.take()?;
        Some(self.go(Go::Join(prompt.code)))
    }

    pub fn dismiss_prompt(&mut self) {
        self.prompt = None;
    }

    pub fn saw(&mut self, screen: Screen) {
        if screen == Screen::Live {
            self.went_live = true;
        }
    }

    /// A call that never connected can be tried again as it was. One that
    /// did has spent its invite, and the friend is on the home list now.
    pub fn retry(&self) -> Option<Go> {
        if self.went_live {
            None
        } else {
            self.last.clone()
        }
    }
}

/// One row on the home page's party list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Friend {
    pub name: String,
    pub seen: Option<u64>,
}

/// Friends you've played with recently first, newest at the top; then the
/// rest of the party list in alphabetical order.
pub fn friends(contacts: &[String], recent: &[(String, u64)]) -> Vec<Friend> {
    let mut out: Vec<Friend> = recent
        .iter()
        .filter(|(n, _)| contacts.iter().any(|c| c == n))
        .map(|(n, t)| Friend {
            name: n.clone(),
            seen: Some(*t),
        })
        .collect();
    out.sort_by(|a, b| b.seen.cmp(&a.seen));
    let mut rest: Vec<&String> = contacts
        .iter()
        .filter(|c| !out.iter().any(|f| &f.name == *c))
        .collect();
    rest.sort_by_key(|c| c.to_lowercase());
    out.extend(rest.into_iter().map(|n| Friend {
        name: n.clone(),
        seen: None,
    }));
    out
}

/// A hero name for someone who never opened the character screen.
pub fn default_name(login: Option<&str>) -> String {
    let word: String = login
        .unwrap_or("")
        .split(|c: char| !c.is_alphanumeric())
        .find(|w| !w.is_empty())
        .unwrap_or("")
        .chars()
        .take(16)
        .collect();
    let generic = [
        "root",
        "user",
        "admin",
        "administrator",
        "owner",
        "guest",
        "ubuntu",
        "pi",
    ];
    if word.is_empty() || generic.contains(&word.to_lowercase().as_str()) {
        return "Wanderer".into();
    }
    let mut chars = word.chars();
    let first = chars
        .next()
        .map(|c| c.to_uppercase().collect::<String>())
        .unwrap_or_default();
    let name = hero::clean_name(&format!("{first}{}", chars.as_str().to_lowercase()));
    if name.is_empty() {
        "Wanderer".into()
    } else {
        name
    }
}

/// Columns and card size for `n` portraits in a `w` by `h` stage. Picks the
/// layout that gives each card the most room at a portrait aspect.
pub fn party_grid(n: usize, w: f32, h: f32, gap: f32) -> (usize, [f32; 2]) {
    let n = n.max(1);
    let aspect = 1.18;
    let mut best = (1, [0.0f32, 0.0f32]);
    let mut best_area = -1.0f32;
    for cols in 1..=n {
        let rows = n.div_ceil(cols);
        let cw = (w - gap * (cols as f32 - 1.0)) / cols as f32;
        let ch = (h - gap * (rows as f32 - 1.0)) / rows as f32;
        if cw <= 0.0 || ch <= 0.0 {
            continue;
        }
        let card_w = cw.min(ch / aspect).min(330.0);
        let card_h = (card_w * aspect).min(ch);
        let area = card_w * card_h;
        if area > best_area + 1.0 {
            best_area = area;
            best = (cols, [card_w, card_h]);
        }
    }
    best
}

#[cfg(test)]
mod tests {
    use super::*;
    use sending_proto::identity::Identity;

    fn invite_for(id: &Identity) -> String {
        Invite {
            id: id.public,
            addr: Some("192.168.1.20:7600".into()),
            token: Some([7u8; 16]),
        }
        .encode()
    }

    #[test]
    fn a_share_line_carries_the_name_and_still_parses_as_an_invite() {
        let host = Identity::generate();
        let code = invite_for(&host);
        let line = share_line("Thalia", &code);
        assert_eq!(
            line,
            format!("Thalia invites you to a Sending party: {code}")
        );
        assert_eq!(extract_who(&line), code);
        assert!(share_line("  ", &code).starts_with("A friend invites you"));

        let me = Identity::generate();
        assert_eq!(
            read_paste(&line, Some(&me.public)),
            Pasted::Invite {
                code: code.clone(),
                from: Some("Thalia".into())
            }
        );
        // The same invite in a longer message, or bare, still joins.
        let chatty = format!("hey!\n{line}\nsee you there");
        assert!(matches!(
            read_paste(&chatty, None),
            Pasted::Invite { from: Some(_), .. }
        ));
        assert_eq!(
            read_paste(&code, None),
            Pasted::Invite {
                code: code.clone(),
                from: None
            }
        );
        // The older install message still works.
        let old = format!("1) Install\n2) sending join '{code}'\n");
        assert!(matches!(
            read_paste(&old, None),
            Pasted::Invite { from: None, .. }
        ));
    }

    #[test]
    fn a_paste_with_no_invite_your_own_invite_or_a_torn_one_is_named() {
        let me = Identity::generate();
        assert_eq!(read_paste("just some text", None), Pasted::Nothing);
        assert_eq!(read_paste("", None), Pasted::Nothing);
        assert_eq!(read_paste(&invite_for(&me), Some(&me.public)), Pasted::Own);
        assert_eq!(
            read_paste("sending:not-a-key@1.2.3.4:7600", None),
            Pasted::Torn
        );
    }

    #[test]
    fn desktop_links_are_unescaped() {
        let host = Identity::generate();
        let code = invite_for(&host);
        let escaped = code.replace('#', "%23").replace('@', "%40");
        assert_eq!(normalize_link(&escaped), code);
        let slashed = code.replacen("sending:", "sending://", 1);
        assert_eq!(normalize_link(&slashed), code);
        assert_eq!(normalize_link("100%"), "100%");
        assert_eq!(normalize_link("%zz"), "%zz");
        let args = vec!["sending-gui".to_string(), "--verbose".into(), escaped];
        assert_eq!(link_from_args(args), Some(code));
        assert_eq!(
            link_from_args(vec!["--shots".to_string(), "x".into()]),
            None
        );
    }

    #[test]
    fn home_to_call_in_two_clicks() {
        let host = Identity::generate();
        let me = Identity::generate();
        let line = share_line("Mira", &invite_for(&host));

        // A friend: paste (one), then Join party (two).
        let mut flow = Flow {
            page: Page::Settings,
            ..Flow::default()
        };
        assert_eq!(flow.paste(&line, Some(&me.public), false), None);
        assert_eq!(flow.page, Page::Home);
        assert_eq!(flow.prompt.as_ref().unwrap().title(), "Mira invited you");
        let go = flow.accept_prompt().unwrap();
        assert_eq!(
            go.intent(),
            JobIntent::Call {
                who: invite_for(&host)
            }
        );
        assert!(flow.prompt.is_none());
        assert_eq!(flow.accept_prompt(), None);

        // A call that never connected can be retried as it was.
        assert_eq!(flow.retry(), Some(go.clone()));
        flow.saw(Screen::Waiting);
        assert_eq!(flow.retry(), Some(go));
        flow.saw(Screen::Live);
        assert_eq!(flow.retry(), None);

        // The host: one click opens the party for anyone with the invite.
        let mut flow = Flow::default();
        assert_eq!(flow.start_party().intent(), JobIntent::Wait { only: None });
        assert_eq!(flow.retry(), Some(Go::Host));

        // A known friend: one click.
        assert_eq!(
            flow.join_friend("Torin").intent(),
            JobIntent::Call {
                who: "Torin".into()
            }
        );
    }

    #[test]
    fn a_quiet_paste_is_ignored_but_a_click_explains() {
        let me = Identity::generate();
        let mut flow = Flow::default();
        assert_eq!(flow.paste("hello", None, false), None);
        assert_eq!(flow.paste("hello", None, true), Some(PasteMiss::Empty));
        assert_eq!(
            flow.paste(&invite_for(&me), Some(&me.public), false),
            Some(PasteMiss::Own)
        );
        assert!(flow.prompt.is_none());
        assert!(PasteMiss::Torn.words().contains("fresh"));
    }

    #[test]
    fn friends_list_puts_recent_tables_first() {
        let contacts: Vec<String> = ["torin", "Ada", "mira", "Bea"]
            .iter()
            .map(|s| s.to_string())
            .collect();
        let recent = vec![
            ("mira".to_string(), 500),
            ("gone".to_string(), 900),
            ("torin".to_string(), 700),
        ];
        let rows = friends(&contacts, &recent);
        let names: Vec<&str> = rows.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(names, ["torin", "mira", "Ada", "Bea"]);
        assert_eq!(rows[0].seen, Some(700));
        assert_eq!(rows[2].seen, None);
        assert!(friends(&[], &recent).is_empty());
    }

    #[test]
    fn a_default_name_comes_from_the_login() {
        assert_eq!(default_name(Some("thalia")), "Thalia");
        assert_eq!(default_name(Some("MIRA.storm")), "Mira");
        assert_eq!(default_name(Some("root")), "Wanderer");
        assert_eq!(default_name(Some("")), "Wanderer");
        assert_eq!(default_name(None), "Wanderer");
        assert_eq!(default_name(Some("__")), "Wanderer");
    }

    #[test]
    fn the_party_grid_fills_the_stage() {
        let (cols, size) = party_grid(1, 1100.0, 480.0, 16.0);
        assert_eq!(cols, 1);
        assert!(size[0] <= 330.0 && size[1] <= 480.0);

        let (cols, _) = party_grid(4, 1100.0, 480.0, 16.0);
        assert_eq!(cols, 4);
        // A narrow window stacks a big party into rows.
        let (cols, size) = party_grid(6, 620.0, 420.0, 12.0);
        assert!(cols == 3, "{cols}");
        assert!(size[1] * 2.0 + 12.0 <= 420.0 + 0.1);
        for n in 1..=8 {
            let (cols, size) = party_grid(n, 860.0, 380.0, 14.0);
            let rows = n.div_ceil(cols);
            assert!(cols as f32 * size[0] + (cols as f32 - 1.0) * 14.0 <= 860.0 + 0.1);
            assert!(rows as f32 * size[1] + (rows as f32 - 1.0) * 14.0 <= 380.0 + 0.1);
        }
    }
}
