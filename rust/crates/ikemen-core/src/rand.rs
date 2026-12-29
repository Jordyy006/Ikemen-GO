//! Deterministic Park-Miller PRNG from `src/common.go`.
//!
//! Match state and CNS/ZSS scripts must use this generator (never `std`'s RNG)
//! so netplay, rollback and replays stay in sync.

use crate::num::I_MAX;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rng {
    seed: i32,
}

impl Rng {
    pub fn new(seed: i32) -> Self {
        Self { seed }
    }

    pub fn seed(&self) -> i32 {
        self.seed
    }

    /// `Srand`.
    pub fn srand(&mut self, s: i32) {
        self.seed = s;
    }

    /// `Random`: Lehmer PRNG with modulus `I_MAX` (2147483647).
    pub fn random(&mut self) -> i32 {
        let w = self.seed / 127773;
        self.seed = (self.seed - w * 127773) * 16807 - w * 2836;
        if self.seed <= 0 {
            self.seed += I_MAX - i32::from(self.seed == 0);
        }
        self.seed
    }

    /// `Rand(min, max)` (inclusive bounds).
    pub fn rand(&mut self, min: i32, max: i32) -> i32 {
        min + self.random() / (I_MAX / (max - min + 1) + 1)
    }

    /// `RandF32(min, max)`.
    pub fn rand_f32(&mut self, min: f32, max: f32) -> f32 {
        min + self.random() as f32 / (I_MAX as f32 / (max - min + 1.0) + 1.0)
    }

    /// `RandI(x, y)`: symmetric integer range with wide-span handling.
    pub fn rand_i(&mut self, x: i32, y: i32) -> i32 {
        if y < x {
            if (x as u32).wrapping_sub(y as u32) > I_MAX as u32 {
                return (i64::from(y)
                    + i64::from(self.random()) * (i64::from(x) - i64::from(y)) / i64::from(I_MAX))
                    as i32;
            }
            return self.rand(y, x);
        }
        if (y as u32).wrapping_sub(x as u32) > I_MAX as u32 {
            return (i64::from(x)
                + i64::from(self.random()) * (i64::from(y) - i64::from(x)) / i64::from(I_MAX))
                as i32;
        }
        self.rand(x, y)
    }

    /// `RandF(x, y)`.
    pub fn rand_f(&mut self, x: f32, y: f32) -> f32 {
        x + self.random() as f32 * (y - x) / I_MAX as f32
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sequence_is_reproducible() {
        let mut a = Rng::new(12345);
        let mut b = Rng::new(12345);
        let seq_a: Vec<i32> = (0..10).map(|_| a.random()).collect();
        let seq_b: Vec<i32> = (0..10).map(|_| b.random()).collect();
        assert_eq!(seq_a, seq_b);
        assert!(seq_a.iter().all(|&v| v > 0));
    }

    #[test]
    fn random_stays_positive_after_wrap() {
        let mut rng = Rng::new(I_MAX);
        for _ in 0..1000 {
            let v = rng.random();
            assert!((1..=I_MAX).contains(&v));
        }
    }

    #[test]
    fn rand_bounds_are_respected() {
        let mut rng = Rng::new(7);
        for _ in 0..200 {
            let v = rng.rand(3, 9);
            assert!((3..=9).contains(&v));
            let v2 = rng.rand_i(9, 3);
            assert!((3..=9).contains(&v2));
            let f = rng.rand_f(0.0, 1.0);
            assert!((0.0..1.0).contains(&f));
        }
    }
}
