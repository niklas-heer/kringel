//! Products and quotients of very large integers, which a request to stop can end.
//!
//! `num-bigint` cannot stop in the middle, and needs minutes for the largest numbers. So
//! this file splits the operands, checks for a request before each piece, and leaves the
//! pieces to `num-bigint`.

use num_bigint::BigUint;

use crate::error::Raised;
use crate::vm::Vm;

/// The largest factor for a single multiplication of `num-bigint`, in bits. It takes about
/// 0.15 seconds. The tests also need the splitting for small numbers.
///
/// This is a bit more than a power of two, because the sum of two halves can have one more
/// bit than each of them.
pub const PIECE_BITS: u64 = if cfg!(test) { 1 << 10 } else { 1 << 22 } + 64;

/// The same for the divisor and the quotient of a division, which takes longer. Larger
/// pieces would not make divisions faster.
pub const DIVISION_BITS: u64 = PIECE_BITS / 4;

/// The bits from `position` on, and those below it.
fn split(number: &BigUint, position: u64) -> (BigUint, BigUint) {
    let high = number >> position;
    let low = number - (&high << position);
    (high, low)
}

/// `left * right`, with the method of Karatsuba.
pub fn multiply(vm: &Vm, left: &BigUint, right: &BigUint) -> Result<BigUint, Raised> {
    vm.check_stop()?;
    let (long, short) = if left.bits() < right.bits() {
        (right, left)
    } else {
        (left, right)
    };
    if long.bits() <= PIECE_BITS {
        return Ok(long * short);
    }
    // Whole digits are faster to move.
    let half = (long.bits() / 2).next_multiple_of(64);
    let (long_high, long_low) = split(long, half);
    if short.bits() <= half {
        let high = multiply(vm, &long_high, short)?;
        return Ok((high << half) + multiply(vm, &long_low, short)?);
    }
    let (short_high, short_low) = split(short, half);
    let high = multiply(vm, &long_high, &short_high)?;
    let low = multiply(vm, &long_low, &short_low)?;
    let all = multiply(vm, &(long_high + long_low), &(short_high + short_low))?;
    let middle = all - &high - &low;
    Ok((((high << half) + middle) << half) + low)
}

/// `left / right` and the rest. The divisor must not be 0.
///
/// This is the recursive division of Burnikel and Ziegler: the quotient comes in halves, and
/// the first digits of the divisor are enough to guess each of them.
pub fn divide(vm: &Vm, left: &BigUint, right: &BigUint) -> Result<(BigUint, BigUint), Raised> {
    vm.check_stop()?;
    if left < right {
        return Ok((BigUint::ZERO, left.clone()));
    }
    let divisor_bits = right.bits();
    let quotient_bits = left.bits() - divisor_bits + 1;
    if quotient_bits.max(divisor_bits) <= DIVISION_BITS {
        let quotient = left / right;
        let rest = left - &quotient * right;
        return Ok((quotient, rest));
    }

    if divisor_bits <= quotient_bits + 64 {
        let half = (quotient_bits / 2).next_multiple_of(64);
        let (high, low) = split(left, half);
        let (first, rest) = divide(vm, &high, right)?;
        let (second, rest) = divide(vm, &((rest << half) + low), right)?;
        return Ok(((first << half) + second, rest));
    }

    let ignored = divisor_bits - quotient_bits;
    let (left_high, left_low) = split(left, ignored);
    let (right_high, right_low) = split(right, ignored);
    let (mut quotient, rest) = divide(vm, &left_high, &right_high)?;
    let mut rest = (rest << ignored) + left_low;
    // The guess can be too large by 1 or 2.
    let product = multiply(vm, &quotient, &right_low)?;
    while rest < product {
        rest += right;
        quotient -= 1_u32;
    }
    Ok((quotient, rest - product))
}

/// The results must be those of `num-bigint`. The pieces are small in tests, so these numbers
/// go through several levels.
#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::testing::{Random, Sandbox};

    /// A number with exactly this many bits. Long runs of equal bits lead to the carries and
    /// the wrong guesses that random digits almost never need.
    fn number(random: &mut Random, bits: u64) -> BigUint {
        let kind = random.below(4);
        let mut bit = true;
        let mut number = BigUint::ZERO;
        if bits > 0 {
            number.set_bit(bits - 1, true);
        }
        let mut position = 0;
        while position < bits {
            let length = match kind {
                0 => 1 + random.below(3),
                1 | 2 => 1 + random.below(bits),
                _ => bits,
            };
            for index in position..bits.min(position + length) {
                if bit {
                    number.set_bit(index, true);
                }
            }
            position += length;
            bit = if kind == 0 {
                random.below(2) == 0
            } else {
                !bit
            };
        }
        number
    }

    /// Sizes around the limits, and very different ones.
    fn size(random: &mut Random) -> u64 {
        let limit = [DIVISION_BITS, PIECE_BITS, 2 * PIECE_BITS, 4 * PIECE_BITS];
        let limit = limit[usize::try_from(random.below(4)).unwrap()];
        match random.below(3) {
            0 => 1 + random.below(limit),
            1 => limit - 2 + random.below(5),
            _ => limit + random.below(limit),
        }
    }

    const ROUNDS: usize = if cfg!(miri) { 3 } else { 1_000 };

    #[test]
    fn products_are_the_same_as_without_pieces() {
        let vm = Sandbox::new().vm;
        let mut random = Random(1);
        for _ in 0..ROUNDS {
            let (left, right) = (size(&mut random), size(&mut random));
            let left = number(&mut random, left);
            let right = number(&mut random, right);
            assert_eq!(multiply(&vm, &left, &right), Ok(&left * &right));
            assert_eq!(multiply(&vm, &left, &left), Ok(&left * &left));
        }
        let large = number(&mut random, 5 * PIECE_BITS);
        for small in [0_u32, 1, 2] {
            let small = BigUint::from(small);
            assert_eq!(multiply(&vm, &small, &large), Ok(&large * &small));
        }
    }

    #[test]
    fn quotients_are_the_same_as_without_pieces() {
        let vm = Sandbox::new().vm;
        let mut random = Random(2);
        for round in 0..ROUNDS {
            let (left, right) = (size(&mut random), size(&mut random));
            let mut left = number(&mut random, left);
            let right = number(&mut random, right);
            if round % 3 == 0 {
                // The rest is 0, or the largest or smallest possible one.
                left *= &right;
                left += random.below(2);
                left -= random.below(2).min(left.bits());
            }
            let expected = (&left / &right, &left % &right);
            assert_eq!(divide(&vm, &left, &right), Ok(expected));
        }
    }
}
