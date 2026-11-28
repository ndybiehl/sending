//! Sliding-window replay protection (as in IPsec/WireGuard). UDP may reorder
//! or drop packets, so the receiver accepts each nonce at most once and
//! rejects anything older than the window.

pub const WINDOW: u64 = 1024;
const WORDS: usize = (WINDOW / 64) as usize;

#[derive(Debug, Clone)]
pub struct ReplayWindow {
    /// Highest nonce accepted so far (+1); 0 means none yet.
    top: u64,
    bits: [u64; WORDS],
}

impl Default for ReplayWindow {
    fn default() -> Self {
        Self::new()
    }
}

impl ReplayWindow {
    pub fn new() -> Self {
        ReplayWindow {
            top: 0,
            bits: [0; WORDS],
        }
    }

    fn bit(n: u64) -> (usize, u64) {
        let idx = (n % WINDOW) as usize;
        (idx / 64, 1u64 << (idx % 64))
    }

    /// Would this nonce be accepted? (Does not record it.)
    pub fn check(&self, n: u64) -> bool {
        if n == u64::MAX {
            return false;
        }
        if n + 1 > self.top {
            return true;
        }
        if self.top - (n + 1) >= WINDOW {
            return false;
        }
        let (w, m) = Self::bit(n);
        self.bits[w] & m == 0
    }

    /// Record a nonce. Call only after the packet authenticated.
    pub fn accept(&mut self, n: u64) -> bool {
        if !self.check(n) {
            return false;
        }
        if n + 1 > self.top {
            // Slide forward, clearing bits for skipped nonces.
            let advance = n + 1 - self.top;
            if advance >= WINDOW {
                self.bits = [0; WORDS];
            } else {
                for k in self.top..n + 1 {
                    let (w, m) = Self::bit(k);
                    self.bits[w] &= !m;
                }
            }
            self.top = n + 1;
        }
        let (w, m) = Self::bit(n);
        self.bits[w] |= m;
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_duplicates_and_old() {
        let mut w = ReplayWindow::new();
        assert!(w.accept(0));
        assert!(!w.accept(0));
        assert!(w.accept(5));
        assert!(w.accept(3)); // reordered but fresh
        assert!(!w.accept(3));
        assert!(w.accept(5000));
        assert!(!w.accept(5)); // fell out of the window
        assert!(w.accept(5000 - 10));
        assert!(!w.accept(5000 - WINDOW));
        assert!(w.accept(5000 - WINDOW + 1));
        assert!(!w.accept(u64::MAX));
    }
}
