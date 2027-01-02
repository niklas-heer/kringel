//! Large and small letters, and the tests such as `str.isalpha()`.

use crate::error::Raised;
use crate::native::Args;
use crate::types::str::{TextBuilder, characters, copy_text, read, unchanged};
use crate::value::Value;
use crate::vm::Vm;

/// The methods that change the case of a text.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Case {
    Upper,
    Lower,
    Capitalize,
    Title,
    Swap,
}

/// What happens to one character.
enum Change {
    Keep,
    Upper,
    Lower,
    Title,
}

pub fn change_case(vm: &mut Vm, args: Args, case: Case) -> Result<Value, Raised> {
    let value = args.receiver(vm);
    vm.charge_items(super::len(vm, value)?)?;
    let whole = read(vm, value)?;
    let text = whole.as_str();
    if text.is_empty() {
        return unchanged(vm, value);
    }
    if text.is_ascii() && !matches!(case, Case::Title | Case::Swap) {
        let mut result = copy_text(vm, text)?;
        if case == Case::Upper {
            result.make_ascii_uppercase();
        } else {
            result.make_ascii_lowercase();
        }
        if case == Case::Capitalize
            && let Some(first) = result.get_mut(..1)
        {
            first.make_ascii_uppercase();
        }
        return vm.heap.alloc_str_ascii(&result);
    }

    let mut result = TextBuilder::new();
    let mut sigmas = Sigmas::new(vm, text)?;
    let mut is_first = true;
    let mut is_in_word = false;
    for character in text.chars() {
        vm.check_stop()?;
        let sigma = sigmas.next(character);
        let change = match case {
            Case::Upper => Change::Upper,
            Case::Capitalize if is_first => Change::Title,
            Case::Lower | Case::Capitalize => Change::Lower,
            Case::Title if is_in_word => Change::Lower,
            Case::Title => Change::Title,
            Case::Swap if character.is_uppercase() => Change::Lower,
            Case::Swap if character.is_lowercase() => Change::Upper,
            Case::Swap => Change::Keep,
        };
        match change {
            Change::Keep => result.push_char(vm, character)?,
            Change::Upper => {
                for character in character.to_uppercase() {
                    result.push_char(vm, character)?;
                }
            }
            Change::Lower => {
                if let Some(sigma) = sigma {
                    result.push_char(vm, sigma)?;
                } else {
                    for character in character.to_lowercase() {
                        result.push_char(vm, character)?;
                    }
                }
            }
            Change::Title => {
                for character in characters::to_title(character).into_iter().flatten() {
                    result.push_char(vm, character)?;
                }
            }
        }
        is_first = false;
        is_in_word = characters::is_cased(character);
    }
    result.finish(vm)
}

/// The small form of each `Σ`, which is another one at the end of a word.
///
/// Rust has the same rule as `CPython`, but only for a whole text. So this keeps the small
/// text and reads its sigmas in order.
struct Sigmas {
    /// Empty if the text has no `Σ`.
    small: String,
    offset: usize,
}

impl Sigmas {
    fn new(vm: &Vm, text: &str) -> Result<Self, Raised> {
        let small = if text.contains('Σ') {
            // No character becomes more than half as long again.
            vm.reserve(text.len().saturating_add(text.len() / 2))?;
            text.to_lowercase()
        } else {
            String::new()
        };
        Ok(Self { small, offset: 0 })
    }

    /// Call this for every character of the text. It returns the small form of a sigma.
    fn next(&mut self, character: char) -> Option<char> {
        if self.small.is_empty() || !matches!(character, 'Σ' | 'σ' | 'ς') {
            return None;
        }
        let rest = self.small.get(self.offset..)?;
        let at = rest.find(['σ', 'ς'])?;
        let sigma = rest.get(at..)?.chars().next()?;
        self.offset = self
            .offset
            .saturating_add(at)
            .saturating_add(sigma.len_utf8());
        Some(sigma)
    }
}

/// Charge only through the first failing character.
fn all_match(
    vm: &mut Vm,
    value: Value,
    mut accepts: impl FnMut(char) -> bool,
) -> Result<Value, Raised> {
    let text = read(vm, value)?;
    let first_failure = text.as_str().chars().position(|ch| !accepts(ch));
    vm.charge_items(
        first_failure.map_or_else(|| text.char_len(), |index| index.saturating_add(1)),
    )?;
    Ok(Value::bool(first_failure.is_none()))
}

/// Whether all characters of a text pass a test, and there is at least one.
pub fn every(vm: &mut Vm, args: Args, accepts: fn(char) -> bool) -> Result<Value, Raised> {
    let value = args.receiver(vm);
    if read(vm, value)?.as_str().is_empty() {
        return Ok(Value::FALSE);
    }
    all_match(vm, value, accepts)
}

pub fn is_ascii(vm: &mut Vm, args: Args) -> Result<Value, Raised> {
    let text = read(vm, args.receiver(vm))?.as_str();
    Ok(Value::bool(text.is_ascii()))
}

pub fn is_printable(vm: &mut Vm, args: Args) -> Result<Value, Raised> {
    all_match(vm, args.receiver(vm), characters::is_shown)
}

pub fn is_identifier(vm: &mut Vm, args: Args) -> Result<Value, Raised> {
    let value = args.receiver(vm);
    let mut first = true;
    if read(vm, value)?.as_str().is_empty() {
        return Ok(Value::FALSE);
    }
    all_match(vm, value, |character| {
        if std::mem::take(&mut first) {
            characters::is_name_start(character) && characters::is_name_part(character)
        } else {
            characters::is_name_part(character)
        }
    })
}

/// `islower` and `isupper`: at least one character has this case, and none has another one.
/// `istitle`: every word starts with a large letter and has only small ones after it.
pub fn has_case(vm: &mut Vm, args: Args, case: Case) -> Result<Value, Raised> {
    let text = read(vm, args.receiver(vm))?.as_str();
    let mut is_in_word = false;
    let mut found = false;
    for (index, character) in text.chars().enumerate() {
        let is_small = character.is_lowercase();
        if !is_small && !character.is_uppercase() && !characters::is_title(character) {
            is_in_word = false;
            continue;
        }
        let is_right = match case {
            Case::Lower => is_small,
            Case::Upper => character.is_uppercase(),
            _ => is_small == is_in_word,
        };
        if !is_right {
            vm.charge_items(index.saturating_add(1))?;
            return Ok(Value::FALSE);
        }
        is_in_word = true;
        found = true;
    }
    vm.charge_items(super::len(vm, args.receiver(vm))?)?;
    Ok(Value::bool(found))
}
