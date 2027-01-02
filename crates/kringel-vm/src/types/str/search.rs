//! Finding, splitting, joining and replacing parts of a text.
//!
//! Positions in Python count characters. Inside of a function, they are offsets in bytes.

use std::ops::Range;

use crate::error::{ErrorKind, Raised};
use crate::heap::TypeId;
use crate::native::Args;
use crate::types::str::{
    bad_argument, build, byte_offset, characters, index_argument, part_of, read, unchanged, write,
};
use crate::types::{list, slice};
use crate::value::Value;
use crate::vm::Vm;

/// The offset of the first match. Searching for one byte is much faster.
fn first_match(text: &str, part: &str) -> Option<usize> {
    /// `split` often finds the next match after a few bytes. Up to here, a plain loop is
    /// faster than the search of the standard library, which has more to prepare.
    const NEAR: usize = 16;
    match *part.as_bytes() {
        [byte] => {
            let mut start = text.bytes().take(NEAR);
            start
                .position(|other| other == byte)
                .or_else(|| text.find(char::from(byte)))
        }
        _ => text.find(part),
    }
}

fn last_match(text: &str, part: &str) -> Option<usize> {
    match *part.as_bytes() {
        [byte] => text.rfind(char::from(byte)),
        _ => text.rfind(part),
    }
}

/// How often a text contains a part, without overlaps.
fn count_matches(vm: &Vm, text: &str, part: &str) -> Result<usize, Raised> {
    Ok(match *part.as_bytes() {
        [] => text.chars().count().saturating_add(1),
        [byte] => text.bytes().filter(|&other| other == byte).count(),
        _ => {
            let mut count = 0_usize;
            let mut rest = text;
            while let Some((_, after)) = cut(rest, part, first_match(rest, part)) {
                vm.check_stop()?;
                count = count.saturating_add(1);
                rest = after;
            }
            count
        }
    })
}

/// The text before and after a match.
fn cut<'a>(text: &'a str, part: &str, at: Option<usize>) -> Option<(&'a str, &'a str)> {
    let (before, rest) = text.split_at_checked(at?)?;
    Some((before, rest.get(part.len()..)?))
}

/// The error for a part that is no string. These methods have a message without a name.
#[cold]
fn must_be_str(vm: &Vm, value: Value, or_none: &str) -> Raised {
    let name = vm.type_name(value);
    Raised::type_error(format!("must be str{or_none}, not {name}"))
}

/// Reads the arguments of a method with the parameters `(part, start, end)`. The result is
/// the part of the text to search in, in characters.
///
/// `CPython` counts these arguments itself, so the messages differ from other methods.
fn range_arguments(vm: &mut Vm, args: Args, name: &str) -> Result<Option<Range<usize>>, Raised> {
    let given = args.rest_len();
    if given == 0 {
        return Err(Raised::type_error(format!(
            "{name}() takes at least 1 argument (0 given)"
        )));
    }
    if given > 3 {
        return Err(Raised::type_error(format!(
            "{name}() takes at most 3 arguments ({given} given)"
        )));
    }
    let length = read(vm, args.receiver(vm))?.char_len();
    slice::search_range(vm, args.rest(vm, 1), args.rest(vm, 2), length)
}

/// The methods that search for one part.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Search {
    First,
    Last,
    Count,
}

/// `find`, `rfind` and `count`. The result is `None` if the part is not there.
fn search(vm: &mut Vm, args: Args, name: &str, what: Search) -> Result<Option<usize>, Raised> {
    let range = range_arguments(vm, args, name)?;
    let part = args.rest(vm, 0).unwrap_or(Value::NONE);
    let whole = read(vm, args.receiver(vm))?;
    let Some(part) = vm.heap.str(part) else {
        return Err(must_be_str(vm, part, ""));
    };
    let part = part.as_str();
    let Some(range) = range else {
        return Ok(None);
    };
    let (start, end) = (
        byte_offset(whole, range.start),
        byte_offset(whole, range.end),
    );
    let text = whole.as_str().get(start..end).unwrap_or_default();
    let offset = match what {
        Search::First => first_match(text, part),
        Search::Last => last_match(text, part),
        Search::Count => {
            let count = count_matches(vm, text, part)?;
            vm.charge_items(count)?;
            return Ok(Some(count));
        }
    };
    Ok(offset.map(|offset| {
        let before = if whole.is_ascii() {
            offset
        } else {
            text.get(..offset).unwrap_or_default().chars().count()
        };
        range.start.saturating_add(before)
    }))
}

/// `find` and `rfind` give -1 for a missing part.
pub fn find(vm: &mut Vm, args: Args, name: &str, what: Search) -> Result<Value, Raised> {
    let position = search(vm, args, name, what)?;
    position.map_or(Ok(Value::from_i32(-1)), |position| vm.try_int(position))
}

pub fn count(vm: &mut Vm, args: Args) -> Result<Value, Raised> {
    let count = search(vm, args, "count", Search::Count)?;
    vm.try_int(count.unwrap_or(0))
}

/// `index` and `rindex` raise an error for a missing part.
pub fn index(vm: &mut Vm, args: Args, name: &str, what: Search) -> Result<Value, Raised> {
    let position = search(vm, args, name, what)?;
    let position = position.ok_or_else(|| Raised::value_error("substring not found"))?;
    vm.try_int(position)
}

/// `startswith` and `endswith`
pub fn has_affix(vm: &mut Vm, args: Args, name: &str, at_end: bool) -> Result<Value, Raised> {
    let range = range_arguments(vm, args, name)?;
    let affix = args.rest(vm, 0).unwrap_or(Value::NONE);
    let whole = read(vm, args.receiver(vm))?;
    let text = range.and_then(|range| {
        let (start, end) = (
            byte_offset(whole, range.start),
            byte_offset(whole, range.end),
        );
        whole.as_str().get(start..end)
    });
    let is_match = |affix: &str| {
        text.is_some_and(|text| {
            if at_end {
                text.ends_with(affix)
            } else {
                text.starts_with(affix)
            }
        })
    };
    if let Some(affix) = vm.heap.str(affix) {
        return Ok(Value::bool(is_match(affix.as_str())));
    }
    let Some(affixes) = vm.tuple(affix) else {
        let given = vm.type_name(affix);
        return Err(Raised::type_error(format!(
            "{name} first arg must be str or a tuple of str, not {given}"
        )));
    };
    for (index, &affix) in affixes.iter().enumerate() {
        vm.check_stop()?;
        let Some(affix) = vm.heap.str(affix) else {
            vm.charge_items(index.saturating_add(1))?;
            let given = vm.type_name(affix);
            return Err(Raised::type_error(format!(
                "tuple for {name} must only contain str, not {given}"
            )));
        };
        if is_match(affix.as_str()) {
            vm.charge_items(index.saturating_add(1))?;
            return Ok(Value::TRUE);
        }
    }
    vm.charge_items(affixes.len())?;
    Ok(Value::FALSE)
}

/// `removeprefix` and `removesuffix`
pub fn remove_affix(vm: &mut Vm, args: Args, name: &str, at_end: bool) -> Result<Value, Raised> {
    let (value, affix) = (args.receiver(vm), args.required(vm, 1));
    let text = read(vm, value)?.as_str();
    let Some(affix) = vm.heap.str(affix) else {
        return Err(bad_argument(vm, name, "argument", affix));
    };
    let rest = if at_end {
        text.strip_suffix(affix.as_str())
    } else {
        text.strip_prefix(affix.as_str())
    };
    part_of(vm, value, rest.unwrap_or(text))
}

/// Many characters that `strip` removes, for a search that takes the same time for all of them.
struct CharTable {
    /// One bit for each ASCII character.
    ascii: u128,
    /// One bit for each other character. Empty if there are only ASCII characters.
    others: Vec<u64>,
}

impl CharTable {
    fn new(vm: &Vm, set: &str) -> Result<Self, Raised> {
        /// The number of all characters, in groups of 64.
        const GROUPS: usize = 0x11_0000 / 64;
        let mut ascii = 0_u128;
        let mut others: Vec<u64> = Vec::new();
        for character in set.chars() {
            vm.check_stop()?;
            if let Some(bit) = 1_u128.checked_shl(character.into()) {
                ascii |= bit;
                continue;
            }
            if others.is_empty() {
                vm.reserve(GROUPS.saturating_mul(size_of::<u64>()))?;
                others = vec![0; GROUPS];
            }
            let (group, bit) = Self::place(character);
            if let Some(group) = others.get_mut(group) {
                *group |= bit;
            }
        }
        Ok(Self { ascii, others })
    }

    /// The group and the bit of a character.
    fn place(character: char) -> (usize, u64) {
        let number = u32::from(character);
        let group = usize::try_from(number / 64).unwrap_or(usize::MAX);
        (group, 1_u64.wrapping_shl(number))
    }

    fn contains(&self, character: char) -> bool {
        if let Some(bit) = 1_u128.checked_shl(character.into()) {
            return self.ascii & bit != 0;
        }
        let (group, bit) = Self::place(character);
        self.others.get(group).is_some_and(|group| group & bit != 0)
    }
}

/// Removes characters at the start, at the end or at both.
#[inline]
fn trim(
    mut text: &str,
    (at_start, at_end): (bool, bool),
    is_removed: impl Fn(char) -> bool + Copy,
) -> &str {
    if at_start {
        text = text.trim_start_matches(is_removed);
    }
    if at_end {
        text = text.trim_end_matches(is_removed);
    }
    text
}

/// `strip`, `lstrip` and `rstrip`
pub fn strip(vm: &mut Vm, args: Args, name: &str, ends: (bool, bool)) -> Result<Value, Raised> {
    let value = args.receiver(vm);
    let set = args.get(vm, 1).filter(|&set| set != Value::NONE);
    if let Some(set) = set
        && vm.heap.str(set).is_none()
    {
        return Err(Raised::type_error(format!(
            "{name} arg must be None or str"
        )));
    }
    let size = read(vm, value)?.as_str().len();
    // At worst, a search looks at the whole set for each character. A table avoids that, but
    // it is slower for a few characters or a short text.
    let chars = set.and_then(|set| vm.heap.str(set));
    let is_long_search = chars.is_some_and(|s| size.saturating_mul(s.as_str().len()) > 0x1_0000);
    if let Some(chars) = chars.filter(|s| is_long_search && s.as_str().len() > 16) {
        vm.charge_items(chars.char_len())?;
    }
    let set = set
        .and_then(|set| vm.heap.str(set))
        .map(crate::heap::Str::as_str);
    let text = read(vm, value)?.as_str();
    let text = if text.len() > 4096 || is_long_search {
        let table = match set {
            Some(set) if is_long_search && set.len() > 16 => Some(CharTable::new(vm, set)?),
            _ => None,
        };
        let table = table.as_ref();
        let text = trim(text, ends, |character| {
            // This cannot return the request to stop. So it ends the search, and the check
            // below returns the request.
            vm.check_stop().is_ok()
                && match (set, table) {
                    (None, _) => characters::is_space(character),
                    (Some(set), None) => set.contains(character),
                    (_, Some(table)) => table.contains(character),
                }
        });
        vm.check_stop()?;
        text
    } else {
        trim(text, ends, |character| {
            set.map_or_else(
                || characters::is_space(character),
                |set| set.contains(character),
            )
        })
    };
    let result = part_of(vm, value, text)?;
    if vm.step_limit.is_some() {
        vm.charge_items(super::len(vm, value)?.saturating_sub(super::len(vm, result)?))?;
    }
    Ok(result)
}

/// `partition` and `rpartition`
pub fn partition(vm: &mut Vm, args: Args, from_end: bool) -> Result<Value, Raised> {
    let (value, separator) = (args.receiver(vm), args.required(vm, 1));
    let text = read(vm, value)?.as_str();
    let Some(part) = vm.heap.str(separator) else {
        return Err(must_be_str(vm, separator, ""));
    };
    let part = part.as_str();
    if part.is_empty() {
        return Err(Raised::value_error("empty separator"));
    }
    let at = if from_end {
        last_match(text, part)
    } else {
        first_match(text, part)
    };
    let parts = if let Some((before, after)) = cut(text, part, at) {
        [
            part_of(vm, value, before)?,
            // Like `value` below, this is the object itself, also if its class is a subclass
            // of `str`.
            separator,
            part_of(vm, value, after)?,
        ]
    } else {
        let empty = vm.heap.alloc_str_ascii("")?;
        if from_end {
            [empty, empty, value]
        } else {
            [value, empty, empty]
        }
    };
    vm.heap.alloc_tuple(&parts)
}

/// Adds an item to the vector of a new list.
fn push_item(vm: &Vm, items: &mut Vec<Value>, item: Value) -> Result<(), Raised> {
    if items.len() == items.capacity() {
        make_room(vm, items, 1)?;
    }
    items.push(item);
    Ok(())
}

#[inline(never)]
fn make_room(vm: &Vm, items: &mut Vec<Value>, more: usize) -> Result<(), Raised> {
    let count = items.len().saturating_add(more);
    vm.reserve(count.saturating_mul(size_of::<Value>()))?;
    let result = items.try_reserve(more);
    result.map_err(|_| Raised::memory_error())
}

/// How many bytes `CPython` uses for each character of a text.
fn character_size(text: &str) -> u8 {
    match text.chars().max().map_or(0, u32::from) {
        0..0x100 => 1,
        0x100..0x1_0000 => 2,
        _ => 4,
    }
}

/// Finds an ASCII byte in `text`, scanning a short prefix inline before falling back to
/// `str::find` for long spans.
#[inline]
fn find_ascii_byte(text: &str, byte: u8) -> Option<usize> {
    const NEAR: usize = 32;
    let bytes = text.as_bytes();
    let head = bytes.get(..bytes.len().min(NEAR)).unwrap_or(bytes);
    for (index, &other) in head.iter().enumerate() {
        if other == byte {
            return Some(index);
        }
    }
    if bytes.len() <= NEAR {
        return None;
    }
    text.find(char::from(byte))
}

/// Fast path for `str.split(sep, maxsplit)` when the receiver is an exact ASCII `str`
/// and `sep` is a single ASCII byte.
fn split_ascii_byte(vm: &mut Vm, value: Value, sep: u8, limit: usize) -> Result<Value, Raised> {
    vm.check_stop()?;
    let rest = read(vm, value)?.as_str();
    let matches = if limit == 0 {
        0
    } else {
        rest.bytes().filter(|&other| other == sep).count()
    };
    let count = matches.min(limit).saturating_add(1);
    vm.charge_items(count)?;
    if count == 1 {
        return list::try_new(vm, vec![value]);
    }
    let rest = read(vm, value)?.as_str();
    let mut items = Vec::new();
    make_room(vm, &mut items, count)?;
    let mut tail = rest;
    let mut remaining = limit;
    let mut until_check: u32 = 256;
    while remaining > 0 {
        let Some(offset) = find_ascii_byte(tail, sep) else {
            break;
        };
        let (part, after) = tail.split_at_checked(offset).unwrap_or((tail, ""));
        items.push(vm.heap.alloc_str_with_chars(part, part.len())?);
        tail = after.get(1..).unwrap_or_default();
        remaining = remaining.saturating_sub(1);
        until_check = until_check.saturating_sub(1);
        if until_check == 0 {
            vm.check_stop()?;
            until_check = 256;
        }
    }
    items.push(vm.heap.alloc_str_with_chars(tail, tail.len())?);
    list::try_new(vm, items)
}

/// `split` and `rsplit`
pub fn split(vm: &mut Vm, args: Args, from_end: bool) -> Result<Value, Raised> {
    let limit = match args.get(vm, 2) {
        None => usize::MAX,
        // A negative number stands for no limit.
        Some(limit) => usize::try_from(index_argument(vm, limit)?).unwrap_or(usize::MAX),
    };
    let value = args.receiver(vm);
    let separator = match args.get(vm, 1) {
        None | Some(Value::NONE) => None,
        Some(separator) => match vm.heap.str(separator) {
            Some(text) if text.as_str().is_empty() => {
                return Err(Raised::value_error("empty separator"));
            }
            Some(text) => Some(text.as_str()),
            None => return Err(must_be_str(vm, separator, " or None")),
        },
    };
    if !from_end
        && let Some(separator) = separator
        && let [sep] = *separator.as_bytes()
        && let Some(whole) = vm.heap.str_exact(value)
        && whole.is_ascii()
    {
        return split_ascii_byte(vm, value, sep, limit);
    }
    let rest = read(vm, value)?.as_str();
    let mut items = Vec::new();
    if let Some(separator) = separator
        && vm.type_of(value) != TypeId::STR
        && (character_size(rest) < character_size(separator)
            || rest.chars().count() < separator.chars().count())
    {
        // `CPython` sees at once that there is no match, and does not copy the text. A program
        // notices this only by its class.
        vm.charge_step()?;
        push_item(vm, &mut items, value)?;
        return list::try_new(vm, items);
    }
    if let Some(separator) = separator.filter(|separator| separator.len() == 1) {
        // Counting is cheap here, and the list gets no unused memory.
        let count = count_matches(vm, rest, separator)?
            .min(limit)
            .saturating_add(1);
        make_room(vm, &mut items, count)?;
    }
    // After charging, borrow the remaining prefix or suffix again by length.
    let mut remaining = rest.len();
    let separator = args.get(vm, 1).filter(|&value| value != Value::NONE);
    loop {
        vm.check_stop()?;
        let text = read(vm, value)?.as_str();
        let mut rest = if from_end {
            text.get(..remaining)
        } else {
            text.get(text.len().saturating_sub(remaining)..)
        }
        .unwrap_or_default();
        let separator = separator
            .and_then(|value| vm.heap.str(value))
            .map(crate::heap::Str::as_str);
        let is_last = items.len() >= limit;
        let parts = if let Some(separator) = separator {
            let at = match (is_last, from_end) {
                (true, _) => None,
                (_, true) => last_match(rest, separator),
                (_, false) => first_match(rest, separator),
            };
            cut(rest, separator, at)
        } else {
            rest = if from_end {
                rest.trim_end_matches(characters::is_space)
            } else {
                rest.trim_start_matches(characters::is_space)
            };
            if rest.is_empty() {
                break;
            }
            match (is_last, from_end) {
                (true, _) => None,
                (_, true) => rest.rsplit_once(characters::is_space),
                (_, false) => rest.split_once(characters::is_space),
            }
        };
        let (item, others) = match parts {
            None => (rest, None),
            Some((before, after)) if from_end => (after, Some(before)),
            Some((before, after)) => (before, Some(after)),
        };
        let next = others.map(str::len);
        let item = part_of(vm, value, item)?;
        vm.charge_step()?;
        push_item(vm, &mut items, item)?;
        let Some(next) = next else {
            break;
        };
        remaining = next;
    }
    if from_end {
        items.reverse();
    }
    list::try_new(vm, items)
}

/// The characters that end a line, apart from `\r\n`.
const fn ends_line(character: char) -> bool {
    matches!(
        character,
        '\n'..='\r' | '\u{1c}'..='\u{1e}' | '\u{85}' | '\u{2028}' | '\u{2029}'
    )
}

pub fn split_lines(vm: &mut Vm, args: Args) -> Result<Value, Raised> {
    let keep_ends = match args.get(vm, 1) {
        None => false,
        Some(keep_ends) => vm.truth(keep_ends)?,
    };
    let value = args.receiver(vm);
    let mut start = 0_usize;
    let mut items = Vec::new();
    while start < read(vm, value)?.as_str().len() {
        vm.check_stop()?;
        vm.charge_step()?;
        let rest = read(vm, value)?.as_str().get(start..).unwrap_or_default();
        let end = rest.find(ends_line).unwrap_or(rest.len());
        let (line, others) = rest.split_at_checked(end).unwrap_or((rest, ""));
        let end_length = if others.starts_with("\r\n") {
            2
        } else {
            others.chars().next().map_or(0, char::len_utf8)
        };
        let with_end = end.saturating_add(end_length);
        let line = if keep_ends {
            rest.get(..with_end).unwrap_or(line)
        } else {
            line
        };
        push_item(vm, &mut items, part_of(vm, value, line)?)?;
        start = start.saturating_add(with_end);
    }
    list::try_new(vm, items)
}

pub fn join(vm: &mut Vm, args: Args) -> Result<Value, Raised> {
    let iterable = args.required(vm, 1);
    if let Some(items) = list::exact_items(vm, iterable) {
        vm.charge_items(items.len())?;
        return join_items(vm, args.receiver(vm), iterable);
    }
    let iterator = vm.iter(iterable).map_err(|raised| {
        if vm.is_error(&raised, ErrorKind::TypeError) {
            Raised::type_error("can only join an iterable")
        } else {
            raised
        }
    })?;
    let items = vm.with_roots(&[iterator], |vm| vm.list_from(iterator))?;
    join_items(vm, args.receiver(vm), items)
}

/// `items` is an exact list or tuple.
fn join_items(vm: &Vm, separator: Value, items: Value) -> Result<Value, Raised> {
    let separator = read(vm, separator)?;
    let items = list::exact_items(vm, items).unwrap_or_default();
    let gaps = items.len().saturating_sub(1);
    let mut bytes = separator.as_str().len().saturating_mul(gaps);
    let mut chars = separator.char_len().saturating_mul(gaps);
    for (index, &item) in items.iter().enumerate() {
        vm.check_stop()?;
        let Some(text) = vm.heap.str(item) else {
            let given = vm.type_name(item);
            return Err(Raised::type_error(format!(
                "sequence item {index}: expected str instance, {given} found"
            )));
        };
        bytes = bytes.saturating_add(text.as_str().len());
        chars = chars.saturating_add(text.char_len());
    }
    if let &[item] = items
        && vm.type_of(item) == TypeId::STR
    {
        return Ok(item);
    }
    build(vm, bytes, chars, &mut |target| {
        for (index, &item) in items.iter().enumerate() {
            vm.check_stop()?;
            if index > 0 {
                write(target, separator.as_str())?;
            }
            write(target, read(vm, item)?.as_str())?;
        }
        Ok(())
    })
}

/// Byte offsets of matches found in a single pass. Most calls have few matches and stay on
/// the stack; larger counts spill into a heap vector checked against the memory limit.
pub struct MatchOffsets {
    inline: [u32; 16],
    len: usize,
    heap: Vec<u32>,
}

impl MatchOffsets {
    pub const fn new() -> Self {
        Self {
            inline: [0; 16],
            len: 0,
            heap: Vec::new(),
        }
    }

    #[inline]
    pub const fn len(&self) -> usize {
        if self.heap.is_empty() {
            self.len
        } else {
            self.heap.len()
        }
    }

    #[inline]
    pub const fn is_empty(&self) -> bool {
        self.len() == 0
    }

    #[inline]
    pub fn as_slice(&self) -> &[u32] {
        if self.heap.is_empty() {
            self.inline.get(..self.len).unwrap_or_default()
        } else {
            self.heap.as_slice()
        }
    }

    #[inline]
    pub fn push(&mut self, vm: &Vm, offset: usize) -> Result<(), Raised> {
        let Ok(offset) = u32::try_from(offset) else {
            return Err(Raised::memory_error());
        };
        if self.heap.is_empty() {
            if let Some(slot) = self.inline.get_mut(self.len) {
                *slot = offset;
                self.len = self.len.saturating_add(1);
                return Ok(());
            }
            return self.spill(vm, offset);
        }
        if self.heap.len() == self.heap.capacity() {
            grow_offsets(vm, &mut self.heap)?;
        }
        self.heap.push(offset);
        Ok(())
    }

    #[cold]
    #[inline(never)]
    fn spill(&mut self, vm: &Vm, offset: u32) -> Result<(), Raised> {
        let existing = self.inline.get(..self.len).unwrap_or_default();
        let capacity = existing.len().saturating_mul(2).max(64);
        vm.reserve(capacity.saturating_mul(size_of::<u32>()))?;
        self.heap
            .try_reserve(capacity)
            .map_err(|_| Raised::memory_error())?;
        self.heap.extend_from_slice(existing);
        self.heap.push(offset);
        Ok(())
    }
}

#[cold]
#[inline(never)]
fn grow_offsets(vm: &Vm, items: &mut Vec<u32>) -> Result<(), Raised> {
    let needed = items.len().saturating_add(1);
    vm.reserve(needed.saturating_mul(size_of::<u32>()))?;
    items.try_reserve(1).map_err(|_| Raised::memory_error())
}

/// Finds the first occurrence of `needle` in `haystack`, scanning 8 bytes per step.
#[inline]
pub fn find_byte(haystack: &[u8], needle: u8) -> Option<usize> {
    const LO: u64 = 0x0101_0101_0101_0101;
    const HI: u64 = 0x8080_8080_8080_8080;
    let splat = u64::from(needle).wrapping_mul(LO);
    let (chunks, tail) = haystack.as_chunks::<8>();
    for (index, &chunk) in chunks.iter().enumerate() {
        let word = u64::from_le_bytes(chunk) ^ splat;
        let zero = word.wrapping_sub(LO) & !word & HI;
        if zero != 0 {
            let offset = usize::try_from(zero.trailing_zeros() / 8).unwrap_or(0);
            return Some(index.saturating_mul(8).saturating_add(offset));
        }
    }
    let base = chunks.len().saturating_mul(8);
    tail.iter()
        .position(|&byte| byte == needle)
        .map(|offset| base.saturating_add(offset))
}

/// Finds up to `limit` non-overlapping occurrences of non-empty `old_text` in a single pass.
fn collect_matches(
    vm: &Vm,
    text: &str,
    old_text: &str,
    limit: usize,
) -> Result<MatchOffsets, Raised> {
    let mut offsets = MatchOffsets::new();
    let haystack = text.as_bytes();
    let needle = old_text.as_bytes();
    let Some(&first) = needle.first() else {
        return Ok(offsets);
    };
    let mut pos = 0_usize;
    let mut until_check: u32 = 256;
    if first >= 0x80 {
        // Non-ASCII UTF-8 lead bytes (such as 0xC3) collide across many characters; use Two-Way.
        for (offset, _) in text.match_indices(old_text).take(limit) {
            offsets.push(vm, offset)?;
            until_check = until_check.saturating_sub(1);
            if until_check == 0 {
                vm.check_stop()?;
                until_check = 256;
            }
        }
        return Ok(offsets);
    }
    if needle.len() == 1 {
        while offsets.len() < limit {
            let rest = haystack.get(pos..).unwrap_or_default();
            let Some(skipped) = find_byte(rest, first) else {
                break;
            };
            let at = pos.saturating_add(skipped);
            offsets.push(vm, at)?;
            pos = at.saturating_add(1);
            until_check = until_check.saturating_sub(1);
            if until_check == 0 {
                vm.check_stop()?;
                until_check = 256;
            }
        }
        return Ok(offsets);
    }
    let mut false_positives: u32 = 0;
    while offsets.len() < limit {
        let rest = haystack.get(pos..).unwrap_or_default();
        if rest.len() < needle.len() {
            break;
        }
        let Some(skipped) = find_byte(rest, first) else {
            break;
        };
        let at = pos.saturating_add(skipped);
        let tail = haystack.get(at..).unwrap_or_default();
        if tail.len() < needle.len() {
            break;
        }
        if tail.starts_with(needle) {
            offsets.push(vm, at)?;
            pos = at.saturating_add(needle.len());
            until_check = until_check.saturating_sub(1);
            if until_check == 0 {
                vm.check_stop()?;
                until_check = 256;
            }
        } else {
            pos = at.saturating_add(1);
            false_positives = false_positives.saturating_add(1);
            // Fall back to linear Two-Way search on repetitive inputs with many partial hits.
            if false_positives >= 16 {
                if let Some(rest_str) = text.get(pos..) {
                    let remaining = limit.saturating_sub(offsets.len());
                    for (offset, _) in rest_str.match_indices(old_text).take(remaining) {
                        offsets.push(vm, pos.saturating_add(offset))?;
                        until_check = until_check.saturating_sub(1);
                        if until_check == 0 {
                            vm.check_stop()?;
                            until_check = 256;
                        }
                    }
                }
                break;
            }
        }
    }
    Ok(offsets)
}

/// `str.replace` looks for this many matches at a time. So it never keeps more than 4 MB of
/// offsets, however long the text is. Longer lists cost a second search, which takes about half
/// as long again. Debug builds use short ones, so that small tests need several.
const MATCHES_AT_ONCE: usize = if cfg!(debug_assertions) {
    1_000
} else {
    1 << 20
};

/// Where the last match ends.
fn end_of_last(offsets: &MatchOffsets, old_text: &str) -> usize {
    offsets.as_slice().last().map_or(0, |&at| {
        usize::try_from(at)
            .unwrap_or(0)
            .saturating_add(old_text.len())
    })
}

/// `str.replace("", new, count)` when `limit > 0` and `new` is non-empty.
fn replace_empty(
    vm: &Vm,
    whole: &crate::heap::Str,
    new: &crate::heap::Str,
    limit: usize,
) -> Result<Value, Raised> {
    let (text, new_text) = (whole.as_str(), new.as_str());
    let mut count = 1_usize;
    let mut until_check: u32 = 256;
    for _ in text.chars().take(limit.saturating_sub(1)) {
        count = count.saturating_add(1);
        until_check = until_check.saturating_sub(1);
        if until_check == 0 {
            vm.check_stop()?;
            until_check = 256;
        }
    }
    let bytes = text
        .len()
        .saturating_add(new_text.len().saturating_mul(count));
    let chars = whole
        .char_len()
        .saturating_add(new.char_len().saturating_mul(count));
    build(vm, bytes, chars, &mut |target| {
        let mut rest = text;
        let mut until_check: u32 = 256;
        for _ in 0..count {
            until_check = until_check.saturating_sub(1);
            if until_check == 0 {
                vm.check_stop()?;
                until_check = 256;
            }
            write(target, new_text)?;
            // After the last character, this adds nothing more.
            let length = rest.chars().next().map_or(0, char::len_utf8);
            let (character, others) = rest.split_at_checked(length).unwrap_or(("", rest));
            write(target, character)?;
            rest = others;
        }
        write(target, rest)
    })
}

pub fn replace(vm: &mut Vm, args: Args) -> Result<Value, Raised> {
    let (value, old_val, new_val) = (
        args.receiver(vm),
        args.required(vm, 1),
        args.required(vm, 2),
    );
    let (whole, old, new, limit) = if let Some(limit_val) = args.positional(vm, 3) {
        for (argument, position) in [(old_val, "argument 1"), (new_val, "argument 2")] {
            if vm.heap.str(argument).is_none() {
                return Err(bad_argument(vm, "replace", position, argument));
            }
        }
        let limit = usize::try_from(index_argument(vm, limit_val)?).unwrap_or(usize::MAX);
        (
            read(vm, value)?,
            read(vm, old_val)?,
            read(vm, new_val)?,
            limit,
        )
    } else {
        let Some(old) = vm.heap.str(old_val) else {
            return Err(bad_argument(vm, "replace", "argument 1", old_val));
        };
        let Some(new) = vm.heap.str(new_val) else {
            return Err(bad_argument(vm, "replace", "argument 2", new_val));
        };
        (read(vm, value)?, old, new, usize::MAX)
    };
    vm.check_stop()?;
    let (text, old_text, new_text) = (whole.as_str(), old.as_str(), new.as_str());
    if limit == 0 || old_text == new_text {
        return unchanged(vm, value);
    }
    if old_text.is_empty() {
        vm.charge_items(whole.char_len().saturating_add(1).min(limit))?;
        return replace_empty(vm, read(vm, value)?, read(vm, new_val)?, limit);
    }
    if old_text.len() > text.len() {
        return unchanged(vm, value);
    }
    let mut offsets = collect_matches(vm, text, old_text, limit.min(MATCHES_AT_ONCE))?;
    if offsets.is_empty() {
        return unchanged(vm, value);
    }
    let mut count = offsets.len();
    if count == MATCHES_AT_ONCE {
        // The length of the result must be known first, so this only counts the other matches.
        let mut rest = text
            .get(end_of_last(&offsets, old_text)..)
            .unwrap_or_default();
        while count < limit {
            let wanted = limit.saturating_sub(count).min(MATCHES_AT_ONCE);
            let more = collect_matches(vm, rest, old_text, wanted)?;
            count = count.saturating_add(more.len());
            if more.len() < wanted {
                break;
            }
            rest = rest.get(end_of_last(&more, old_text)..).unwrap_or_default();
        }
    }
    let new_length = |whole: usize, old: usize, new: usize| {
        whole
            .saturating_sub(old.saturating_mul(count))
            .saturating_add(new.saturating_mul(count))
    };
    let bytes = new_length(text.len(), old_text.len(), new_text.len());
    let chars = new_length(whole.char_len(), old.char_len(), new.char_len());
    vm.charge_items(count)?;
    let text = read(vm, value)?.as_str();
    let old_text = read(vm, old_val)?.as_str();
    let new_text = read(vm, new_val)?.as_str();
    build(vm, bytes, chars, &mut |target| {
        let (mut rest, mut left) = (text, count);
        loop {
            let mut cursor = 0_usize;
            let mut until_check: u32 = 256;
            for &offset in offsets.as_slice() {
                let offset = usize::try_from(offset).unwrap_or(0);
                until_check = until_check.saturating_sub(1);
                if until_check == 0 {
                    vm.check_stop()?;
                    until_check = 256;
                }
                write(target, rest.get(cursor..offset).unwrap_or_default())?;
                write(target, new_text)?;
                cursor = offset.saturating_add(old_text.len());
            }
            rest = rest.get(cursor..).unwrap_or_default();
            left = left.saturating_sub(offsets.len());
            if left == 0 || offsets.is_empty() {
                return write(target, rest);
            }
            offsets = collect_matches(vm, rest, old_text, left.min(MATCHES_AT_ONCE))?;
        }
    })
}
