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
        Search::Count => return count_matches(vm, text, part).map(Some),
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
    Ok(position.map_or(Value::from_i32(-1), |position| vm.int(position)))
}

pub fn count(vm: &mut Vm, args: Args) -> Result<Value, Raised> {
    let count = search(vm, args, "count", Search::Count)?;
    Ok(vm.int(count.unwrap_or(0)))
}

/// `index` and `rindex` raise an error for a missing part.
pub fn index(vm: &mut Vm, args: Args, name: &str, what: Search) -> Result<Value, Raised> {
    let position = search(vm, args, name, what)?;
    let position = position.ok_or_else(|| Raised::value_error("substring not found"))?;
    Ok(vm.int(position))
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
    for &affix in affixes {
        vm.check_stop()?;
        let Some(affix) = vm.heap.str(affix) else {
            let given = vm.type_name(affix);
            return Err(Raised::type_error(format!(
                "tuple for {name} must only contain str, not {given}"
            )));
        };
        if is_match(affix.as_str()) {
            return Ok(Value::TRUE);
        }
    }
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
    let set = match args.get(vm, 1) {
        None | Some(Value::NONE) => None,
        Some(set) => match vm.heap.str(set) {
            Some(set) => Some(set.as_str()),
            None => {
                return Err(Raised::type_error(format!(
                    "{name} arg must be None or str"
                )));
            }
        },
    };
    let text = read(vm, value)?.as_str();
    // At worst, a search looks at the whole set for each character. A table avoids that, but
    // it is slower for a few characters or a short text.
    let is_long_search = set.is_some_and(|set| text.len().saturating_mul(set.len()) > 0x1_0000);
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
    part_of(vm, value, text)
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
fn split_ascii_byte(
    vm: &Vm,
    value: Value,
    rest: &str,
    sep: u8,
    limit: usize,
) -> Result<Value, Raised> {
    vm.check_stop()?;
    if limit == 0 {
        return Ok(list::new(vm, vec![value]));
    }
    let matches = rest.bytes().filter(|&other| other == sep).count();
    if matches == 0 {
        return Ok(list::new(vm, vec![value]));
    }
    let count = matches.min(limit).saturating_add(1);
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
    Ok(list::new(vm, items))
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
        return split_ascii_byte(vm, value, whole.as_str(), sep, limit);
    }
    let mut rest = read(vm, value)?.as_str();
    let mut items = Vec::new();
    if let Some(separator) = separator
        && vm.type_of(value) != TypeId::STR
        && (character_size(rest) < character_size(separator)
            || rest.chars().count() < separator.chars().count())
    {
        // `CPython` sees at once that there is no match, and does not copy the text. A program
        // notices this only by its class.
        push_item(vm, &mut items, value)?;
        return Ok(list::new(vm, items));
    }
    if let Some(separator) = separator.filter(|separator| separator.len() == 1) {
        // Counting is cheap here, and the list gets no unused memory.
        let count = count_matches(vm, rest, separator)?
            .min(limit)
            .saturating_add(1);
        make_room(vm, &mut items, count)?;
    }
    loop {
        vm.check_stop()?;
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
        push_item(vm, &mut items, part_of(vm, value, item)?)?;
        let Some(others) = others else {
            break;
        };
        rest = others;
    }
    if from_end {
        items.reverse();
    }
    Ok(list::new(vm, items))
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
    let mut rest = read(vm, value)?.as_str();
    let mut items = Vec::new();
    while !rest.is_empty() {
        vm.check_stop()?;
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
        rest = rest.get(with_end..).unwrap_or_default();
    }
    Ok(list::new(vm, items))
}

pub fn join(vm: &mut Vm, args: Args) -> Result<Value, Raised> {
    let iterable = args.required(vm, 1);
    if list::exact_items(vm, iterable).is_some() {
        return join_items(vm, args.receiver(vm), iterable);
    }
    let iterator = vm.iter(iterable).map_err(|raised| {
        if raised.is(ErrorKind::TypeError) {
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
    pub fn clear(&mut self) {
        self.len = 0;
        self.heap.clear();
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

/// `str.replace` collects at most this many match offsets at a time (256 KiB) so large
/// inputs do not grow an offset list proportionally to the match count.
const MAX_STORED_MATCHES: usize = 65_536;

/// Checks whether `haystack[at..]` starts with `needle` when `haystack[at] == needle[0]`.
#[inline]
fn matches_tail(haystack: &[u8], at: usize, rest_needle: &[u8]) -> bool {
    let start = at.saturating_add(1);
    match *rest_needle {
        [] => true,
        [b1] => haystack.get(start) == Some(&b1),
        [b1, b2] => haystack.get(start..start.saturating_add(2)) == Some(&[b1, b2]),
        [b1, b2, b3] => haystack.get(start..start.saturating_add(3)) == Some(&[b1, b2, b3]),
        _ => haystack
            .get(start..)
            .is_some_and(|tail| tail.starts_with(rest_needle)),
    }
}

/// Scans `text` for up to `limit` occurrences of single ASCII byte `byte` in one SWAR pass.
#[inline]
fn scan_single_byte(
    vm: &Vm,
    haystack: &[u8],
    byte: u8,
    limit: usize,
    mut on_match: impl FnMut(usize) -> Result<(), Raised>,
) -> Result<(), Raised> {
    const LO: u64 = 0x0101_0101_0101_0101;
    const HI: u64 = 0x8080_8080_8080_8080;

    let splat = u64::from(byte).wrapping_mul(LO);
    let (chunks, tail) = haystack.as_chunks::<8>();
    let mut found = 0_usize;
    let mut until_check: u32 = 256;
    for (chunk_idx, &chunk) in chunks.iter().enumerate() {
        let word = u64::from_le_bytes(chunk) ^ splat;
        let mut zero = word.wrapping_sub(LO) & !word & HI;
        if zero != 0 {
            let base = chunk_idx.saturating_mul(8);
            while zero != 0 {
                let offset = usize::try_from(zero.trailing_zeros() / 8).unwrap_or(0);
                zero &= zero.wrapping_sub(1);
                on_match(base.saturating_add(offset))?;
                found = found.saturating_add(1);
                if found >= limit {
                    return Ok(());
                }
                until_check = until_check.saturating_sub(1);
                if until_check == 0 {
                    vm.check_stop()?;
                    until_check = 256;
                }
            }
        }
        if chunk_idx & 0x1FFF == 0x1FFF {
            vm.check_stop()?;
        }
    }
    let tail_start = chunks.len().saturating_mul(8);
    for (offset, &other) in tail.iter().enumerate() {
        if other == byte {
            on_match(tail_start.saturating_add(offset))?;
            found = found.saturating_add(1);
            if found >= limit {
                return Ok(());
            }
        }
    }
    Ok(())
}

/// Scans `text` for up to `limit` non-overlapping occurrences of non-empty `old_text` in a
/// single SWAR pass, falling back to `str::match_indices` if partial hits are frequent.
#[inline]
fn scan_matches(
    vm: &Vm,
    text: &str,
    old_text: &str,
    limit: usize,
    mut on_match: impl FnMut(usize) -> Result<(), Raised>,
) -> Result<(), Raised> {
    const LO: u64 = 0x0101_0101_0101_0101;
    const HI: u64 = 0x8080_8080_8080_8080;

    if limit == 0 || old_text.len() > text.len() {
        return Ok(());
    }
    let haystack = text.as_bytes();
    let needle = old_text.as_bytes();
    let Some((&first, rest_needle)) = needle.split_first() else {
        return Ok(());
    };
    if rest_needle.is_empty() {
        return scan_single_byte(vm, haystack, first, limit, on_match);
    }
    let splat = u64::from(first).wrapping_mul(LO);
    let (chunks, _) = haystack.as_chunks::<8>();
    let mut chunk_idx = 0_usize;
    let mut min_pos = 0_usize;
    let mut found = 0_usize;
    let mut false_positives: u32 = 0;
    let mut until_check: u32 = 256;

    while let Some(&chunk) = chunks.get(chunk_idx) {
        let word = u64::from_le_bytes(chunk) ^ splat;
        let mut zero = word.wrapping_sub(LO) & !word & HI;
        if zero != 0 {
            let base = chunk_idx.saturating_mul(8);
            while zero != 0 {
                let offset = usize::try_from(zero.trailing_zeros() / 8).unwrap_or(0);
                zero &= zero.wrapping_sub(1);
                let at = base.saturating_add(offset);
                if at < min_pos {
                    continue;
                }
                if matches_tail(haystack, at, rest_needle) {
                    on_match(at)?;
                    found = found.saturating_add(1);
                    if found >= limit {
                        return Ok(());
                    }
                    min_pos = at.saturating_add(needle.len());
                    until_check = until_check.saturating_sub(1);
                    if until_check == 0 {
                        vm.check_stop()?;
                        until_check = 256;
                    }
                } else {
                    false_positives = false_positives.saturating_add(1);
                    if false_positives >= 16 {
                        // Advance past any UTF-8 continuation bytes so `text.get(resume..)` starts
                        // on a valid character boundary even when `first >= 0x80`.
                        let mut resume = at.saturating_add(1);
                        while haystack
                            .get(resume)
                            .is_some_and(|&byte| byte & 0xC0 == 0x80)
                        {
                            resume = resume.saturating_add(1);
                        }
                        if let Some(rest_str) = text.get(resume..) {
                            let remaining = limit.saturating_sub(found);
                            for (rel, _) in rest_str.match_indices(old_text).take(remaining) {
                                on_match(resume.saturating_add(rel))?;
                                until_check = until_check.saturating_sub(1);
                                if until_check == 0 {
                                    vm.check_stop()?;
                                    until_check = 256;
                                }
                            }
                        }
                        return Ok(());
                    }
                }
            }
        }
        chunk_idx = chunk_idx.saturating_add(1);
        if needle.len() > 8 {
            let skip_to = min_pos / 8;
            if skip_to > chunk_idx {
                chunk_idx = skip_to;
            }
        }
        if chunk_idx & 0x1FFF == 0x1FFF {
            vm.check_stop()?;
        }
    }

    let mut at = chunks.len().saturating_mul(8).max(min_pos);
    let end = haystack.len().saturating_sub(needle.len());
    while at <= end {
        if haystack.get(at) == Some(&first) && matches_tail(haystack, at, rest_needle) {
            on_match(at)?;
            found = found.saturating_add(1);
            if found >= limit {
                return Ok(());
            }
            at = at.saturating_add(needle.len());
        } else {
            at = at.saturating_add(1);
        }
    }
    Ok(())
}

/// Finds up to `limit` non-overlapping occurrences of non-empty `old_text` into `offsets`.
fn collect_matches_into(
    vm: &Vm,
    text: &str,
    old_text: &str,
    limit: usize,
    offsets: &mut MatchOffsets,
) -> Result<(), Raised> {
    offsets.clear();
    scan_matches(vm, text, old_text, limit, |at| offsets.push(vm, at))
}

fn end_of_last(offsets: &MatchOffsets, old_text: &str) -> usize {
    offsets.as_slice().last().map_or(0, |&at| {
        usize::try_from(at)
            .unwrap_or(0)
            .saturating_add(old_text.len())
    })
}

/// Counts occurrences of a short non-overlapping needle (`1..=3` bytes where `needle[0]` does
/// not appear in `needle[1..]`) in chunked SWAR / vectorizable loops.
fn count_short_non_overlapping(
    vm: &Vm,
    bytes: &[u8],
    needle: &[u8],
) -> Result<Option<usize>, Raised> {
    const LO: u64 = 0x0101_0101_0101_0101;
    const HI: u64 = 0x8080_8080_8080_8080;
    // 255 * 8 bytes so no byte lane in the `u64` accumulator can carry inside one block.
    const BLOCK: usize = 255 * 8;
    let Some((&b0, rest)) = needle.split_first() else {
        return Ok(None);
    };
    if needle.len() > 3 || rest.contains(&b0) {
        return Ok(None);
    }
    let mut total = 0_usize;
    let mut pos = 0_usize;
    let mut blocks = 0_usize;
    let len = needle.len();
    while pos.saturating_add(len) <= bytes.len() {
        if blocks.is_multiple_of(32) {
            vm.check_stop()?;
        }
        blocks = blocks.saturating_add(1);
        let count = bytes
            .len()
            .saturating_sub(pos)
            .saturating_sub(len)
            .saturating_add(1)
            .min(BLOCK);
        let s0 = bytes
            .get(pos..pos.saturating_add(count))
            .unwrap_or_default();
        let hits = match *needle {
            [x0] => {
                let (c0, r0) = s0.as_chunks::<8>();
                let m0 = u64::from(x0).wrapping_mul(LO);
                let mut acc = 0_u64;
                for &a in c0 {
                    let word = u64::from_le_bytes(a) ^ m0;
                    let zero = word.wrapping_sub(LO) & !word & HI;
                    acc = acc.wrapping_add(zero >> 7);
                }
                let mut sum: usize = acc.to_le_bytes().into_iter().map(usize::from).sum();
                for &u in r0 {
                    sum = sum.saturating_add(usize::from(u == x0));
                }
                sum
            }
            [x0, x1] => {
                let s1 = bytes
                    .get(pos.saturating_add(1)..pos.saturating_add(1).saturating_add(count))
                    .unwrap_or_default();
                let (c0, r0) = s0.as_chunks::<8>();
                let (c1, r1) = s1.as_chunks::<8>();
                let m0 = u64::from(x0).wrapping_mul(LO);
                let m1 = u64::from(x1).wrapping_mul(LO);
                let mut acc = 0_u64;
                for (&a, &b) in c0.iter().zip(c1) {
                    let word = (u64::from_le_bytes(a) ^ m0) | (u64::from_le_bytes(b) ^ m1);
                    let zero = word.wrapping_sub(LO) & !word & HI;
                    acc = acc.wrapping_add(zero >> 7);
                }
                let mut sum: usize = acc.to_le_bytes().into_iter().map(usize::from).sum();
                for (&u, &v) in r0.iter().zip(r1) {
                    sum = sum.saturating_add(usize::from(u == x0 && v == x1));
                }
                sum
            }
            [x0, x1, x2] => {
                let s1 = bytes
                    .get(pos.saturating_add(1)..pos.saturating_add(1).saturating_add(count))
                    .unwrap_or_default();
                let s2 = bytes
                    .get(pos.saturating_add(2)..pos.saturating_add(2).saturating_add(count))
                    .unwrap_or_default();
                let (c0, r0) = s0.as_chunks::<8>();
                let (c1, r1) = s1.as_chunks::<8>();
                let (c2, r2) = s2.as_chunks::<8>();
                let m0 = u64::from(x0).wrapping_mul(LO);
                let m1 = u64::from(x1).wrapping_mul(LO);
                let m2 = u64::from(x2).wrapping_mul(LO);
                let mut acc = 0_u64;
                for ((&a, &b), &c) in c0.iter().zip(c1).zip(c2) {
                    let word = (u64::from_le_bytes(a) ^ m0)
                        | (u64::from_le_bytes(b) ^ m1)
                        | (u64::from_le_bytes(c) ^ m2);
                    let zero = word.wrapping_sub(LO) & !word & HI;
                    acc = acc.wrapping_add(zero >> 7);
                }
                let mut sum: usize = acc.to_le_bytes().into_iter().map(usize::from).sum();
                for ((&u, &v), &w) in r0.iter().zip(r1).zip(r2) {
                    sum = sum.saturating_add(usize::from(u == x0 && v == x1 && w == x2));
                }
                sum
            }
            _ => return Ok(None),
        };
        total = total.saturating_add(hits);
        pos = pos.saturating_add(count);
    }
    Ok(Some(total))
}

/// Counts matches beyond `first` without storing their offsets.
#[cold]
#[inline(never)]
fn count_remaining(
    vm: &Vm,
    text: &str,
    old_text: &str,
    first: &MatchOffsets,
    limit: usize,
) -> Result<usize, Raised> {
    let start = end_of_last(first, old_text);
    let rest = text.get(start..).unwrap_or_default();
    let remaining = limit.saturating_sub(first.len());
    if remaining == 0 || old_text.len() > rest.len() {
        return Ok(first.len());
    }
    if remaining >= rest.len()
        && let Some(hits) = count_short_non_overlapping(vm, rest.as_bytes(), old_text.as_bytes())?
    {
        return Ok(first.len().saturating_add(hits));
    }
    let mut total = first.len();
    scan_matches(vm, rest, old_text, remaining, |_| {
        total = total.saturating_add(1);
        Ok(())
    })?;
    Ok(total)
}

/// Writes all matches in `offsets` from `text` into `target`, returning the byte offset
/// immediately after the last written match.
#[inline]
fn write_offsets(
    vm: &Vm,
    target: &mut crate::heap::StrWriter<'_>,
    text: &str,
    old_len: usize,
    new_text: &str,
    offsets: &[u32],
) -> Result<usize, Raised> {
    let mut cursor = 0_usize;
    let mut until_check: u32 = 256;
    for &offset in offsets {
        until_check = until_check.saturating_sub(1);
        if until_check == 0 {
            vm.check_stop()?;
            until_check = 256;
        }
        let at = usize::try_from(offset).unwrap_or(0);
        if at > cursor {
            write(target, text.get(cursor..at).unwrap_or_default())?;
        }
        write(target, new_text)?;
        cursor = at.saturating_add(old_len);
    }
    Ok(cursor)
}

/// Streams replacements past `first` into `target` in L1-sized batches, reusing `offsets`.
#[cold]
#[inline(never)]
fn write_remaining(
    vm: &Vm,
    target: &mut crate::heap::StrWriter<'_>,
    mut rest: &str,
    old_text: &str,
    new_text: &str,
    mut left: usize,
    offsets: &mut MatchOffsets,
) -> Result<(), Raised> {
    const WRITE_BATCH: usize = 8_192;
    while left > 0 {
        let wanted = left.min(WRITE_BATCH);
        collect_matches_into(vm, rest, old_text, wanted, offsets)?;
        if offsets.is_empty() {
            break;
        }
        let cursor = write_offsets(
            vm,
            target,
            rest,
            old_text.len(),
            new_text,
            offsets.as_slice(),
        )?;
        rest = rest.get(cursor..).unwrap_or_default();
        left = left.saturating_sub(offsets.len());
        if offsets.len() < wanted {
            break;
        }
    }
    write(target, rest)
}

fn replaced_length(whole: usize, old: usize, new: usize, count: usize) -> Result<usize, Raised> {
    let removed = old.checked_mul(count).ok_or_else(Raised::memory_error)?;
    let added = new.checked_mul(count).ok_or_else(Raised::memory_error)?;
    whole
        .saturating_sub(removed)
        .checked_add(added)
        .ok_or_else(Raised::memory_error)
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
        return replace_empty(vm, whole, new, limit);
    }
    if old_text.len() > text.len() {
        return unchanged(vm, value);
    }
    let mut first = MatchOffsets::new();
    collect_matches_into(
        vm,
        text,
        old_text,
        limit.min(MAX_STORED_MATCHES),
        &mut first,
    )?;
    if first.is_empty() {
        return unchanged(vm, value);
    }
    let same_length = old_text.len() == new_text.len() && old.char_len() == new.char_len();
    let count = if first.len() == MAX_STORED_MATCHES && !same_length && first.len() < limit {
        count_remaining(vm, text, old_text, &first, limit)?
    } else {
        first.len()
    };
    let bytes = replaced_length(text.len(), old_text.len(), new_text.len(), count)?;
    let chars = replaced_length(whole.char_len(), old.char_len(), new.char_len(), count)?;
    build(vm, bytes, chars, &mut |target| {
        let cursor = write_offsets(vm, target, text, old_text.len(), new_text, first.as_slice())?;
        let rest = text.get(cursor..).unwrap_or_default();
        let left = limit.saturating_sub(first.len());
        if first.len() < MAX_STORED_MATCHES || left == 0 {
            return write(target, rest);
        }
        write_remaining(vm, target, rest, old_text, new_text, left, &mut first)
    })
}

#[cfg(test)]
mod tests {
    use std::io;

    use super::*;
    use crate::vm::Options;

    fn test_vm() -> Vm {
        Vm::new(Options {
            output: Box::new(io::sink()),
            recursion_limit: 100,
            collect_always: false,
        })
    }

    #[test]
    fn collect_matches_into_honors_stop_request() {
        let vm = test_vm();
        let text = "ab".repeat(600);
        let mut offsets = MatchOffsets::new();
        vm.interrupt().request_stop();
        assert_eq!(
            collect_matches_into(&vm, &text, "ab", usize::MAX, &mut offsets),
            Err(Raised::Stopped)
        );
        assert!(vm.take_stop_request());
        vm.interrupt().request_stop();
        assert_eq!(
            collect_matches_into(&vm, &text, "a", usize::MAX, &mut offsets),
            Err(Raised::Stopped)
        );
    }

    #[test]
    fn count_and_write_remaining_honor_stop_request() {
        let vm = test_vm();
        let mut first = MatchOffsets::new();
        for needle in ["a", "é", "cat", "aa"] {
            let text = format!("{needle}x").repeat(600);
            collect_matches_into(&vm, &text, needle, 10, &mut first).unwrap();
            vm.interrupt().request_stop();
            assert_eq!(
                count_remaining(&vm, &text, needle, &first, usize::MAX),
                Err(Raised::Stopped),
                "count_remaining {needle}"
            );
            assert!(vm.take_stop_request());

            let rest = text.get(end_of_last(&first, needle)..).unwrap_or_default();
            let mut scratch = MatchOffsets::new();
            vm.interrupt().request_stop();
            let result = build(&vm, text.len(), text.chars().count(), &mut |target| {
                write_remaining(&vm, target, rest, needle, needle, usize::MAX, &mut scratch)
            });
            assert_eq!(result, Err(Raised::Stopped), "write_remaining {needle}");
            assert!(vm.take_stop_request());
        }
    }

    #[test]
    fn count_short_non_overlapping_matches_across_block_boundaries() {
        let vm = test_vm();
        // Overlapping needles must return None so callers fall back to `scan_matches`.
        for needle in ["aa", "aba", "aab", "abcd"] {
            assert_eq!(
                count_short_non_overlapping(&vm, b"aabaaabaaabcd", needle.as_bytes()),
                Ok(None)
            );
        }
        // Dense needles exceed 255 matches per 2,040-byte block and straddle block boundaries.
        for (unit, needle) in [("a", "a"), ("ab", "ab"), ("é", "é"), ("cat", "cat")] {
            let text = unit.repeat(2_500);
            for trim in 0..=6 {
                let slice = text.as_bytes().get(trim..).unwrap_or_default();
                let expected = if let Ok(sub) = std::str::from_utf8(slice) {
                    sub.match_indices(needle).count()
                } else {
                    continue;
                };
                assert_eq!(
                    count_short_non_overlapping(&vm, slice, needle.as_bytes()),
                    Ok(Some(expected)),
                    "needle={needle}, trim={trim}"
                );
            }
        }
    }

    #[test]
    fn scan_matches_fallback_preserves_utf8_boundaries() {
        let vm = test_vm();
        // Over 16 partial hits on the 0xC3 lead byte trigger the `match_indices` fallback.
        let text = format!("{}é{}é", "à".repeat(30), "à".repeat(5));
        let mut offsets = MatchOffsets::new();
        collect_matches_into(&vm, &text, "é", usize::MAX, &mut offsets).unwrap();
        let expected: Vec<u32> = text
            .match_indices("é")
            .map(|(at, _)| u32::try_from(at).unwrap())
            .collect();
        assert_eq!(offsets.as_slice(), expected.as_slice());
    }

    #[test]
    fn replaced_length_rejects_overflow() {
        assert!(replaced_length(10, 1, usize::MAX, 2).is_err());
        assert_eq!(replaced_length(10, 2, 3, 5).unwrap(), 15);
    }
}
