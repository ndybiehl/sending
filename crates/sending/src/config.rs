//! On-disk state: your identity key, your contacts, and your character
//! sheet. Nothing else is stored (no call history, no logs).

use anyhow::{bail, Context, Result};
use sending_proto::identity::{Identity, Invite};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

pub struct Home {
    pub dir: PathBuf,
}

#[derive(Clone, Debug)]
pub struct Contact {
    pub name: String,
    pub invite: Invite,
}

/// Write a file only you can read (mode 600 on Unix).
pub fn write_private(path: &Path, contents: &str) -> Result<()> {
    let mut opts = fs::OpenOptions::new();
    opts.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let mut f = opts
        .open(path)
        .with_context(|| format!("writing {}", path.display()))?;
    f.write_all(contents.as_bytes())?;
    Ok(())
}

impl Home {
    pub fn new(dir: Option<PathBuf>) -> Result<Self> {
        let dir = match dir {
            Some(d) => d,
            None => dirs::config_dir()
                .context("no config directory on this system")?
                .join(crate::APP_NAME),
        };
        fs::create_dir_all(&dir)?;
        #[cfg(unix)]
        {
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
    pub fn identity(&self) -> Result<(Identity, bool)> {
        let p = self.identity_path();
        if p.exists() {
            let s = fs::read_to_string(&p)?;
            let id = Identity::from_file_string(&s).context("identity.key is corrupt")?;
            return Ok((id, false));
        }
        let id = Identity::generate();
        write_private(&p, &format!("{}\n", id.to_file_string()))?;
        Ok((id, true))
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
        if c.name.is_empty() || c.name.contains(char::is_whitespace) {
            bail!("contact names can't contain spaces");
        }
        let mut all = self.contacts()?;
        all.retain(|x| x.name != c.name);
        all.push(c);
        let mut s = String::from("# name  invite\n");
        for c in &all {
            s.push_str(&format!("{} {}\n", c.name, c.invite.encode()));
        }
        write_private(&self.contacts_path(), &s)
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
        fs::remove_dir_all(&dir).unwrap();
    }
}
