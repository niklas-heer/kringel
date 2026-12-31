//! The ordered hash table behind dictionaries and sets.
//!
//! The entries sit in one list, in the order in which they were added. A second
//! list, the positions, is the hash table: each slot holds the index of an entry.
//! A table with few entries has no positions, because reading all entries is
//! faster there and saves memory.
//!
//! A removed entry stays in the list as a gap, so the other entries keep their
//! indexes. Gaps go away when the table needs room. Those at the end also go away when
//! [`pop_last`](Table::pop_last) takes the last entry.

#![allow(
    clippy::arithmetic_side_effects,
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    reason = "a table has at most MAX_BYTES, so all counts and indexes fit into 32 bits"
)]

use std::collections::TryReserveError;

use crate::value::Value;

/// A table with at most this many entries, counting gaps, has no positions.
const SMALL: usize = 8;

/// Marks a slot that was never used. A search ends here.
const EMPTY: u32 = u32::MAX;
/// Marks a slot whose entry was removed. A search goes on.
const REMOVED: u32 = u32::MAX - 1;

/// Set in [`Table::first_moved`] if a loop has read [`Table::watch`] since the last move.
/// No index is that large.
const WATCHED: u32 = 1 << 31;

/// One object is at most 4 GiB. An entry has at least 16 bytes, so an index is
/// always far below [`REMOVED`].
const MAX_BYTES: usize = u32::MAX as usize;

/// A hash table that keeps the order in which entries were added.
///
/// It never compares keys, because that can run Python code. The caller asks for
/// each [`candidate`](Self::candidate) and compares the keys itself.
///
/// An index stays valid until the entry is removed or [`version`](Self::version)
/// changes. [`remove`](Self::remove) never moves other entries.
#[derive(Debug)]
pub struct Table<V> {
    entries: Vec<Entry<V>>,
    /// `None` for a small table. Otherwise the length is a power of two.
    positions: Option<Box<[u32]>>,
    /// The number of entries without the gaps.
    live: u32,
    /// How many slots in `positions` can still lose their [`EMPTY`] before the table must
    /// be rebuilt. A small table has no slots, and this is never 0 there.
    free_slots: u32,
    version: u32,
    /// How often entries have moved.
    moves: u32,
    /// No entry before this index has moved in the moves from number `calm_since` on. The
    /// highest bit is [`WATCHED`].
    first_moved: u32,
    calm_since: u32,
}

#[derive(Debug, Clone, Copy)]
struct Entry<V> {
    hash: i64,
    /// [`Value::UNSET`] marks a gap.
    key: Value,
    value: V,
}

impl<V> Entry<V> {
    fn is_live(&self) -> bool {
        self.key != Value::UNSET
    }
}

/// Remembers how far a search for one hash has come.
///
/// It is only valid while [`Table::version`] stays the same.
#[derive(Debug)]
pub struct Search {
    /// The next entry to look at in a small table.
    index: usize,
    /// The next slot to look at in a larger table. `None` before the first one.
    probe: Option<Probe>,
}

impl Search {
    pub const fn new() -> Self {
        Self {
            index: 0,
            probe: None,
        }
    }
}

/// Walks through the slots in which an entry with one hash can be.
///
/// This is the order of `CPython`. It starts with the low bits of the hash and
/// mixes in the higher bits step by step. After that it visits every slot, so a
/// walk always finds an empty one.
#[derive(Debug, Clone, Copy)]
struct Probe {
    slot: usize,
    rest: u64,
}

impl Probe {
    /// `mask` is the number of slots minus one.
    const fn new(hash: i64, mask: usize) -> Self {
        let rest = hash.cast_unsigned();
        Self {
            slot: rest as usize & mask,
            rest,
        }
    }

    const fn advance(&mut self, mask: usize) {
        self.rest >>= 5;
        self.slot = self
            .slot
            .wrapping_mul(5)
            .wrapping_add(self.rest as usize)
            .wrapping_add(1)
            & mask;
    }
}

/// How many slots may be in use. The others keep searches short.
const fn usable(slots: usize) -> usize {
    slots * 2 / 3
}

impl<V> Default for Table<V> {
    fn default() -> Self {
        Self::new()
    }
}

impl<V> Table<V> {
    /// Creates an empty table without allocating.
    pub const fn new() -> Self {
        Self {
            entries: Vec::new(),
            positions: None,
            live: 0,
            free_slots: SMALL as u32,
            version: 0,
            moves: 0,
            first_moved: 0,
            calm_since: 0,
        }
    }
}

impl<V: Copy> Table<V> {
    pub const fn len(&self) -> usize {
        self.live as usize
    }

    /// Makes room for `more` new entries. This is only faster than letting
    /// [`insert_new`](Self::insert_new) do it. Call it just before adding entries,
    /// because it can move the present ones.
    ///
    /// # Errors
    ///
    /// Fails if there is not enough memory or if the table would be too large. The
    /// table then stays as it was.
    #[inline]
    pub fn try_reserve(&mut self, more: usize) -> Result<(), TryReserveError> {
        if more <= self.room() && more <= self.entries.capacity() - self.entries.len() {
            return Ok(());
        }
        self.grow(more)
    }

    /// Returns the next entry with this hash, or `None` after the last one.
    ///
    /// The caller compares the keys. If that changed the [`version`](Self::version),
    /// the caller must start again with a new [`Search`].
    #[inline]
    pub fn candidate(&self, hash: i64, search: &mut Search) -> Option<(usize, Value)> {
        let Some(positions) = &self.positions else {
            while let Some(entry) = self.entries.get(search.index) {
                let index = search.index;
                search.index += 1;
                if entry.hash == hash && entry.is_live() {
                    return Some((index, entry.key));
                }
            }
            return None;
        };
        let mask = positions.len() - 1;
        let probe = search.probe.get_or_insert_with(|| Probe::new(hash, mask));
        loop {
            let position = *positions.get(probe.slot)?;
            if position == EMPTY {
                return None;
            }
            probe.advance(mask);
            // A removed slot has no entry, because no index is that large.
            let index = position as usize;
            if let Some(entry) = self.entries.get(index)
                && entry.hash == hash
            {
                return Some((index, entry.key));
            }
        }
    }

    /// Adds an entry at the end. The caller knows that no equal key is there.
    ///
    /// # Errors
    ///
    /// Fails like [`try_reserve`](Self::try_reserve). The table then stays as it was.
    #[inline]
    pub fn insert_new(&mut self, hash: i64, key: Value, value: V) -> Result<(), TryReserveError> {
        debug_assert!(key != Value::UNSET, "this key marks a gap");
        if self.entries.len() == self.entries.capacity() || self.free_slots == 0 {
            self.grow(1)?;
        }
        if let Some(positions) = &mut self.positions {
            let index = self.entries.len() as u32;
            self.free_slots -= u32::from(occupy(positions, hash, index));
        }
        // There is room, so this does not allocate.
        self.entries.push(Entry { hash, key, value });
        self.live += 1;
        self.changed();
        Ok(())
    }

    /// Returns the hash, the key and the value, or `None` for a removed entry.
    #[inline]
    pub fn entry(&self, index: usize) -> Option<(i64, Value, V)> {
        let entry = self.entries.get(index).filter(|entry| entry.is_live())?;
        Some((entry.hash, entry.key, entry.value))
    }

    /// Replaces the value of an entry. Does nothing if the entry was removed.
    #[inline]
    pub fn set(&mut self, index: usize, value: V) {
        if let Some(entry) = self.entries.get_mut(index)
            && entry.is_live()
        {
            entry.value = value;
        }
    }

    /// Removes an entry and returns its key and value. Other entries do not move.
    ///
    /// This leaves a gap, also at the end. So an entry that is added later always has a
    /// larger index, and a loop over the table still reaches it, as in `CPython`.
    pub fn remove(&mut self, index: usize) -> Option<(Value, V)> {
        let entry = self
            .entries
            .get_mut(index)
            .filter(|entry| entry.is_live())?;
        let removed = (entry.key, entry.value);
        entry.key = Value::UNSET;
        let hash = entry.hash;
        if let Some(positions) = &mut self.positions {
            release(positions, hash, index as u32);
        }
        self.live -= 1;
        self.changed();
        Some(removed)
    }

    /// Removes the last entry and returns its key and value.
    ///
    /// It also drops the gaps at the end. Otherwise, emptying a table with this would
    /// search through more and more gaps. The next new entry gets the index of the removed
    /// one, so this counts as a move for a loop that is past it.
    pub fn pop_last(&mut self) -> Option<(Value, V)> {
        let last = self.last_index()?;
        let removed = self.remove(last);
        self.entries.truncate(last);
        self.moved(last);
        removed
    }

    /// Visits every live entry in insertion order, skipping removed gaps.
    #[inline]
    pub fn for_each_live(&self, mut visit: impl FnMut(Value, V)) {
        for entry in &self.entries {
            if entry.is_live() {
                visit(entry.key, entry.value);
            }
        }
    }

    /// Returns the first entry at `from` or after it.
    ///
    /// This walks over the gaps before that entry. So removing the first entry again
    /// and again takes quadratic time. To empty a table step by step, as `set.pop()`
    /// does, use [`pop_last`](Self::pop_last).
    #[inline]
    pub fn next_index(&self, from: usize) -> Option<usize> {
        self.next_entry(from).map(|(index, ..)| index)
    }

    /// Like [`next_index`](Self::next_index), but also returns the hash, the key and the
    /// value.
    #[inline]
    pub fn next_entry(&self, from: usize) -> Option<(usize, i64, Value, V)> {
        let mut index = from;
        let mut entry = self.entries.get(index)?;
        // Most tables have no gaps.
        while !entry.is_live() {
            index += 1;
            entry = self.entries.get(index)?;
        }
        Some((index, entry.hash, entry.key, entry.value))
    }

    /// Returns the index that the next new entry gets if the table is not rebuilt. This
    /// is the number of entries with the gaps.
    pub const fn end(&self) -> usize {
        self.entries.len()
    }

    /// Returns the last entry.
    pub fn last_index(&self) -> Option<usize> {
        self.previous_index(self.entries.len())
    }

    /// Returns the last entry before `from`, without `from` itself.
    pub fn previous_index(&self, from: usize) -> Option<usize> {
        let before = self.entries.get(..from).unwrap_or(&self.entries);
        before.iter().rposition(Entry::is_live)
    }

    /// Returns a number that changes when an entry is added, removed or moved.
    ///
    /// It also changes when [`try_reserve`](Self::try_reserve) rebuilds the table,
    /// because a [`Search`] cannot go on then. Replacing a value does not change it.
    pub const fn version(&self) -> u32 {
        self.version
    }

    /// Returns how often entries have moved.
    ///
    /// They move when the table drops gaps or gets other entries. Growing without a gap
    /// moves nothing.
    pub const fn moves(&self) -> u32 {
        self.moves
    }

    /// Returns [`moves`](Self::moves) for a loop that remembers an index from now on. If the
    /// number changes, the loop asks [`has_moved`](Self::has_moved) and calls this again.
    pub const fn watch(&mut self) -> u32 {
        self.first_moved |= WATCHED;
        self.moves
    }

    /// Whether a loop at `index` can miss an entry or see one twice, because entries have
    /// moved since [`watch`](Self::watch) returned `since`.
    ///
    /// Entries before the first dropped gap stay where they are. That matters for a loop
    /// that adds a key and removes it again in every step: only the gaps at the end go.
    /// The table remembers one such index for all loops. So with several loops at once, the
    /// answer can rarely be true for one that is still right.
    pub const fn has_moved(&self, index: usize, since: u32) -> bool {
        let count = self.moves.wrapping_sub(since);
        let calm = self.moves.wrapping_sub(self.calm_since);
        count > 0 && (count - 1 > calm || index > (self.first_moved & !WATCHED) as usize)
    }

    /// Notes that the entries from `first` on are not where they were.
    const fn moved(&mut self, first: usize) {
        self.moves = self.moves.wrapping_add(1);
        let is_watched = self.first_moved & WATCHED > 0;
        self.first_moved &= !WATCHED;
        let first = first as u32;
        if first < self.first_moved {
            self.first_moved = first;
        } else if first > self.first_moved && is_watched {
            // The older moves reached further down. A loop from before them must not trust
            // the new index, but the loop that watches now does not know them.
            self.first_moved = first;
            self.calm_since = self.moves;
        }
    }

    /// Removes all entries and frees their memory.
    pub fn clear(&mut self) {
        if self.live > 0 {
            self.changed();
        }
        if self.end() > 0 {
            self.moved(0);
        }
        self.entries = Vec::new();
        self.positions = None;
        self.live = 0;
        self.free_slots = SMALL as u32;
    }

    /// Copies the table. Entries keep their indexes.
    ///
    /// # Errors
    ///
    /// Fails if there is not enough memory.
    pub fn try_clone(&self) -> Result<Self, TryReserveError> {
        let mut entries = Vec::new();
        entries.try_reserve_exact(self.entries.len())?;
        entries.extend_from_slice(&self.entries);
        let positions = if let Some(present) = &self.positions {
            let mut positions = Vec::new();
            positions.try_reserve_exact(present.len())?;
            positions.extend_from_slice(present);
            Some(positions.into_boxed_slice())
        } else {
            None
        };
        Ok(Self {
            entries,
            positions,
            ..*self
        })
    }

    /// Copies the table without its gaps, so entries can get other indexes.
    ///
    /// # Errors
    ///
    /// Fails if there is not enough memory.
    pub fn try_compact_clone(&self) -> Result<Self, TryReserveError> {
        if self.live == 0 {
            return Ok(Self::new());
        }
        // A table can have far more slots than it needs after many entries were taken.
        if self.end() == self.len() && self.slots() / 8 <= self.len() {
            return self.try_clone();
        }
        let mut entries = Vec::new();
        entries.try_reserve_exact(self.len())?;
        entries.extend(self.entries.iter().filter(|entry| entry.is_live()));
        let mut clone = Self {
            entries,
            live: self.live,
            ..Self::new()
        };
        // This only creates the positions, because there are no gaps.
        clone.rebuild(0, MAX_BYTES)?;
        Ok(clone)
    }

    /// Puts another table in place of this one and changes the version.
    ///
    /// Never assign a table over another one. Both can have the same version, and a
    /// lookup that is still running would then go on with an outdated [`Search`].
    pub fn replace(&mut self, new: Self) {
        if self.end() > 0 {
            self.moved(0);
        }
        *self = Self {
            version: self.version,
            moves: self.moves,
            first_moved: self.first_moved,
            calm_since: self.calm_since,
            ..new
        };
        self.changed();
    }

    /// Returns how many bytes the table has allocated.
    pub const fn owned_bytes(&self) -> usize {
        self.entries.capacity() * size_of::<Entry<V>>() + self.slots() * size_of::<u32>()
    }

    /// Returns the number of positions, which is 0 for a small table.
    const fn slots(&self) -> usize {
        match &self.positions {
            Some(positions) => positions.len(),
            None => 0,
        }
    }

    const fn changed(&mut self) {
        self.version = self.version.wrapping_add(1);
    }

    /// Returns how many entries fit before the table must be rebuilt.
    ///
    /// Removed slots count as used, and so do gaps in the entries. Each of them can
    /// decide, because a new entry can take over a removed slot.
    fn room(&self) -> usize {
        let entries = self.limit().saturating_sub(self.entries.len());
        entries.min(self.free_slots as usize)
    }

    /// Returns how many entries, with gaps, the table can hold at its present size.
    const fn limit(&self) -> usize {
        match self.slots() {
            0 => SMALL,
            slots => usable(slots),
        }
    }

    #[cold]
    fn grow(&mut self, more: usize) -> Result<(), TryReserveError> {
        if more > self.room() {
            return self.rebuild(more, MAX_BYTES);
        }
        // Only the list of entries is too short. That is so for a new small table
        // and for a clone, which has no spare memory.
        let len = self.entries.len();
        let capacity = if self.positions.is_none() {
            (len + more).next_power_of_two().max(SMALL / 2)
        } else {
            self.limit()
        };
        self.entries.try_reserve_exact(capacity - len)
    }

    /// Drops the gaps and the removed slots, and chooses a new size of at most
    /// `max_bytes`. Only tests use another limit than [`MAX_BYTES`].
    fn rebuild(&mut self, more: usize, max_bytes: usize) -> Result<(), TryReserveError> {
        let live = self.len();
        let wanted = live.saturating_add(more);
        if wanted > max_bytes / size_of::<Entry<V>>() {
            return self.too_large();
        }
        let fits = |&(slots, capacity): &(usize, usize)| {
            slots * size_of::<u32>() + capacity * size_of::<Entry<V>>() <= max_bytes
        };
        let size = if wanted <= SMALL {
            Some((0, SMALL)).filter(fits)
        } else {
            let tight = (wanted * 3).div_ceil(2);
            // At least half of the room is free afterwards. So the next rebuild is
            // far away, even if the program adds and removes entries in turn. Near
            // the limit, frequent rebuilds are better than a failure.
            [tight.max(live * 3), tight]
                .map(usize::next_power_of_two)
                .map(|slots| (slots, usable(slots)))
                .into_iter()
                .find(fits)
        };
        let Some((slots, capacity)) = size else {
            return self.too_large();
        };

        // Get all memory first, so that a failure changes nothing.
        let mut positions = Vec::new();
        positions.try_reserve_exact(slots)?;
        let first_gap = if self.end() > live {
            self.entries.iter().position(|entry| !entry.is_live())
        } else {
            None
        };
        if capacity < self.entries.capacity() {
            let mut entries = Vec::new();
            entries.try_reserve_exact(capacity)?;
            entries.extend(self.entries.iter().filter(|entry| entry.is_live()));
            self.entries = entries;
        } else {
            let missing = capacity - self.entries.len();
            self.entries.try_reserve_exact(missing)?;
            self.entries.retain(Entry::is_live);
        }

        if let Some(first) = first_gap {
            self.moved(first);
        }

        positions.resize(slots, EMPTY);
        if slots > 0 {
            for (index, entry) in self.entries.iter().enumerate() {
                occupy(&mut positions, entry.hash, index as u32);
            }
        }
        self.free_slots = if slots > 0 {
            capacity as u32 - self.live
        } else {
            SMALL as u32
        };
        self.positions = (slots > 0).then(|| positions.into_boxed_slice());
        self.changed();
        Ok(())
    }

    /// Returns the error for a request that no machine can fulfil. Rust offers no
    /// other way to create it.
    fn too_large(&mut self) -> Result<(), TryReserveError> {
        self.entries.try_reserve(usize::MAX)
    }
}

/// Writes `index` into the first free slot for this hash. Returns whether that slot
/// was [`EMPTY`] and not [`REMOVED`]. There must be an empty slot.
#[inline]
fn occupy(positions: &mut [u32], hash: i64, index: u32) -> bool {
    let mask = positions.len() - 1;
    let mut probe = Probe::new(hash, mask);
    while let Some(position) = positions.get_mut(probe.slot) {
        if *position >= REMOVED {
            let was_empty = *position == EMPTY;
            *position = index;
            return was_empty;
        }
        probe.advance(mask);
    }
    false
}

/// Marks the slot that holds `index` as removed.
fn release(positions: &mut [u32], hash: i64, index: u32) {
    let mask = positions.len() - 1;
    let mut probe = Probe::new(hash, mask);
    while let Some(position) = positions.get_mut(probe.slot) {
        if *position == index {
            *position = REMOVED;
            return;
        }
        probe.advance(mask);
    }
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use super::*;

    /// Miri is about a thousand times slower.
    const fn size(normal: i64, miri: i64) -> i64 {
        if cfg!(miri) { miri } else { normal }
    }

    fn int(value: i64) -> Value {
        Value::small_int(value).unwrap()
    }

    /// Adds an integer that is its own hash, as in Python.
    fn add(table: &mut Table<i64>, key: i64) {
        table.insert_new(key, int(key), -key).unwrap();
    }

    fn find_with_hash<V: Copy>(table: &Table<V>, hash: i64, key: i64) -> Option<usize> {
        let mut search = Search::new();
        while let Some((index, candidate)) = table.candidate(hash, &mut search) {
            if candidate == int(key) {
                return Some(index);
            }
        }
        // A finished search stays finished.
        assert_eq!(table.candidate(hash, &mut search), None);
        None
    }

    fn find<V: Copy>(table: &Table<V>, key: i64) -> Option<usize> {
        find_with_hash(table, key, key)
    }

    fn keys<V: Copy>(table: &Table<V>) -> Vec<i64> {
        let mut keys = Vec::new();
        let mut from = 0;
        while let Some(index) = table.next_index(from) {
            keys.push(table.entry(index).unwrap().1.as_small_int().unwrap());
            from = index + 1;
        }
        keys
    }

    fn keys_backwards<V: Copy>(table: &Table<V>) -> Vec<i64> {
        let mut keys = Vec::new();
        let mut next = table.last_index();
        while let Some(index) = next {
            keys.push(table.entry(index).unwrap().1.as_small_int().unwrap());
            next = table.previous_index(index);
        }
        keys
    }

    #[test]
    fn an_empty_table_owns_nothing() {
        let mut table = Table::<i64>::new();
        assert_eq!((table.len(), table.owned_bytes()), (0, 0));
        assert_eq!(find(&table, 1), None);
        assert_eq!(table.entry(0), None);
        assert_eq!(table.remove(0), None);
        assert_eq!(table.next_index(0), None);
        assert_eq!(table.last_index(), None);
        assert_eq!(table.previous_index(0), None);
        table.set(0, 1);
        table.clear();
        assert_eq!(table.version(), 0);
    }

    #[test]
    fn order_survives_inserts_and_removals() {
        // Both a table without positions and one with them.
        for count in [6, 100] {
            let mut table = Table::new();
            let mut expected: Vec<i64> = (0..count).rev().collect();
            for &key in &expected {
                add(&mut table, key);
            }
            assert_eq!(keys(&table), expected);

            for key in [0, 3, count - 1] {
                let index = find(&table, key).unwrap();
                assert_eq!(table.remove(index), Some((int(key), -key)));
                assert_eq!(table.remove(index), None);
                assert_eq!(table.entry(index), None);
                assert_eq!(find(&table, key), None);
            }
            expected.retain(|key| ![0, 3, count - 1].contains(key));
            // A key that comes back goes to the end.
            add(&mut table, 3);
            expected.push(3);
            assert_eq!(keys(&table), expected);
            assert_eq!(table.len(), expected.len());
            expected.reverse();
            assert_eq!(keys_backwards(&table), expected);
        }
    }

    #[test]
    fn set_replaces_only_the_value() {
        let mut table = Table::new();
        add(&mut table, 1);
        add(&mut table, 2);
        let version = table.version();
        table.set(0, 10);
        assert_eq!(table.entry(0), Some((1, int(1), 10)));
        assert_eq!(table.version(), version);

        table.remove(0);
        table.set(0, 11);
        table.set(5, 11);
        assert_eq!(table.entry(0), None);
        assert_eq!(keys(&table), [2]);
    }

    #[test]
    fn version_changes_with_the_entries() {
        let mut table = Table::new();
        let mut seen = vec![table.version()];
        for key in 0..30 {
            add(&mut table, key);
            seen.push(table.version());
        }
        table.remove(4);
        seen.push(table.version());
        // This rebuilds the table, so indexes and searches end.
        table.try_reserve(1000).unwrap();
        seen.push(table.version());
        table.clear();
        seen.push(table.version());
        assert!(seen.is_sorted_by(|left, right| left < right), "{seen:?}");
    }

    #[test]
    fn many_entries() {
        let count = size(100_000, 500);
        let mut table = Table::new();
        for key in 0..count {
            add(&mut table, key * 7);
        }
        assert_eq!(table.len(), usize::try_from(count).unwrap());
        for key in 0..count {
            let index = find(&table, key * 7).unwrap();
            assert_eq!(table.entry(index), Some((key * 7, int(key * 7), key * -7)));
            assert_eq!(find(&table, key * 7 + 1), None);
        }
    }

    #[test]
    fn keys_with_equal_low_bits_are_fast() {
        let count = size(20_000, 200);
        // The machine can be busy, so one fast attempt is enough.
        let fastest = (0..5)
            .map(|_| {
                let start = Instant::now();
                let mut table = Table::new();
                for key in 0..count {
                    add(&mut table, key * 1024);
                }
                for key in 0..count {
                    assert!(find(&table, key * 1024).is_some());
                }
                start.elapsed()
            })
            .min()
            .unwrap();
        assert!(
            cfg!(miri) || fastest < Duration::from_millis(50),
            "{fastest:?}"
        );
    }

    #[test]
    fn extreme_hashes() {
        let mut table = Table::new();
        let hashes = [0, -1, 1, i64::MIN, i64::MAX, i64::MIN + 1];
        for (key, hash) in (0..).zip(hashes.into_iter().cycle().take(60)) {
            table.insert_new(hash, int(key), ()).unwrap();
        }
        for (key, hash) in (0..).zip(hashes.into_iter().cycle().take(60)) {
            assert!(find_with_hash(&table, hash, key).is_some());
        }
        assert_eq!(find_with_hash(&table, 2, 2), None);
    }

    #[test]
    fn all_keys_with_one_hash() {
        for count in [8, size(1000, 60)] {
            let mut table = Table::new();
            for key in 0..count {
                table.insert_new(42, int(key), key).unwrap();
            }
            for key in (0..count).step_by(2) {
                let index = find_with_hash(&table, 42, key).unwrap();
                table.remove(index).unwrap();
            }
            // One search finds every key that is left, each once.
            let mut search = Search::new();
            let mut found = Vec::new();
            while let Some((index, key)) = table.candidate(42, &mut search) {
                assert_eq!(table.entry(index).unwrap().1, key);
                found.push(key.as_small_int().unwrap());
            }
            found.sort_unstable();
            assert_eq!(found, (1..count).step_by(2).collect::<Vec<_>>());
            assert_eq!(find_with_hash(&table, 43, 1), None);
        }
    }

    #[test]
    fn removal_during_iteration() {
        for count in [8, 200] {
            let mut table = Table::new();
            for key in 0..count {
                add(&mut table, key);
            }
            // Each step removes the current entry and one that is still to come.
            let mut seen = Vec::new();
            let mut from = 0;
            while let Some(index) = table.next_index(from) {
                let (key, _) = table.remove(index).unwrap();
                seen.push(key.as_small_int().unwrap());
                if let Some(other) = table.next_index(index + 2) {
                    table.remove(other).unwrap();
                }
                from = index + 1;
            }
            assert_eq!(table.len(), 0);
            // 0 removes 2, and 1 removes 3.
            assert_eq!(seen[..3], [0, 1, 4]);
            assert!(seen.is_sorted());
        }
    }

    #[test]
    fn space_is_reused_after_removals() {
        for live in [1, 5, 40] {
            let mut table = Table::new();
            for key in 0..live {
                add(&mut table, key);
            }
            // One entry comes and the oldest one goes.
            let mut largest = 0;
            for key in live..size(20_000, 500) {
                add(&mut table, key);
                table.remove(table.next_index(0).unwrap()).unwrap();
                largest = largest.max(table.owned_bytes());
            }
            assert_eq!(table.len(), usize::try_from(live).unwrap());
            assert!(largest <= 8 * 24 + table.len() * 150, "{live}: {largest}");
        }
    }

    #[test]
    fn a_table_shrinks_when_it_is_rebuilt() {
        let count = size(10_000, 300);
        let mut table = Table::new();
        for key in 0..count {
            add(&mut table, key);
        }
        let full = table.owned_bytes();
        for index in 1..table.len() {
            table.remove(index).unwrap();
        }
        for key in 1..count * 2 {
            add(&mut table, key);
            table.remove(find(&table, key).unwrap()).unwrap();
        }
        assert_eq!(keys(&table), [0]);
        assert!(table.owned_bytes() < full / 10, "{}", table.owned_bytes());
    }

    #[test]
    fn a_full_position_array_is_rebuilt() {
        // Taking the last entry leaves no gap, but its slot stays in use. So the slots
        // run out although the list of entries has room.
        let mut table = Table::new();
        for key in 0..20 {
            add(&mut table, key);
        }
        let mut was_full = false;
        for key in 20..size(5000, 500) {
            was_full |= table.room() == 0 && table.entries.len() < table.limit();
            add(&mut table, key);
            assert!(
                table.positions.as_ref().unwrap().contains(&EMPTY),
                "a search would not end"
            );
            assert_eq!(table.pop_last(), Some((int(key), -key)));
        }
        assert!(was_full, "the test does not reach the rebuild");
        assert_eq!(keys(&table), (0..20).collect::<Vec<_>>());
        for key in 0..20 {
            assert!(find(&table, key).is_some());
        }
    }

    #[test]
    fn a_failed_insert_changes_nothing() {
        for count in [8, 21] {
            let mut table = Table::new();
            for key in 0..count {
                add(&mut table, key);
            }
            assert_eq!(table.room(), 0);
            let version = table.version();
            let bytes = table.owned_bytes();
            // Pretend that the table is huge, because a real one needs gigabytes.
            let live = std::mem::replace(&mut table.live, u32::MAX / 24);
            assert!(table.insert_new(99, int(99), 0).is_err());
            table.live = live;

            assert_eq!(table.version(), version);
            assert_eq!(table.owned_bytes(), bytes);
            assert_eq!(keys(&table), (0..count).collect::<Vec<_>>());
            assert_eq!(find(&table, 99), None);
            for key in 0..count {
                assert!(find(&table, key).is_some());
            }
            add(&mut table, 99);
            assert!(find(&table, 99).is_some());
        }
    }

    #[test]
    fn a_table_near_the_limit_can_still_change() {
        let mut table = Table::new();
        for key in 0..42 {
            add(&mut table, key);
        }
        // The table is full, and a larger one is not allowed.
        let limit = table.owned_bytes();
        assert_eq!(table.room(), 0);
        assert!(table.rebuild(1, limit).is_err());
        assert_eq!(keys(&table), (0..42).collect::<Vec<_>>());

        for key in 42..60 {
            table.remove(table.next_index(0).unwrap()).unwrap();
            assert_eq!(table.room(), 0);
            table.rebuild(1, limit).unwrap();
            add(&mut table, key);
            assert_eq!(table.owned_bytes(), limit);
            assert_eq!(keys(&table), (key - 41..=key).collect::<Vec<_>>());
            for key in key - 41..=key {
                assert!(find(&table, key).is_some());
            }
        }
    }

    #[test]
    fn only_dropped_gaps_move_entries() {
        let mut table = Table::new();
        for key in 0..100 {
            add(&mut table, key);
        }
        table.try_reserve(1000).unwrap();
        table.remove(60);
        table.remove(40);
        // Neither growing nor a new gap moves an entry.
        assert_eq!(table.watch(), 0);
        assert!(!table.has_moved(100, 0));

        table.rebuild(1, MAX_BYTES).unwrap();
        assert_eq!(table.watch(), 1);
        assert!(!table.has_moved(40, 0));
        assert!(table.has_moved(41, 0));
        assert!(!table.has_moved(100, 1));

        // 98 entries are left. The gap at the end concerns only a loop that is past it.
        for _ in 0..3 {
            add(&mut table, 200);
            table.remove(98);
            table.rebuild(1, MAX_BYTES).unwrap();
        }
        assert_eq!(table.watch(), 4);
        assert!(!table.has_moved(98, 1));
        assert!(table.has_moved(99, 1));
        // A loop from before the first move cannot be sure any more.
        assert!(table.has_moved(41, 0));

        assert!(table.pop_last().is_some());
        assert!(!table.has_moved(97, 4));
        assert!(table.has_moved(98, 4));
        assert!(!table.has_moved(97, 1));

        let since = table.watch();
        table.replace(Table::new());
        assert!(table.has_moved(1, since));
        let since = table.watch();
        table.clear();
        assert_eq!(table.moves(), since);
        add(&mut table, 1);
        table.remove(0);
        table.clear();
        assert!(table.has_moved(1, since));
        assert!(!table.has_moved(0, since));
        assert!(!table.has_moved(1, table.moves()));
    }

    #[test]
    fn replace_changes_the_version() {
        let mut table = Table::new();
        let mut other = Table::new();
        for key in 0..20 {
            add(&mut table, key);
            add(&mut other, key + 100);
        }
        let version = table.version();
        assert_eq!(other.version(), version);
        table.replace(other);
        assert_eq!(table.version(), version + 1);
        assert_eq!(keys(&table), (100..120).collect::<Vec<_>>());
        assert_eq!(find(&table, 105), Some(5));

        // It continues from the version of the old table and not from the new one.
        table.replace(Table::new());
        assert_eq!((table.version(), table.len()), (version + 2, 0));
    }

    #[test]
    fn too_large_requests_fail() {
        let mut table = Table::new();
        for key in 0..20 {
            add(&mut table, key);
        }
        let version = table.version();
        for more in [usize::MAX, usize::MAX / 24, 1 << 40, MAX_BYTES / 24] {
            assert!(table.try_reserve(more).is_err(), "{more}");
        }
        assert_eq!(table.version(), version);
        assert_eq!(keys(&table), (0..20).collect::<Vec<_>>());
    }

    #[test]
    fn reserved_room_is_enough() {
        for count in [0, 1, 3, 8, 9, 21, 22, 300] {
            for before in [0, 5, 30] {
                let mut table = Table::new();
                for key in 0..before {
                    add(&mut table, key);
                }
                // A clone has no spare memory of its own.
                let mut table = table.try_clone().unwrap();
                table.try_reserve(usize::try_from(count).unwrap()).unwrap();
                let bytes = table.owned_bytes();
                for key in before..before + count {
                    add(&mut table, key);
                }
                assert_eq!(table.owned_bytes(), bytes, "{before} and {count}");
            }
        }
    }

    #[test]
    fn taking_the_last_entry_takes_linear_time() {
        // With a scan over the gaps this would need 5 billion steps.
        let count = size(100_000, 300);
        let mut table = Table::new();
        for key in 0..count {
            add(&mut table, key);
        }
        // Gaps before the last entry must not be searched again and again either.
        for index in (0..table.len()).step_by(3) {
            table.remove(index).unwrap();
        }
        let start = Instant::now();
        let mut previous = count;
        while let Some((key, _)) = table.pop_last() {
            let key = key.as_small_int().unwrap();
            assert!(key < previous && key % 3 != 0);
            previous = key;
        }
        assert!(cfg!(miri) || start.elapsed() < Duration::from_secs(2));
        assert_eq!((table.len(), previous), (0, 1));
        assert!(table.end() <= 1);
        add(&mut table, 5);
        assert_eq!(keys(&table), [5]);
    }

    #[test]
    fn removing_every_key_from_the_end_takes_linear_time() {
        let count = size(100_000, 300);
        let mut table = Table::new();
        for key in 0..count {
            add(&mut table, key);
        }
        let start = Instant::now();
        for key in (0..count).rev() {
            table.remove(find(&table, key).unwrap()).unwrap();
        }
        assert!(cfg!(miri) || start.elapsed() < Duration::from_secs(2));
        assert_eq!((table.len(), table.last_index()), (0, None));
    }

    #[test]
    fn a_removed_last_entry_leaves_a_gap() {
        for count in [1, 6, 100] {
            let mut table = Table::new();
            for key in 0..count {
                add(&mut table, key);
            }
            let last = table.last_index().unwrap();
            table.remove(last).unwrap();
            assert_eq!(table.end(), last + 1);
            // So the new entry comes after the place of the old one.
            add(&mut table, count);
            assert_eq!(table.next_index(last), Some(last + 1));

            // Taking an entry also drops all gaps after it.
            assert_eq!(table.pop_last(), Some((int(count), -count)));
            assert_eq!(table.end(), last + 1);
            let expected = (count > 1).then(|| (int(count - 2), 2 - count));
            assert_eq!(table.pop_last(), expected);
            assert!(table.end() <= last.max(1));
        }
    }

    #[test]
    fn a_compact_clone_has_no_gaps() {
        for count in [0, 6, 100] {
            let mut table = Table::new();
            for key in 0..count {
                add(&mut table, key);
            }
            for key in (0..count).step_by(3) {
                table.remove(find(&table, key).unwrap()).unwrap();
            }
            let clone = table.try_compact_clone().unwrap();
            assert_eq!((clone.len(), clone.end()), (table.len(), table.len()));
            assert_eq!(keys(&clone), keys(&table));
            assert!(clone.owned_bytes() <= table.owned_bytes().max(8 * 24));
            for key in 0..count {
                let value = find(&clone, key).map(|index| clone.entry(index).unwrap().2);
                assert_eq!(value, (key % 3 != 0).then_some(-key));
            }
        }
    }

    #[test]
    fn a_compact_clone_of_an_emptied_table_is_small() {
        let mut table = Table::new();
        for key in 0..1000 {
            add(&mut table, key);
        }
        while table.len() > 10 {
            table.pop_last();
        }
        let clone = table.try_compact_clone().unwrap();
        assert_eq!(keys(&clone), (0..10).collect::<Vec<_>>());
        assert!(clone.owned_bytes() < 1000, "{}", clone.owned_bytes());
        while table.pop_last().is_some() {}
        assert_eq!(table.try_compact_clone().unwrap().owned_bytes(), 0);
    }

    #[test]
    fn clear_frees_the_memory() {
        let mut table = Table::new();
        for key in 0..100 {
            add(&mut table, key);
        }
        assert!(table.owned_bytes() >= 100 * (24 + 4));
        table.clear();
        assert_eq!((table.len(), table.owned_bytes()), (0, 0));
        assert_eq!(find(&table, 1), None);
        add(&mut table, 1);
        assert_eq!(keys(&table), [1]);
    }

    #[test]
    fn a_clone_is_independent() {
        let mut table = Table::new();
        for key in 0..50 {
            add(&mut table, key);
        }
        table.remove(10).unwrap();
        let mut clone = table.try_clone().unwrap();
        table.remove(20).unwrap();
        add(&mut clone, 100);
        assert_eq!(find(&clone, 20), Some(20));
        assert_eq!(find(&table, 100), None);
        assert_eq!((table.len(), clone.len()), (48, 50));
    }

    /// Runs random operations on a table and on a plain list, which must agree.
    fn compare_with_model(operations: i64, key_count: u64, hash: fn(i64) -> i64, mut random: u64) {
        let mut table = Table::new();
        let mut model: Vec<(i64, i64)> = Vec::new();
        for step in 0..operations {
            // Xorshift, a simple generator that gives the same numbers in every run.
            random ^= random << 13;
            random ^= random >> 7;
            random ^= random << 17;
            let key = i64::try_from((random >> 8) % key_count).unwrap();
            let found = find_with_hash(&table, hash(key), key);
            let expected = model.iter().position(|&(other, _)| other == key);
            assert_eq!(found.is_some(), expected.is_some(), "step {step}");
            match (random % 16, found, expected) {
                (0..8, None, _) => {
                    table.insert_new(hash(key), int(key), step).unwrap();
                    model.push((key, step));
                }
                (0..4, Some(index), Some(expected)) => {
                    table.set(index, step);
                    model[expected].1 = step;
                }
                (4..12, Some(index), Some(expected)) => {
                    let (_, value) = model.remove(expected);
                    assert_eq!(table.remove(index), Some((int(key), value)));
                }
                (12..14, ..) => {
                    let removed = table.pop_last();
                    let expected = model.pop().map(|(key, value)| (int(key), value));
                    assert_eq!(removed, expected);
                }
                (14, ..) => table
                    .try_reserve(usize::try_from(key % 64).unwrap())
                    .unwrap(),
                (15, ..) if key == 0 => {
                    table.clear();
                    model.clear();
                }
                (15, ..) if key < 3 => table = table.try_clone().unwrap(),
                (15, ..) if key < 6 => table = table.try_compact_clone().unwrap(),
                _ => {}
            }
            assert_eq!(table.len(), model.len());
            assert!(table.end() >= table.len());
            if step % 16 == 0 {
                let mut from = 0;
                for &(key, value) in &model {
                    let index = table.next_index(from).unwrap();
                    assert_eq!(table.entry(index), Some((hash(key), int(key), value)));
                    from = index + 1;
                }
                assert_eq!(table.next_index(from), None);
                let backwards: Vec<i64> = model.iter().rev().map(|&(key, _)| key).collect();
                assert_eq!(keys_backwards(&table), backwards);
                let mut live = Vec::new();
                table.for_each_live(|key, value| {
                    live.push((key.as_small_int().unwrap(), value));
                });
                assert_eq!(live, model);
            }
        }
    }

    #[test]
    fn for_each_live_skips_gaps_and_keeps_order() {
        let mut table = Table::new();
        let mut seen: Vec<(Value, i64)> = Vec::new();
        table.for_each_live(|key, value| seen.push((key, value)));
        assert_eq!(seen, []);

        for i in 0..20 {
            table.insert_new(i, int(i), i * 10).unwrap();
        }
        // Remove at start, middle, and end to leave gaps in entries.
        table.remove(0);
        table.remove(5);
        table.remove(6);
        table.remove(19);
        table.insert_new(99, int(99), 990).unwrap();

        let mut pairs = Vec::new();
        table.for_each_live(|key, value| pairs.push((key.as_small_int().unwrap(), value)));
        let expected: Vec<(i64, i64)> = (0..20)
            .filter(|i| !matches!(i, 0 | 5 | 6 | 19))
            .chain(std::iter::once(99))
            .map(|i| (i, i * 10))
            .collect();
        assert_eq!(pairs, expected);
    }

    #[test]
    fn random_operations_match_a_list() {
        let operations = size(20_000, 300);
        compare_with_model(operations, 12, |key| key, 1);
        compare_with_model(operations, 300, |key| key << 20, 2);
        compare_with_model(operations, 300, |key| key % 7 - 3, 3);
    }
}
