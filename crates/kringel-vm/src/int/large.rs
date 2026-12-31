//! Calculations with very large integers, which a request to stop can end.
//!
//! `num-bigint` cannot stop in the middle, and needs minutes for the largest products and
//! quotients. So this file splits the operands, checks for a request before each piece, and
//! leaves the pieces to `num-bigint`.
//!
//! In bases that are powers of two, each digit is some of the bits. Here are simple loops for
//! them, which also need less memory.

use num_bigint::BigUint;

use crate::error::Raised;
use crate::types::int::IntRef;
use crate::value::Value;
use crate::vm::Vm;

/// Operators of numbers with more words of 64 bits check for a request to stop.
const SMALL_WORDS: usize = if cfg!(test) { 2 } else { 256 };

/// How many digits a loop writes or reads between two checks for a request to stop.
pub const DIGITS: usize = if cfg!(test) { 1 << 6 } else { 1 << 16 };

/// Whether an operator with this number needs a check for a request to stop. This does not use
/// `bits`, which is slow compared with a sum.
#[inline]
pub fn is_slow(number: IntRef<'_>) -> bool {
    let IntRef::Big(number) = number else {
        return false;
    };
    number.magnitude().iter_u64_digits().len() > SMALL_WORDS
}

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

/// Creates the text of `number` in base 2, 8 or 16, whose digits have `digit_bits` bits.
/// `start` is the sign and the prefix. The number must not be 0.
pub fn write_digits(
    vm: &Vm,
    number: &BigUint,
    digit_bits: u32,
    is_upper: bool,
    has_groups: bool,
    start: &str,
) -> Result<Value, Raised> {
    let count = number.bits().div_ceil(digit_bits.into());
    let separators = if has_groups { (count - 1) / 4 } else { 0 };
    let length = usize::try_from(count + separators).unwrap_or(usize::MAX);
    let length = length.saturating_add(start.len());
    vm.heap.alloc_str_with(length, length, |text| {
        text.push_str(start);
        let mut digits = number.iter_u64_digits().rev();
        // The lowest `end - 64` bits of `bits` are not written yet. That is less than 0 at the
        // start if the highest word has more zeros in front than the first digit.
        let mut bits = 0_u128;
        let mut end = 64 + count * u64::from(digit_bits) - 64 * number.bits().div_ceil(64);
        let mut piece = String::with_capacity(DIGITS + 1);
        for index in (0..count).rev() {
            while end < 64 + u64::from(digit_bits) {
                bits = bits << 64 | u128::from(digits.next().unwrap_or(0));
                end += 64;
            }
            end -= u64::from(digit_bits);
            let digit = bits >> (end - 64) & ((1 << digit_bits) - 1);
            let digit = u32::try_from(digit).ok();
            let digit = digit.and_then(|digit| char::from_digit(digit, 16));
            let digit = digit.unwrap_or('0');
            piece.push(if is_upper {
                digit.to_ascii_uppercase()
            } else {
                digit
            });
            if has_groups && index % 4 == 0 && index > 0 {
                piece.push('_');
            }
            if piece.len() >= DIGITS || index == 0 {
                vm.check_stop()?;
                text.push_str(&piece);
                piece.clear();
            }
        }
        Ok(())
    })
}

/// Reads digits of `digit_bits` bits. The caller has checked them, and that there is an
/// underscore only between two of them or at the start.
pub fn read_digits(vm: &Vm, text: &str, digit_bits: u32) -> Result<BigUint, Raised> {
    let lowest = |bits: u64| u32::try_from(bits & u64::from(u32::MAX)).unwrap_or_default();
    let size = text.len() * usize::try_from(digit_bits).unwrap_or_default() / 32 + 1;
    let mut words = Vec::with_capacity(size);
    let (mut bits, mut available) = (0_u64, 0);
    for piece in text.as_bytes().rchunks(DIGITS) {
        vm.check_stop()?;
        for &character in piece.iter().rev() {
            let Some(digit) = char::from(character).to_digit(32) else {
                continue;
            };
            bits |= u64::from(digit) << available;
            available += digit_bits;
            if available >= 32 {
                words.push(lowest(bits));
                bits >>= 32;
                available -= 32;
            }
        }
    }
    words.push(lowest(bits));
    Ok(BigUint::new(words))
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
