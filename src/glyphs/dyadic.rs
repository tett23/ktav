//! Exact arithmetic for the cubic subdivision of ADR 0054.

use std::ops::{Add, Neg, Sub};

// A finite f64 is an exact multiple of 2^-1074. Each subdivision can use
// three extra fractional bits, and the quadratic control uses two more.
// The array stores a signed fixed-point integer in two's complement.
const FRACTION: usize = 1074 + 3 * super::truetype::MAX_SPLIT_DEPTH + 2;
const WORDS: usize = (FRACTION + 1031).div_ceil(64);

#[derive(Clone, Copy)]
pub(super) struct Dyadic([u64; WORDS]);

impl Dyadic {
    pub(super) fn from_finite(value: f64) -> Self {
        debug_assert!(value.is_finite());
        let bits = value.to_bits();
        let exponent = ((bits >> 52) & 0x7ff) as usize;
        let fraction = bits & ((1 << 52) - 1);
        let mantissa = fraction | if exponent == 0 { 0 } else { 1 << 52 };
        let shift = FRACTION - 1074 + exponent.saturating_sub(1);
        let word = shift / 64;
        let bit = shift % 64;
        let mut words = [0; WORDS];
        words[word] = mantissa << bit;
        if bit != 0 {
            words[word + 1] = mantissa >> (64 - bit);
        }
        let positive = Self(words);
        if value.is_sign_negative() {
            -positive
        } else {
            positive
        }
    }

    pub(super) fn half(self) -> Self {
        debug_assert_eq!(self.0[0] & 1, 0);
        let mut next = if self.negative() { 1 << 63 } else { 0 };
        let mut words = self.0;
        for word in words.iter_mut().rev() {
            let value = (*word >> 1) | next;
            next = *word << 63;
            *word = value;
        }
        Self(words)
    }

    fn negative(self) -> bool {
        self.0[WORDS - 1] >> 63 != 0
    }

    fn magnitude(self) -> Self {
        if self.negative() { -self } else { self }
    }

    pub(super) fn magnitude_exceeds(self, positive: Self) -> bool {
        self.magnitude()
            .0
            .iter()
            .rev()
            .cmp(positive.0.iter().rev())
            .is_gt()
    }

    pub(super) fn round_i16(self) -> Option<i16> {
        let negative = self.negative();
        let words = self.magnitude().0;
        let word = FRACTION / 64;
        let shift = FRACTION % 64;
        if words[word + 1..].iter().any(|&bits| bits != 0) {
            return None;
        }
        let integer = words[word] >> shift;
        let increment = u64::from((words[word] >> (shift - 1)) & 1 != 0);
        let rounded = i32::try_from(integer + increment).ok()?;
        i16::try_from(if negative { -rounded } else { rounded }).ok()
    }
}

impl Add for Dyadic {
    type Output = Self;

    fn add(self, rhs: Self) -> Self {
        let mut carry = false;
        Self(std::array::from_fn(|index| {
            let (word, overflow) = self.0[index].overflowing_add(rhs.0[index]);
            let (word, from_carry) = word.overflowing_add(u64::from(carry));
            carry = overflow || from_carry;
            word
        }))
    }
}

impl Neg for Dyadic {
    type Output = Self;

    fn neg(self) -> Self {
        let mut carry = true;
        Self(self.0.map(|word| {
            let (word, overflow) = (!word).overflowing_add(u64::from(carry));
            carry = overflow;
            word
        }))
    }
}

impl Sub for Dyadic {
    type Output = Self;

    fn sub(self, rhs: Self) -> Self {
        self + -rhs
    }
}
