//! A small random source with two flavours: fresh OS randomness for one-off
//! fonts, and a deterministic stream derived from a font key so the same key
//! always rebuilds the same font.
//!
//! Sampling is implemented here (rejection sampling on `next_u32`) rather than
//! through `rand`'s distributions, so keyed fonts stay byte-identical across
//! dependency upgrades.

use rand_chacha::ChaCha20Rng;
use rand_core::{RngCore, SeedableRng};
use sha2::{Digest, Sha256};

pub struct Rng(ChaCha20Rng);

impl Rng {
    /// Seeded from the operating system's secure random source.
    pub fn secure() -> Self {
        let mut seed = [0u8; 32];
        getrandom::fill(&mut seed).expect("the operating system random source is unavailable");
        Self(ChaCha20Rng::from_seed(seed))
    }

    pub fn from_seed(seed: [u8; 32]) -> Self {
        Self(ChaCha20Rng::from_seed(seed))
    }

    /// A deterministic stream for `purpose`, derived from `secret` (a font key).
    pub fn derived(purpose: &str, secret: &str) -> Self {
        let mut hash = Sha256::new();
        hash.update(b"uncapture/v1/");
        hash.update(purpose.as_bytes());
        hash.update([0]);
        hash.update(secret.as_bytes());
        Self::from_seed(hash.finalize().into())
    }

    /// Uniform integer in `0..n`. Panics if `n` is zero.
    pub fn below(&mut self, n: u32) -> u32 {
        assert!(n > 0, "Rng::below needs n > 0");
        let n = u64::from(n);
        let zone = (1u64 << 32) / n * n;
        loop {
            let value = u64::from(self.0.next_u32());
            if value < zone {
                return (value % n) as u32;
            }
        }
    }

    pub fn index(&mut self, len: usize) -> usize {
        self.below(u32::try_from(len).expect("collection too large to sample")) as usize
    }

    /// Uniform integer in `min..=max`.
    pub fn between(&mut self, min: i32, max: i32) -> i32 {
        debug_assert!(min <= max);
        min + self.below((max - min) as u32 + 1) as i32
    }

    /// True with the given probability in percent.
    pub fn chance(&mut self, percent: u32) -> bool {
        self.below(100) < percent
    }

    pub fn pick<'a, T>(&mut self, items: &'a [T]) -> &'a T {
        &items[self.index(items.len())]
    }

    pub fn shuffle<T>(&mut self, items: &mut [T]) {
        for i in (1..items.len()).rev() {
            let j = self.index(i + 1);
            items.swap(i, j);
        }
    }

    pub fn fill(&mut self, bytes: &mut [u8]) {
        self.0.fill_bytes(bytes);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn derived_streams_are_stable() {
        let mut a = Rng::derived("font", "KEY");
        let mut b = Rng::derived("font", "KEY");
        let xs: Vec<u32> = (0..32).map(|_| a.below(1000)).collect();
        let ys: Vec<u32> = (0..32).map(|_| b.below(1000)).collect();
        assert_eq!(xs, ys);
        let mut c = Rng::derived("font", "OTHER");
        let zs: Vec<u32> = (0..32).map(|_| c.below(1000)).collect();
        assert_ne!(xs, zs);
    }

    #[test]
    fn below_stays_in_range() {
        let mut rng = Rng::secure();
        for n in [1, 2, 3, 7, 100, 6400] {
            for _ in 0..200 {
                assert!(rng.below(n) < n);
            }
        }
        for _ in 0..200 {
            let v = rng.between(-3, 3);
            assert!((-3..=3).contains(&v));
        }
    }
}
