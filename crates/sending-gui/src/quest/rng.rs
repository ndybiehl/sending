//! A small seeded random source. Quests are deterministic: the same seed
//! and the same sequence of choices always play out the same way.

use sending::hero::Dice;

/// SplitMix64. Tiny, fast, and good enough for dice at a game table.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Rng(u64);

impl Rng {
    pub fn new(seed: u64) -> Self {
        Rng(seed)
    }

    pub fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    /// Uniform in `0..n`. `n` of 0 gives 0.
    pub fn below(&mut self, n: u32) -> u32 {
        if n <= 1 {
            return 0;
        }
        (((self.next_u64() >> 32) * u64::from(n)) >> 32) as u32
    }

    /// Pick an index into a list of `len` items.
    pub fn pick(&mut self, len: usize) -> usize {
        self.below(len.min(u32::MAX as usize) as u32) as usize
    }
}

impl Dice for Rng {
    fn roll(&mut self, sides: u32) -> u32 {
        self.below(sides) + 1
    }
}

/// A seed that differs run to run, drawn from the operating system's dice.
pub fn fresh_seed() -> u64 {
    let mut os = sending::hero::OsDice;
    let hi = u64::from(os.roll(1 << 31));
    let lo = u64::from(os.roll(1 << 31));
    (hi << 32) ^ lo ^ (u64::from(os.roll(1 << 20)) << 11)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_same_seed_gives_the_same_rolls() {
        let mut a = Rng::new(42);
        let mut b = Rng::new(42);
        let xs: Vec<u32> = (0..20).map(|_| a.roll(20)).collect();
        let ys: Vec<u32> = (0..20).map(|_| b.roll(20)).collect();
        assert_eq!(xs, ys);
        let mut c = Rng::new(43);
        let zs: Vec<u32> = (0..20).map(|_| c.roll(20)).collect();
        assert_ne!(xs, zs);
    }

    #[test]
    fn dice_stay_on_their_faces_and_cover_all_of_them() {
        let mut r = Rng::new(7);
        let mut seen = [false; 20];
        for _ in 0..4000 {
            let f = r.roll(20);
            assert!((1..=20).contains(&f));
            seen[(f - 1) as usize] = true;
        }
        assert!(seen.iter().all(|s| *s));
        assert_eq!(r.below(0), 0);
        assert_eq!(r.below(1), 0);
    }
}
