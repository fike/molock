// SPDX-FileCopyrightText: 2026 Molock Team
// SPDX-License-Identifier: Apache-2.0

use rand::rngs::StdRng;
use rand::{RngExt, SeedableRng};
use std::sync::{Arc, Mutex};

/// Thread-safe random number generator supporting optional deterministic seeding via `--seed`.
///
/// When seeded, clones share the same [`StdRng`] state so probabilistic response selection,
/// delay ranges, and random template helpers draw from a reproducible sequence.
#[derive(Clone, Debug, Default)]
pub struct ChaosRng {
    seed: Option<u64>,
    seeded: Option<Arc<Mutex<StdRng>>>,
}

impl ChaosRng {
    /// Creates an unseeded generator backed by thread-local OS-seeded entropy (`rand::rng()`).
    #[must_use]
    pub const fn unseeded() -> Self {
        Self {
            seed: None,
            seeded: None,
        }
    }

    /// Creates a deterministic generator initialized from `seed`.
    #[must_use]
    pub fn seeded(seed: u64) -> Self {
        Self {
            seed: Some(seed),
            seeded: Some(Arc::new(Mutex::new(StdRng::seed_from_u64(seed)))),
        }
    }

    /// Creates a deterministic generator when `seed` is `Some`, or an unseeded generator otherwise.
    #[must_use]
    pub fn from_seed(seed: Option<u64>) -> Self {
        seed.map_or_else(Self::unseeded, Self::seeded)
    }

    /// Returns the configured seed, if this generator is deterministic.
    #[must_use]
    pub const fn seed(&self) -> Option<u64> {
        self.seed
    }

    /// Samples a floating-point value in the half-open interval `[low, high)`.
    #[must_use]
    pub fn random_f64_range(&self, low: f64, high: f64) -> f64 {
        if let Some(ref rng) = self.seeded {
            let mut guard = rng
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            guard.random_range(low..high)
        } else {
            rand::rng().random_range(low..high)
        }
    }

    /// Samples an unsigned integer in the closed interval `[low, high]`.
    #[must_use]
    pub fn random_u128_inclusive(&self, low: u128, high: u128) -> u128 {
        if let Some(ref rng) = self.seeded {
            let mut guard = rng
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            guard.random_range(low..=high)
        } else {
            rand::rng().random_range(low..=high)
        }
    }

    /// Samples a signed integer in the closed interval `[low, high]`.
    #[must_use]
    pub fn random_i64_inclusive(&self, low: i64, high: i64) -> i64 {
        if let Some(ref rng) = self.seeded {
            let mut guard = rng
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            guard.random_range(low..=high)
        } else {
            rand::rng().random_range(low..=high)
        }
    }

    /// Samples an index in the half-open interval `[0, upper)`.
    #[must_use]
    pub fn random_usize_below(&self, upper: usize) -> usize {
        if let Some(ref rng) = self.seeded {
            let mut guard = rng
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            guard.random_range(0..upper)
        } else {
            rand::rng().random_range(0..upper)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_seeded_rng_is_reproducible_and_distinct_per_seed() {
        let a = ChaosRng::seeded(42);
        let b = ChaosRng::seeded(42);
        let c = ChaosRng::from_seed(Some(99));

        assert_eq!(a.seed(), Some(42));
        assert_eq!(c.seed(), Some(99));

        let seq_a_f: Vec<f64> = (0..5).map(|_| a.random_f64_range(0.0, 1.0)).collect();
        let seq_b_f: Vec<f64> = (0..5).map(|_| b.random_f64_range(0.0, 1.0)).collect();
        let seq_c_f: Vec<f64> = (0..5).map(|_| c.random_f64_range(0.0, 1.0)).collect();
        assert_eq!(seq_a_f, seq_b_f);
        assert_ne!(seq_a_f, seq_c_f);

        assert_eq!(
            a.random_u128_inclusive(10, 50),
            b.random_u128_inclusive(10, 50)
        );
        assert_eq!(
            a.random_i64_inclusive(-100, 100),
            b.random_i64_inclusive(-100, 100)
        );
        assert_eq!(a.random_usize_below(62), b.random_usize_below(62));

        // Clones share the underlying seeded state
        let a_clone = a.clone();
        let first = a.random_i64_inclusive(0, i64::MAX / 2);
        let second = a_clone.random_i64_inclusive(0, i64::MAX / 2);
        assert_ne!(first, second);
    }

    #[test]
    fn test_unseeded_rng_respects_bounds() {
        let rng = ChaosRng::from_seed(None);
        assert_eq!(rng.seed(), None);
        assert!((0.0..1.0).contains(&rng.random_f64_range(0.0, 1.0)));
        assert!((5..=10).contains(&rng.random_u128_inclusive(5, 10)));
        assert!((-5..=5).contains(&rng.random_i64_inclusive(-5, 5)));
        assert!(rng.random_usize_below(16) < 16);
    }
}
