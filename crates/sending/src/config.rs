//! On-disk state: your identity key, your contacts, and your character
//! sheet. Nothing else is stored (no call history, no logs).

use anyhow::{bail, Context, Result};
use sending_proto::identity::{Identity, Invite, JoinToken};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// How long an unused join code keeps working.
pub const JOIN_CODE_TTL: Duration = Duration::from_secs(7 * 24 * 3600);

fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn decode_hex16(s: &str) -> Option<JoinToken> {
    if s.len() != 32 {
        return None;
    }
    let mut t = [0u8; 16];
    for (i, b) in t.iter_mut().enumerate() {
        *b = u8::from_str_radix(s.get(2 * i..2 * i + 2)?, 16).ok()?;
    }
    Some(t)
}

pub struct Home {
    pub dir: PathBuf,
}

#[derive(Clone, Debug)]
pub struct Contact {
    pub name: String,
    pub invite: Invite,
}

/// Write a file only you can read (mode 600 on Unix), atomically: the new
/// contents go to a temporary file that is flushed to disk and then renamed
/// over the old one, so a crash or full disk never leaves a half-written
/// identity, party list or join-code file behind.
pub fn write_private(path: &Path, contents: &str) -> Result<()> {
    let name = path
        .file_name()
        .with_context(|| format!("{} is not a file path", path.display()))?;
    let tmp = path.with_file_name(format!(
        ".{}.{}.tmp",
        name.to_string_lossy(),
        std::process::id()
    ));
    let mut opts = fs::OpenOptions::new();
    opts.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let write = || -> std::io::Result<()> {
        let mut f = opts.open(&tmp)?;
        // `mode` only applies when the file is created; a leftover temporary
        // file could have looser permissions.
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            f.set_permissions(fs::Permissions::from_mode(0o600))?;
        }
        f.write_all(contents.as_bytes())?;
        f.sync_all()?;
        fs::rename(&tmp, path)
    };
    write().map_err(|e| {
        let _ = fs::remove_file(&tmp);
        anyhow::Error::new(e).context(format!("writing {}", path.display()))
    })
}

/// Can `name` be a party member's name? One word of letters, digits, `-`,
/// `_`, `.` or `'` (no spaces or `#`, which would break `contacts.txt`).
pub fn valid_contact_name(name: &str) -> bool {
    !name.is_empty()
        && name.chars().count() <= 32
        && name
            .chars()
            .all(|c| c.is_alphanumeric() || "-_.'".contains(c))
}

impl Home {
    pub fn new(dir: Option<PathBuf>) -> Result<Self> {
        let (dir, ours) = match dir {
            Some(d) => (d, false),
            None => (
                dirs::config_dir()
                    .context("no config directory on this system")?
                    .join(crate::APP_NAME),
                true,
            ),
        };
        let existed = dir.is_dir();
        fs::create_dir_all(&dir)?;
        // Owner-only: our own config folder always, a `--home` folder only if
        // we just made it. (`--home ~` or `--home /tmp` must not change the
        // permissions of a folder that was already there; the key files in
        // it are mode 600 anyway.)
        #[cfg(unix)]
        if ours || !existed {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&dir, fs::Permissions::from_mode(0o700))?;
        }
        Ok(Home { dir })
    }

    fn identity_path(&self) -> PathBuf {
        self.dir.join("identity.key")
    }

    /// Your character sheet (name, ancestry, class, rolls, XP).
    pub fn sheet_path(&self) -> PathBuf {
        self.dir.join("character.txt")
    }

    fn contacts_path(&self) -> PathBuf {
        self.dir.join("contacts.txt")
    }

    /// Load the identity, creating one on first run. Returns (identity, created).
    /// Fails if the identity is passphrase-protected; use [`Home::identity_with`].
    pub fn identity(&self) -> Result<(Identity, bool)> {
        self.identity_with(&mut |_| bail!("your identity is protected by a passphrase"))
    }

    /// Like [`Home::identity`], asking `ask` for the passphrase (up to three
    /// tries) if the key file is sealed.
    pub fn identity_with(
        &self,
        ask: &mut dyn FnMut(&str) -> Result<zeroize::Zeroizing<String>>,
    ) -> Result<(Identity, bool)> {
        let p = self.identity_path();
        if p.exists() {
            // Copied in with loose permissions (a restore, `cp` from
            // elsewhere)? Make it owner-only again before using it.
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                if fs::metadata(&p)?.permissions().mode() & 0o077 != 0 {
                    fs::set_permissions(&p, fs::Permissions::from_mode(0o600))?;
                }
            }
            let s = zeroize::Zeroizing::new(fs::read_to_string(&p)?);
            if crate::keyfile::is_sealed(&s) {
                let mut prompt = "Passphrase for your Sending identity: ";
                for _ in 0..3 {
                    let pass = ask(prompt)?;
                    match crate::keyfile::open(&s, &pass) {
                        Ok(id) => return Ok((id, false)),
                        Err(crate::keyfile::OpenError::WrongPassphrase) => {
                            prompt = "Wrong passphrase, try again: ";
                        }
                        Err(e) => return Err(e.into()),
                    }
                }
                bail!("wrong passphrase");
            }
            let id = Identity::from_file_string(&s).context("identity.key is corrupt")?;
            return Ok((id, false));
        }
        let id = Identity::generate();
        write_private(
            &p,
            &zeroize::Zeroizing::new(format!("{}\n", id.to_file_string())),
        )?;
        Ok((id, true))
    }

    /// Is `identity.key` protected by a passphrase?
    pub fn identity_is_sealed(&self) -> Result<bool> {
        let p = self.identity_path();
        Ok(p.exists() && crate::keyfile::is_sealed(&fs::read_to_string(&p)?))
    }

    /// Rewrite `identity.key`, sealed with `pass`, or plain if `None`. The
    /// new file replaces the old one atomically, so a crash can't lose it.
    pub fn set_passphrase(&self, id: &Identity, pass: Option<&str>) -> Result<()> {
        let body = zeroize::Zeroizing::new(match pass {
            Some(p) => crate::keyfile::seal(id, p)?,
            None => format!("{}\n", id.to_file_string()),
        });
        write_private(&self.identity_path(), &body)
    }

    pub fn contacts(&self) -> Result<Vec<Contact>> {
        let p = self.contacts_path();
        if !p.exists() {
            return Ok(Vec::new());
        }
        let mut out = Vec::new();
        for (n, line) in fs::read_to_string(&p)?.lines().enumerate() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let Some((name, inv)) = line.split_once(char::is_whitespace) else {
                bail!("contacts.txt line {}: expected `name invite`", n + 1);
            };
            let invite = Invite::parse(inv.trim())
                .with_context(|| format!("contacts.txt line {}", n + 1))?;
            out.push(Contact {
                name: name.to_string(),
                invite,
            });
        }
        Ok(out)
    }

    pub fn save_contact(&self, c: Contact) -> Result<()> {
        if !valid_contact_name(&c.name) {
            bail!("a name is one word of letters, digits, - _ . or ' (at most 32)");
        }
        let mut all = self.contacts()?;
        all.retain(|x| x.name != c.name);
        all.push(c);
        let mut s = String::from("# name  invite\n");
        for c in &all {
            s.push_str(&format!(
                "{} {}\n",
                c.name,
                c.invite.without_token().encode()
            ));
        }
        write_private(&self.contacts_path(), &s)
    }

    fn relay_path(&self) -> PathBuf {
        self.dir.join("relay.txt")
    }

    /// Your own relay (`host:port`), used for every call and put in your
    /// invites so friends can reach you through it.
    pub fn default_relay(&self) -> Result<Option<String>> {
        let p = self.relay_path();
        if !p.exists() {
            return Ok(None);
        }
        Ok(fs::read_to_string(p)?
            .lines()
            .map(str::trim)
            .find(|l| !l.is_empty() && !l.starts_with('#'))
            .map(str::to_string))
    }

    pub fn set_default_relay(&self, relay: Option<&str>) -> Result<()> {
        match relay {
            Some(r) => {
                // It goes into invites as `relay=<r>`, so it must pass the
                // same check friends apply to an invite.
                if r.contains(',')
                    || r.contains('=')
                    || !sending_proto::identity::valid_addr_list(r)
                {
                    bail!("a relay is written host:port, e.g. relay.example.com:7601");
                }
                write_private(&self.relay_path(), &format!("{r}\n"))
            }
            None => {
                let _ = fs::remove_file(self.relay_path());
                Ok(())
            }
        }
    }

    fn ptt_key_path(&self) -> PathBuf {
        self.dir.join("ptt-key.txt")
    }

    /// Your push-to-talk key name (see `tui::parse_key`), if you chose one.
    pub fn ptt_key(&self) -> Option<String> {
        fs::read_to_string(self.ptt_key_path())
            .ok()
            .map(|s| s.trim_end_matches(['\n', '\r']).to_string())
            .filter(|s| !s.is_empty())
    }

    pub fn set_ptt_key(&self, name: &str) -> Result<()> {
        write_private(&self.ptt_key_path(), &format!("{name}\n"))
    }

    fn join_codes_path(&self) -> PathBuf {
        self.dir.join("join-codes.txt")
    }

    /// Issue a one-time join code. It stays valid until used or
    /// `JOIN_CODE_TTL` passes. Stored mode 600 next to your identity.
    pub fn new_join_token(&self) -> Result<JoinToken> {
        let mut t = [0u8; 16];
        getrandom::fill(&mut t).map_err(|e| anyhow::anyhow!("random: {e}"))?;
        let mut all = self.join_token_entries()?;
        all.push((t, now_secs()));
        self.write_join_tokens(&all)?;
        Ok(t)
    }

    /// Join codes that are still valid.
    pub fn join_tokens(&self) -> Result<Vec<JoinToken>> {
        Ok(self
            .join_token_entries()?
            .into_iter()
            .map(|(t, _)| t)
            .collect())
    }

    /// Mark a join code as used: it never works again.
    pub fn use_join_token(&self, t: &JoinToken) -> Result<()> {
        let mut all = self.join_token_entries()?;
        all.retain(|(k, _)| k != t);
        self.write_join_tokens(&all)
    }

    fn join_token_entries(&self) -> Result<Vec<(JoinToken, u64)>> {
        let p = self.join_codes_path();
        if !p.exists() {
            return Ok(Vec::new());
        }
        let now = now_secs();
        let mut out = Vec::new();
        for line in fs::read_to_string(&p)?.lines() {
            let mut it = line.split_whitespace();
            let (Some(hex), Some(at)) = (it.next(), it.next()) else {
                continue;
            };
            let (Some(t), Ok(at)) = (decode_hex16(hex), at.parse::<u64>()) else {
                continue;
            };
            if now.saturating_sub(at) < JOIN_CODE_TTL.as_secs() {
                out.push((t, at));
            }
        }
        Ok(out)
    }

    fn write_join_tokens(&self, all: &[(JoinToken, u64)]) -> Result<()> {
        let mut s = String::from("# one-time join codes you have issued: code unix-time\n");
        for (t, at) in all {
            for b in t {
                s.push_str(&format!("{b:02x}"));
            }
            s.push_str(&format!(" {at}\n"));
        }
        write_private(&self.join_codes_path(), &s)
    }

    /// A contact name based on `wanted` (letters, digits, - and _ only) that
    /// is not taken yet: `scott`, then `scott-2`, ...
    pub fn unique_contact_name(&self, wanted: &str) -> Result<String> {
        let base: String = wanted
            .chars()
            .filter(|c| c.is_alphanumeric() || *c == '-' || *c == '_')
            .take(16)
            .collect();
        let base = if base.is_empty() {
            "friend".into()
        } else {
            base
        };
        let taken: Vec<String> = self.contacts()?.into_iter().map(|c| c.name).collect();
        if !taken.contains(&base) {
            return Ok(base);
        }
        Ok((2..)
            .map(|n| format!("{base}-{n}"))
            .find(|n| !taken.contains(n))
            .unwrap())
    }

    /// Resolve a contact name, or parse an invite directly.
    pub fn resolve(&self, who: &str) -> Result<(Option<String>, Invite)> {
        if let Some(c) = self.contacts()?.into_iter().find(|c| c.name == who) {
            return Ok((Some(c.name), c.invite));
        }
        let inv = Invite::parse(who).map_err(|e| {
            anyhow::anyhow!("`{who}` is not a contact name or a valid invite ({e})")
        })?;
        Ok((None, inv))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identity_persists_and_contacts_roundtrip() {
        let dir =
            std::env::temp_dir().join(format!("{}-test-{}", crate::APP_NAME, std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let h = Home::new(Some(dir.clone())).unwrap();
        let (a, created) = h.identity().unwrap();
        assert!(created);
        let (b, created) = h.identity().unwrap();
        assert!(!created);
        assert_eq!(a.public, b.public);
        // A key copied in world-readable is made owner-only when loaded.
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let key = dir.join("identity.key");
            fs::set_permissions(&key, fs::Permissions::from_mode(0o644)).unwrap();
            h.identity().unwrap();
            let mode = fs::metadata(&key).unwrap().permissions().mode();
            assert_eq!(mode & 0o077, 0);
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(dir.join("identity.key"))
                .unwrap()
                .permissions()
                .mode();
            assert_eq!(
                mode & 0o077,
                0,
                "identity key must not be group/world readable"
            );
        }
        let inv = Invite {
            id: Identity::generate().public,
            addr: Some("10.0.0.5:7600".into()),
            token: None,
        };
        h.save_contact(Contact {
            name: "alice".into(),
            invite: inv.clone(),
        })
        .unwrap();
        let (name, got) = h.resolve("alice").unwrap();
        assert_eq!(name.as_deref(), Some("alice"));
        assert_eq!(got, inv);
        assert!(h.resolve("nobody").is_err());

        // A saved contact never keeps a join code.
        let mut with_code = inv.clone();
        with_code.token = Some([1; 16]);
        h.save_contact(Contact {
            name: "bob".into(),
            invite: with_code,
        })
        .unwrap();
        assert_eq!(h.resolve("bob").unwrap().1.token, None);

        // Join codes: issued, listed, used once.
        let t = h.new_join_token().unwrap();
        assert_eq!(h.join_tokens().unwrap(), vec![t]);
        h.use_join_token(&t).unwrap();
        assert!(h.join_tokens().unwrap().is_empty());
        assert_eq!(h.unique_contact_name("bob").unwrap(), "bob-2");
        assert_eq!(h.unique_contact_name("Sir Scott!").unwrap(), "SirScott");
        assert_eq!(h.unique_contact_name("!!!").unwrap(), "friend");
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn private_files_are_tightened_and_written_whole() {
        let dir = std::env::temp_dir().join(format!(
            "{}-test-private-{}",
            crate::APP_NAME,
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        let h = Home::new(Some(dir.clone())).unwrap();
        let contacts = dir.join("contacts.txt");
        // An older version (or a careless copy) left it world-readable.
        fs::write(&contacts, "# name  invite\n").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&contacts, fs::Permissions::from_mode(0o644)).unwrap();
        }
        let inv = Invite {
            id: Identity::generate().public,
            addr: Some("10.0.0.5:7600".into()),
            token: None,
        };
        h.save_contact(Contact {
            name: "alice".into(),
            invite: inv.clone(),
        })
        .unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(&contacts).unwrap().permissions().mode();
            assert_eq!(mode & 0o077, 0, "contacts.txt must end up private");
        }
        // No temporary files are left behind.
        let leftovers: Vec<_> = fs::read_dir(&dir)
            .unwrap()
            .filter_map(|e| e.ok())
            .filter(|e| e.file_name().to_string_lossy().ends_with(".tmp"))
            .collect();
        assert!(leftovers.is_empty());
        // Names that would break the file (or hide as a comment) are refused.
        for bad in [
            "",
            "two words",
            "#hidden",
            "new\nline",
            "esc\u{1b}[2J",
            &"x".repeat(33),
        ] {
            assert!(
                h.save_contact(Contact {
                    name: bad.to_string(),
                    invite: inv.clone(),
                })
                .is_err(),
                "{bad:?}"
            );
        }
        assert!(valid_contact_name("José-2"));
        assert!(valid_contact_name("o'brien"));
        assert_eq!(h.contacts().unwrap().len(), 1);
        fs::remove_dir_all(&dir).unwrap();
    }
}
