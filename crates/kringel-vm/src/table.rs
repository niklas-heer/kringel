//! The ordered hash table behind dictionaries and sets.
//!
//! The entries sit in one list, in the order in which they were added. A second
//! list, the positions, is the hash table: each slot holds the index of an entry.
//! A table with few entries has no positions, because reading all entries is
//! faster there and saves memory.
//!
//! A removed entry stays in the list as a gap, so the other entries keep their
//! indexes. Gaps go away when the table needs room. Only the entry at the very end leaves
//! no gap. A loop that remembers an index finds out with [`has_moved`](Table::has_moved)
//! whether it can go on.

#![allow(
    clippy::arithmetic_side_effects,
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    reason = "a table has at most MAX_BYTES, so all counts and indexes fit into 32 bits"
)]

use crate::error::Raised;
use crate::heap::Interrupt;
use crate::value::Value;

/// Temporary tables are charged by the heap when their owner is allocated.
static UNTRACKED: Interrupt = Interrupt::with_memory_limit(usize::MAX);

/// A table with at most this many entries, counting gaps, has no positions.
const SMALL: usize = 8;

/// Marks a slot that was never used. A search ends here.
const EMPTY: u32 = u32::MAX;
/// Marks a slot whose entry was removed. A search goes on.
const REMOVED: u32 = u32::MAX - 1;

/// The lowest bit of [`Table::moves`]. It is set if a loop has started or gone on since the
/// last move.
const WATCHED: u32 = 1;

/// One object is at most 4 GiB. An entry has at least 16 bytes, so an index is
/// always far below [`REMOVED`] and both counts fit in 28 bits.
const MAX_BYTES: usize = u32::MAX as usize;

/// A table fits in `MAX_BYTES`, so the top bit of the free slot count is spare.
/// This bit records a rebuild during key comparison without growing the table.
const REBUILT: u32 = 1 << 31;

/// A hash table that keeps the order in which entries were added.
///
/// It never compares keys, because that can run Python code. The caller asks for
/// each [`candidate`](Self::candidate) and compares the keys itself.
///
/// An index stays valid until the entry is removed or [`version`](Self::version)
/// changes. [`remove_in`](Self::remove_in) never moves other entries.
#[derive(Debug)]
pub struct Table<V> {
    entries: Vec<Entry<V>>,
    /// `None` for a small table. Otherwise the length is a power of two.
    positions: Option<Box<[u32]>>,
    live: u32,
    /// Number of slots that can still lose their `EMPTY` before a rebuild, plus
    /// the `REBUILT` bit. Small tables always have a nonzero count.
    free_slots: u32,
    version: u32,
    /// Two for each move that a loop can notice, and [`WATCHED`].
    moves: u32,
    /// Only needed when a running loop must distinguish a partial move
    /// from a full one. The array lets us allocate the box fallibly via Vec.
    history: Option<Box<[History; 1]>>,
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

/// The first index that has moved since any time in the past.
///
/// Both numbers of a move are larger than those of the move before it in the list. So the
/// first move after some time has the smallest index of all moves since then. A move with a
/// smaller index replaces those at the end of the list.
#[derive(Debug, Default)]
struct History(Vec<Move>);

#[derive(Debug, Clone, Copy)]
struct Move {
    /// [`Table::moves`] just after it.
    number: u32,
    /// The entries before this index stayed in their places.
    first: u32,
}

impl History {
    fn add(&mut self, new: Move) {
        while self.0.last().is_some_and(|last| last.first >= new.first) {
            self.0.pop();
        }
        debug_assert!(self.0.len() < self.0.capacity());
        self.0.push(new);
    }

    /// Returns the smallest index of all moves after `since`.
    fn first_since(&self, since: u32) -> usize {
        let index = self.0.partition_point(|old| old.number <= since);
        self.0.get(index).map_or(0, |old| old.first as usize)
    }
}

/// Result of comparing one candidate key during [`Table::probe_by_hash`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProbeMatch {
    /// The candidate equals the key being searched.
    Equal,
    /// The candidate is known to differ from the key; keep probing.
    Different,
    /// Only full Python equality can decide; stop probing.
    Unknown,
}

/// Outcome of [`Table::probe_by_hash`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProbeOutcome {
    /// Found an equal key at this entry index.
    Entry(usize),
    /// No entry matches the key.
    Missing,
    /// Probing stopped because a candidate needed full Python equality.
    Unknown,
}

/// Remembers how far a search for one hash has come.
///
/// A rebuild, clear or replacement invalidates the search.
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

fn buffer<T>(capacity: usize) -> Result<Vec<T>, Raised> {
    let mut values = Vec::new();
    values
        .try_reserve_exact(capacity)
        .map_err(|_| Raised::memory_error())?;
    Ok(values)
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
            history: None,
        }
    }
}

impl<V: Copy> Table<V> {
    #[inline]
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
    pub fn try_reserve(&mut self, more: usize) -> Result<(), Raised> {
        self.reserve_in(&UNTRACKED, more)
    }

    pub fn reserve_in(&mut self, account: &Interrupt, more: usize) -> Result<(), Raised> {
        if more <= self.room() && more <= self.entries.capacity() - self.entries.len() {
            return Ok(());
        }
        self.grow(account, more)
    }

    /// Returns the next entry with this hash, or `None` after the last one.
    ///
    /// The caller compares the keys. If that rebuilt the table or changed the entry
    /// at the returned index, the caller must start again with a new [`Search`].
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

    /// Probes the table directly for an entry with `hash` without `Search` state.
    /// The caller must not mutate the table inside `compare`.
    #[inline]
    pub fn probe_by_hash(
        &self,
        hash: i64,
        mut compare: impl FnMut(Value) -> ProbeMatch,
    ) -> ProbeOutcome {
        let Some(positions) = &self.positions else {
            for (index, entry) in self.entries.iter().enumerate() {
                if entry.hash == hash && entry.is_live() {
                    match compare(entry.key) {
                        ProbeMatch::Equal => return ProbeOutcome::Entry(index),
                        ProbeMatch::Different => {}
                        ProbeMatch::Unknown => return ProbeOutcome::Unknown,
                    }
                }
            }
            return ProbeOutcome::Missing;
        };
        let mask = positions.len() - 1;
        let mut probe = Probe::new(hash, mask);
        loop {
            let Some(&position) = positions.get(probe.slot) else {
                return ProbeOutcome::Missing;
            };
            if position == EMPTY {
                return ProbeOutcome::Missing;
            }
            let index = position as usize;
            if let Some(entry) = self.entries.get(index)
                && entry.hash == hash
            {
                match compare(entry.key) {
                    ProbeMatch::Equal => return ProbeOutcome::Entry(index),
                    ProbeMatch::Different => {}
                    ProbeMatch::Unknown => return ProbeOutcome::Unknown,
                }
            }
            probe.advance(mask);
        }
    }

    /// Probes the table directly for an entry with `hash` matching `matches`.
    /// Avoids `Search` state when the caller does not mutate the table during comparison.
    #[inline]
    pub fn find_by_hash(&self, hash: i64, mut matches: impl FnMut(Value) -> bool) -> Option<usize> {
        match self.probe_by_hash(hash, |key| {
            if matches(key) {
                ProbeMatch::Equal
            } else {
                ProbeMatch::Different
            }
        }) {
            ProbeOutcome::Entry(index) => Some(index),
            ProbeOutcome::Missing | ProbeOutcome::Unknown => None,
        }
    }

    /// Whether one more entry fits. Adding it then changes neither the memory of the table nor
    /// the place of another entry.
    #[inline]
    pub const fn has_room(&self) -> bool {
        self.entries.len() < self.entries.capacity() && (self.free_slots & !REBUILT) > 0
    }

    /// Adds an entry at the end. The caller knows that no equal key is there.
    ///
    /// # Errors
    ///
    /// Fails like [`try_reserve`](Self::try_reserve). The table then stays as it was.
    #[inline]
    pub fn insert_new(&mut self, hash: i64, key: Value, value: V) -> Result<(), Raised> {
        self.insert_in(&UNTRACKED, hash, key, value)
    }

    #[inline]
    pub fn insert_in(
        &mut self,
        account: &Interrupt,
        hash: i64,
        key: Value,
        value: V,
    ) -> Result<(), Raised> {
        debug_assert!(key != Value::UNSET, "this key marks a gap");
        if !self.has_room() {
            self.grow(account, 1)?;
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

    /// Replaces the value of a live entry and returns its old value in one lookup.
    #[inline]
    pub fn replace_value(&mut self, index: usize, value: V) -> Option<V> {
        let entry = self
            .entries
            .get_mut(index)
            .filter(|entry| entry.is_live())?;
        Some(std::mem::replace(&mut entry.value, value))
    }

    /// Name and attribute tables never have Python iterators, so their
    /// removal cannot require history storage or fail during rollback.
    pub fn remove_unwatched(&mut self, index: usize) -> Option<(Value, V)> {
        debug_assert_eq!(self.moves & WATCHED, 0);
        self.remove_ready(index)
    }

    #[cfg(test)]
    pub fn remove(&mut self, index: usize) -> Option<(Value, V)> {
        self.remove_in(&UNTRACKED, index).unwrap()
    }

    /// Removes an entry and returns its key and value. Other entries do not move.
    ///
    /// This leaves a gap, except for the entry at the very end. So a key that comes and goes
    /// leaves nothing behind, and loops inside each other can do this at any depth. The next
    /// new entry gets the same index, so this counts as a move for a loop that is past it.
    pub fn remove_in(
        &mut self,
        account: &Interrupt,
        index: usize,
    ) -> Result<Option<(Value, V)>, Raised> {
        if index.checked_add(1) == Some(self.entries.len())
            && self.moves & WATCHED != 0
            && self.entry(index).is_some()
        {
            self.reserve_move(account, index)?;
        }
        Ok(self.remove_ready(index))
    }

    fn remove_ready(&mut self, index: usize) -> Option<(Value, V)> {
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
        if index + 1 == self.entries.len() {
            self.entries.pop();
            self.moved(index);
        }
        Some(removed)
    }

    #[cfg(test)]
    fn pop_last(&mut self) -> Option<(Value, V)> {
        self.pop_in(&UNTRACKED).unwrap()
    }

    /// Removes the last entry and returns its key and value. Truncate
    /// trailing gaps so successive pops take linear time in total.
    pub fn pop_in(&mut self, account: &Interrupt) -> Result<Option<(Value, V)>, Raised> {
        let Some(last) = self.last_index() else {
            return Ok(None);
        };
        self.reserve_move(account, last)?;
        let removed = self.remove_ready(last);
        // Another version than after `remove`. An update of another dictionary accepts a removed
        // entry but not this, like `CPython`.
        self.changed();
        if self.entries.len() > last {
            self.entries.truncate(last);
            self.moved(last);
        }
        Ok(removed)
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
    /// does, use [`pop_in`](Self::pop_in).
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
    /// It also changes when [`try_reserve`](Self::try_reserve) rebuilds the table. Replacing
    /// a value does not change it.
    pub const fn version(&self) -> u32 {
        self.version
    }

    /// Save any rebuild seen by an outer comparison, then watch this one.
    /// A single comparison can rebuild the table arbitrarily often.
    pub const fn begin_comparison(&mut self) -> bool {
        let outer = self.free_slots & REBUILT != 0;
        self.free_slots &= !REBUILT;
        outer
    }

    /// Report a rebuild to this search and preserve it for any enclosing search.
    pub const fn end_comparison(&mut self, outer: bool) -> bool {
        let rebuilt = self.free_slots & REBUILT != 0;
        if outer {
            self.free_slots |= REBUILT;
        }
        rebuilt
    }

    /// Returns a number that changes when entries move and a loop can notice it.
    ///
    /// They move when the table drops gaps or gets other entries. Growing without a gap
    /// moves nothing.
    pub const fn moves(&self) -> u32 {
        self.moves
    }

    /// Returns [`moves`](Self::moves) for a loop that remembers an index from now on. If the
    /// number changes, the loop asks [`has_moved`](Self::has_moved) and calls this again.
    pub const fn watch(&mut self) -> u32 {
        self.moves |= WATCHED;
        self.moves
    }

    /// Whether a loop at `index` can miss an entry or see one twice, because entries have
    /// moved since [`watch`](Self::watch) returned `since`.
    ///
    /// Entries before the first dropped gap stay where they are. That matters for a loop
    /// that adds a key and removes it again in every step: only the gaps at the end go.
    pub fn has_moved(&self, index: usize, since: u32) -> bool {
        if self.moves == since {
            return false;
        }
        let history = self.history.as_deref();
        let first = history.map_or(0, |[history]| history.first_since(since));
        // An entry between the two has moved to this place, or it is new.
        first < index && self.next_index(first).is_some_and(|found| found < index)
    }

    /// Reserve before deleting or compacting. A move at zero supersedes
    /// every earlier move, so even clear and replacement never need space.
    fn reserve_move(&mut self, account: &Interrupt, first: usize) -> Result<(), Raised> {
        if first == 0 || self.moves & WATCHED == 0 {
            return Ok(());
        }
        if let Some([history]) = self.history.as_deref_mut() {
            if history.0.is_empty() {
                account.reserve_storage(&mut history.0, 2)?;
            } else if self.moves != u32::MAX
                && history
                    .0
                    .last()
                    .is_some_and(|last| last.first < first as u32)
            {
                account.reserve_storage(&mut history.0, 1)?;
            }
            return Ok(());
        }

        // Include a sentinel for watchers older than this history.
        account.check_memory(size_of::<History>() + size_of::<[Move; 4]>())?;
        let moves = buffer(4)?;
        let mut boxed = buffer(1)?;
        let bytes = size_of::<History>() + moves.capacity() * size_of::<Move>();
        boxed.push(History(moves));
        let history = boxed
            .into_boxed_slice()
            .try_into()
            .map_err(|_| Raised::unset())?;
        account.charge_memory(bytes)?;
        self.history = Some(history);
        Ok(())
    }

    /// Notes that the entries from `first` on are not where they were.
    fn moved(&mut self, first: usize) {
        let first = first as u32;
        if self.moves & WATCHED == 0 {
            // Every loop has missed the last move too. So only a smaller index is news.
            if let Some([history]) = self.history.as_deref_mut()
                && history.0.last().is_some_and(|last| first < last.first)
            {
                let number = self.moves;
                history.add(Move { number, first });
            }
            return;
        }
        self.moves = self.moves.wrapping_add(1);
        let number = self.moves;
        let Some([history]) = self.history.as_deref_mut() else {
            debug_assert_eq!(first, 0);
            return;
        };
        if number == 0 {
            // Numbers wrapped. Older watchers must assume everything moved.
            history.0.clear();
        }
        if history.0.is_empty() {
            if first == 0 {
                return;
            }
            history.add(Move {
                number: number.saturating_sub(2),
                first: 0,
            });
        }
        history.add(Move { number, first });
    }

    #[cfg(test)]
    pub fn clear(&mut self) {
        self.clear_in(&UNTRACKED);
    }

    /// Release entries and positions but keep any iterator history.
    pub fn clear_in(&mut self, account: &Interrupt) {
        let released = self.storage_bytes();
        let live = self.live;
        if live > 0 {
            // One more than removing every entry, so that an update can tell the two apart.
            self.version = self.version.wrapping_add(live).wrapping_add(1);
        }
        if self.end() > 0 {
            self.moved(0);
        }
        self.entries = Vec::new();
        self.positions = None;
        self.live = 0;
        self.free_slots = SMALL as u32 | REBUILT;
        account.release_memory(released);
    }

    /// Copies the table. Entries keep their indexes.
    ///
    /// # Errors
    ///
    /// Fails if there is not enough memory.
    fn try_clone(&self) -> Result<Self, Raised> {
        let mut entries = buffer(self.entries.len())?;
        entries.extend_from_slice(&self.entries);
        let positions = if let Some(present) = &self.positions {
            let mut positions = buffer(present.len())?;
            positions.extend_from_slice(present);
            Some(positions.into_boxed_slice())
        } else {
            None
        };
        Ok(Self {
            entries,
            positions,
            live: self.live,
            free_slots: self.free_slots,
            version: self.version,
            moves: 0,
            history: None,
        })
    }

    /// Preflight temporary storage. The heap charges the actual capacity
    /// on allocation, or the destination charges it on replacement.
    pub fn for_heap(account: &Interrupt, count: usize) -> Result<Self, Raised> {
        let mut table = Self::new();
        table.reserve_in(account, count)?;
        account.release_memory(table.owned_bytes());
        Ok(table)
    }

    #[cfg(test)]
    fn try_compact_clone(&self) -> Result<Self, Raised> {
        self.copy_for_heap(&UNTRACKED)
    }

    pub fn copy_for_heap(&self, account: &Interrupt) -> Result<Self, Raised> {
        if self.live == 0 {
            return Ok(Self::new());
        }
        // A table can have far more slots than it needs after many entries were taken.
        if self.end() == self.len() && self.slots() / 8 <= self.len() {
            account.check_memory(
                self.len() * size_of::<Entry<V>>() + self.slots() * size_of::<u32>(),
            )?;
            return self.try_clone();
        }
        let mut clone = Self::for_heap(account, self.len())?;
        for entry in self.entries.iter().filter(|entry| entry.is_live()) {
            clone.insert_new(entry.hash, entry.key, entry.value)?;
        }
        Ok(clone)
    }

    /// The copy is not charged yet. The two tables coexist until the swap.
    pub fn replace_in(&mut self, account: &Interrupt, new: Self) -> Result<(), Raised> {
        account.charge_memory(new.owned_bytes())?;
        self.transfer_in(account, new);
        Ok(())
    }

    /// Both tables are charged. Keep the destination's iterator history.
    pub fn transfer_in(&mut self, account: &Interrupt, new: Self) {
        let released = self.storage_bytes() + new.history_bytes();
        self.replace(new);
        account.release_memory(released);
    }

    /// Puts another table in place of this one and changes the version.
    ///
    /// Never assign a table over another one. Both can have the same version, and a
    /// lookup that is still running would then go on with an outdated [`Search`].
    fn replace(&mut self, new: Self) {
        if self.end() > 0 {
            self.moved(0);
        }
        *self = Self {
            version: self.version,
            moves: self.moves,
            history: self.history.take(),
            ..new
        };
        self.free_slots |= REBUILT;
        self.changed();
    }

    pub fn owned_bytes(&self) -> usize {
        self.storage_bytes() + self.history_bytes()
    }

    fn history_bytes(&self) -> usize {
        self.history.as_deref().map_or(0, |[history]| {
            size_of::<History>() + history.0.capacity() * size_of::<Move>()
        })
    }

    const fn storage_bytes(&self) -> usize {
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
        entries.min((self.free_slots & !REBUILT) as usize)
    }

    /// Returns how many entries, with gaps, the table can hold at its present size.
    const fn limit(&self) -> usize {
        match self.slots() {
            0 => SMALL,
            slots => usable(slots),
        }
    }

    #[cold]
    fn grow(&mut self, account: &Interrupt, more: usize) -> Result<(), Raised> {
        if more > self.room() {
            return self.rebuild(account, more, MAX_BYTES);
        }
        // Only the list of entries is too short. That is so for a new small table
        // and for a clone, which has no spare memory.
        let len = self.entries.len();
        let capacity = if self.positions.is_none() {
            (len + more).next_power_of_two().max(SMALL / 2)
        } else {
            self.limit()
        };
        if !account.tracks_memory() {
            return self
                .entries
                .try_reserve_exact(capacity - len)
                .map_err(|_| Raised::memory_error());
        }
        account.check_memory(capacity * size_of::<Entry<V>>())?;
        let mut entries = buffer(capacity)?;
        account.charge_memory(entries.capacity() * size_of::<Entry<V>>())?;
        let old = self.entries.capacity() * size_of::<Entry<V>>();
        entries.append(&mut self.entries);
        self.entries = entries;
        account.release_memory(old);
        Ok(())
    }

    /// Drops the gaps and the removed slots, and chooses a new size of at most
    /// `max_bytes`. Only tests use another limit than [`MAX_BYTES`].
    fn rebuild(
        &mut self,
        account: &Interrupt,
        more: usize,
        max_bytes: usize,
    ) -> Result<(), Raised> {
        let live = self.len();
        let wanted = live.saturating_add(more);
        if wanted > max_bytes / size_of::<Entry<V>>() {
            return Err(Raised::memory_error());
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
            return Err(Raised::memory_error());
        };

        let first_gap = if self.end() > live {
            self.entries.iter().position(|entry| !entry.is_live())
        } else {
            None
        };
        // A watched compaction may still fail when reserving move history.
        // Only grow in place when no fallible operation will follow it.
        let old = self.entries.capacity();
        let in_place = !account.tracks_memory()
            && capacity > old
            && (first_gap.is_none() || self.moves & WATCHED == 0);
        let replace = capacity != old && !in_place;
        let entry_bytes = if replace {
            capacity * size_of::<Entry<V>>()
        } else {
            0
        };
        let position_bytes = slots * size_of::<u32>();
        account.check_memory(position_bytes + entry_bytes)?;
        let mut positions = buffer(slots)?;
        let mut charge = position_bytes;
        let mut released = self.slots() * size_of::<u32>();
        let replacement = if replace {
            let entries = buffer(capacity)?;
            charge += entries.capacity() * size_of::<Entry<V>>();
            released += old * size_of::<Entry<V>>();
            Some(entries)
        } else {
            if in_place {
                self.entries
                    .try_reserve_exact(capacity - self.entries.len())
                    .map_err(|_| Raised::memory_error())?;
            }
            None
        };
        account.charge_memory(charge)?;
        if let Some(first) = first_gap {
            self.reserve_move(account, first)
                .inspect_err(|_| account.release_memory(charge))?;
        }
        if let Some(mut entries) = replacement {
            entries.extend(self.entries.iter().filter(|entry| entry.is_live()));
            self.entries = entries;
        } else {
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
        account.release_memory(released);
        self.free_slots |= REBUILT;
        self.changed();
        Ok(())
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
    fn table_budget_covers_both_buffers_and_a_watched_rebuild() {
        // Eight small entries grow to 21 entries and 32 positions.
        let small = 8 * 24;
        let large = 21 * 24 + 32 * 4;
        let account = Interrupt::with_memory_limit(small + large);
        let mut table = Table::new();
        for key in 0..8 {
            table.insert_in(&account, key, int(key), -key).unwrap();
        }
        assert_eq!(account.retained(), small);
        let version = table.version();
        account.charge_memory(1).unwrap();
        assert_eq!(
            table.insert_in(&account, 8, int(8), -8),
            Err(Raised::Stopped)
        );
        assert!(account.take_memory_denial());
        assert_eq!((table.version(), account.retained()), (version, small + 1));
        assert_eq!(keys(&table), (0..8).collect::<Vec<_>>());
        account.release_memory(1);
        for key in 8..21 {
            table.insert_in(&account, key, int(key), -key).unwrap();
        }
        assert_eq!(account.retained(), large);

        // A smaller replacement fits, but cannot yet record the first gap.
        for index in 1..20 {
            table.remove_in(&account, index).unwrap();
        }
        let since = table.watch();
        let version = table.version();
        assert_eq!(
            table.insert_in(&account, 21, int(21), -21),
            Err(Raised::Stopped)
        );
        assert!(account.take_memory_denial());
        assert_eq!(account.retained(), large);
        assert_eq!(
            (table.version(), table.moves(), table.end()),
            (version, since, 21)
        );
        assert_eq!(keys(&table), [0, 20]);

        // Removing the first key too makes this a full move. No new
        // history allocation is needed on retry.
        table.remove_in(&account, 0).unwrap();
        table.insert_in(&account, 21, int(21), -21).unwrap();
        assert_eq!(account.retained(), small);
        assert!(table.has_moved(1, since));
        assert_eq!(keys(&table), [20, 21]);
        table.clear_in(&account);
        assert_eq!(account.retained(), 0);
    }

    #[test]
    fn table_budget_denied_history_growth_keeps_the_last_entry() {
        let entries = 8 * 24;
        let history = size_of::<History>() + 4 * size_of::<Move>();
        let growth = 8 * size_of::<Move>();
        let account = Interrupt::with_memory_limit(entries + history + growth);
        let mut table = Table::new();
        table.reserve_in(&account, 8).unwrap();
        table.insert_in(&account, 0, int(0), 0).unwrap();
        for key in 1..=4 {
            table.insert_in(&account, key, int(key), key).unwrap();
            let since = table.watch();
            if key == 1 || key == 4 {
                // Deny the initial box and the later vector replacement in turn.
                let held = if key == 1 { growth + 1 } else { 1 };
                account.charge_memory(held).unwrap();
                let before = (table.version(), account.retained());
                assert_eq!(table.pop_in(&account), Err(Raised::Stopped));
                assert!(account.take_memory_denial());
                assert_eq!((table.version(), account.retained()), before);
                assert_eq!(table.moves(), since);
                assert_eq!(
                    table.entry(usize::try_from(key).unwrap()),
                    Some((key, int(key), key))
                );
                account.release_memory(held);
            }
            assert_eq!(table.pop_in(&account).unwrap(), Some((int(key), key)));
            table.insert_in(&account, key, int(key), key).unwrap();
        }
        assert_eq!(account.retained(), entries + size_of::<History>() + growth);
        table.clear_in(&account);
        assert_eq!(account.retained(), size_of::<History>() + growth);
        assert_eq!(account.retained(), table.owned_bytes());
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
        assert!(table.rebuild(&UNTRACKED, 1, limit).is_err());
        assert_eq!(keys(&table), (0..42).collect::<Vec<_>>());

        for key in 42..60 {
            table.remove(table.next_index(0).unwrap()).unwrap();
            assert_eq!(table.room(), 0);
            table.rebuild(&UNTRACKED, 1, limit).unwrap();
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
        let start = table.watch();
        table.try_reserve(1000).unwrap();
        table.remove(60);
        table.remove(40);
        // Neither growing nor a new gap moves an entry.
        assert_eq!(table.watch(), start);
        assert!(!table.has_moved(100, start));

        table.rebuild(&UNTRACKED, 1, MAX_BYTES).unwrap();
        let later = table.watch();
        assert_ne!(later, start);
        assert!(!table.has_moved(40, start));
        assert!(table.has_moved(41, start));
        assert!(!table.has_moved(100, later));

        // 98 entries are left. A key that comes and goes concerns only a loop past it.
        for _ in 0..3 {
            add(&mut table, 200);
            table.remove(98);
            table.watch();
        }
        add(&mut table, 200);
        assert!(!table.has_moved(98, later));
        assert!(table.has_moved(99, later));
        // Every loop has its own answer.
        assert!(!table.has_moved(40, start));
        assert!(table.has_moved(41, start));

        for change in [Table::clear, |table: &mut Table<i64>| {
            let copy = table.try_compact_clone().unwrap();
            table.replace(copy);
        }] {
            let since = table.watch();
            change(&mut table);
            add(&mut table, 1);
            assert!(table.has_moved(1, since));
            assert!(!table.has_moved(0, since));
            assert!(!table.has_moved(1, table.moves()));
        }
    }

    /// Without a loop, a table remembers nothing. With loops, it remembers only what one of
    /// them could ask.
    #[test]
    fn the_history_stays_short() {
        let mut table = Table::new();
        let churn = |table: &mut Table<i64>| {
            for key in 0..1000 {
                add(table, key);
                if key % 3 > 0 {
                    table.remove(table.next_index(0).unwrap());
                    table.pop_last();
                }
            }
        };
        churn(&mut table);
        assert!(table.history.is_none());
        table.watch();
        churn(&mut table);
        let length = |table: &Table<i64>| table.history.as_ref().unwrap()[0].0.len();
        assert!(length(&table) <= 2);
        for _ in 0..1000 {
            table.watch();
            add(&mut table, 5000);
            table.pop_last();
        }
        assert!(length(&table) <= 3);
        assert!(table.owned_bytes() > size_of::<History>());
        table.watch();
        table.clear();
        assert_eq!(length(&table), 1);
    }

    /// Without memory for the first move, the history is empty.
    #[test]
    fn a_move_that_was_not_noted_counts_for_ever() {
        let mut table = Table::new();
        for key in 0..6 {
            add(&mut table, key);
        }
        let old = table.watch();
        table.remove(1);
        table.try_reserve(100).unwrap();
        assert!(table.has_moved(3, old));
        table.history = Some(Box::default());
        assert!(table.has_moved(3, old));

        let new = table.watch();
        table.remove(4);
        assert!(!table.has_moved(3, new), "only the end has moved");
        assert!(table.has_moved(3, old), "the move before is forgotten");
    }

    /// The number of moves starts again at 0 one day.
    #[test]
    fn a_wrapped_number_means_that_everything_has_moved() {
        let mut table = Table::new();
        for key in 0..5 {
            add(&mut table, key);
        }
        table.moves = u32::MAX - 2;
        let since = table.watch();
        for _ in 0..3 {
            table.pop_last();
            add(&mut table, 9);
            assert!(!table.has_moved(4, table.moves()));
            table.watch();
        }
        assert!(table.has_moved(4, since));
        assert!(!table.has_moved(0, since));
    }

    /// Several loops remember an index at different times. For each of them, the table must
    /// know exactly whether an entry before its index has moved or is new.
    #[test]
    fn every_loop_learns_exactly_what_has_moved() {
        struct Loop {
            index: usize,
            since: u32,
            /// The entries before the index. No key ever comes back.
            seen: Vec<(usize, Value)>,
        }
        let before = |table: &Table<i64>, index: usize| -> Vec<(usize, Value)> {
            (0..index)
                .filter_map(|at| table.entry(at).map(|(_, key, _)| (at, key)))
                .collect()
        };
        let mut random = 7_u64;
        let mut random = |limit: usize| {
            random ^= random << 13;
            random ^= random >> 7;
            random ^= random << 17;
            usize::try_from(random >> 8).unwrap() % limit
        };
        let (mut moved, mut same) = (0, 0);
        for round in 0..size(3_000, 20) {
            let mut table = Table::new();
            let mut loops: Vec<Loop> = Vec::new();
            let mut next_key = 0;
            let most = [6, 12, 40][random(3)];
            for step in 0..60 {
                let end = table.end();
                match random(20) {
                    0..7 if table.len() < most => {
                        add(&mut table, next_key);
                        next_key += 1;
                    }
                    0..11 if end > 0 => {
                        table.remove(random(end));
                    }
                    11 | 12 => {
                        table.pop_last();
                    }
                    13 if random(6) == 0 => table.clear(),
                    13 if random(3) == 0 => {
                        let copy = table.try_compact_clone().unwrap();
                        table.replace(copy);
                        // These are other entries, even if they are equal.
                        for old in &mut loops {
                            old.seen.clear();
                        }
                    }
                    14 => table.try_reserve(random(20)).unwrap(),
                    15..18 if loops.len() < 5 => {
                        let index = random(end + 1);
                        let seen = before(&table, index);
                        let since = table.watch();
                        loops.push(Loop { index, since, seen });
                    }
                    18 if !loops.is_empty() => {
                        loops.remove(random(loops.len()));
                    }
                    _ => {}
                }
                for Loop { index, since, seen } in &loops {
                    let now = before(&table, *index);
                    let expected = now.iter().any(|entry| !seen.contains(entry));
                    let answer = table.has_moved(*index, *since);
                    assert_eq!(
                        answer, expected,
                        "round {round}, step {step}, index {index}"
                    );
                    *(if answer { &mut moved } else { &mut same }) += 1;
                }
            }
        }
        assert!(moved > size(1_000, 5) && same > size(1_000, 5));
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
        let outer = table.begin_comparison();
        for more in [usize::MAX, usize::MAX / 24, 1 << 40, MAX_BYTES / 24] {
            assert!(table.try_reserve(more).is_err(), "{more}");
        }
        assert_eq!(table.version(), version);
        assert!(!table.end_comparison(outer));
        assert_eq!(keys(&table), (0..20).collect::<Vec<_>>());
    }

    #[test]
    fn layout_and_clear_version_track_structural_changes() {
        assert_eq!(size_of::<Table<Value>>(), 64);
        assert_eq!(size_of::<Table<()>>(), 64);

        let mut table = Table::new();
        add(&mut table, 1);
        let outer = table.begin_comparison();
        add(&mut table, 2);
        table.remove(1).unwrap();
        assert!(!table.end_comparison(outer));

        let version = table.version();
        let outer = table.begin_comparison();
        table.clear();
        assert_eq!(table.version(), version.wrapping_add(2));
        let inner = table.begin_comparison();
        assert!(!table.end_comparison(inner));
        assert!(table.end_comparison(outer));

        let version = table.version();
        let outer = table.begin_comparison();
        let inner = table.begin_comparison();
        table.clear();
        assert_eq!(table.version(), version);
        assert!(table.end_comparison(inner));
        assert!(table.end_comparison(outer));

        let outer = table.begin_comparison();
        for key in 0..=i64::try_from(SMALL).unwrap() {
            add(&mut table, key);
        }
        assert!(table.end_comparison(outer));
        let outer = table.begin_comparison();
        table.replace(Table::new());
        assert!(table.end_comparison(outer));

        let outer = table.begin_comparison();
        for round in 0..256 {
            add(&mut table, round);
            assert_eq!(table.len(), 1);
            table.clear();
            assert_eq!(table.len(), 0);
        }
        assert!(table.end_comparison(outer));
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
    fn a_removed_last_entry_leaves_no_gap() {
        for count in [2, 6, 100] {
            let mut table = Table::new();
            for key in 0..count {
                add(&mut table, key);
            }
            let last = table.last_index().unwrap();
            let since = table.watch();
            table.remove(last - 1).unwrap();
            assert_eq!(table.end(), last + 1);
            assert_eq!(table.moves(), since);
            table.remove(last).unwrap();
            // The gap before it stays.
            assert_eq!(table.end(), last);
            assert!(!table.has_moved(last + 1, since));
            add(&mut table, count);
            assert_eq!(table.next_index(last - 1), Some(last));
            // Only a loop that is past this place misses the new entry.
            assert!(table.has_moved(last + 1, since));
            assert!(!table.has_moved(last, since));

            // Taking an entry also drops all gaps after it.
            add(&mut table, count + 1);
            table.remove(last).unwrap();
            assert_eq!(table.pop_last(), Some((int(count + 1), -count - 1)));
            assert_eq!(table.end(), last + 1);
            let expected = (count > 2).then(|| (int(count - 3), 3 - count));
            assert_eq!(table.pop_last(), expected);
            assert!(count == 2 || table.end() < last);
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
    fn probe_by_hash_reports_entry_missing_and_unknown() {
        for count in [4_i64, 20_i64] {
            let mut table = Table::new();
            for key in 0..count {
                // Force several keys onto hash 7 to test probe chains and stops.
                let hash = if key < 3 { 7 } else { key + 100 };
                table.insert_new(hash, int(key), key).unwrap();
            }
            if count > 8 {
                table.remove(0);
            }
            assert_eq!(
                table.probe_by_hash(7, |k| {
                    if k == int(2) {
                        ProbeMatch::Equal
                    } else {
                        ProbeMatch::Different
                    }
                }),
                ProbeOutcome::Entry(2)
            );
            assert_eq!(
                table.probe_by_hash(7, |_| ProbeMatch::Different),
                ProbeOutcome::Missing
            );
            let mut seen = Vec::new();
            assert_eq!(
                table.probe_by_hash(7, |k| {
                    seen.push(k);
                    if k == int(1) {
                        ProbeMatch::Unknown
                    } else {
                        ProbeMatch::Different
                    }
                }),
                ProbeOutcome::Unknown
            );
            assert_eq!(seen.last(), Some(&int(1)));
        }
    }

    #[test]
    fn replace_value_updates_live_entry_and_ignores_gaps() {
        let mut table = Table::new();
        add(&mut table, 1);
        add(&mut table, 2);
        assert_eq!(table.replace_value(0, 100), Some(-1));
        assert_eq!(table.entry(0), Some((1, int(1), 100)));
        table.remove(0);
        assert_eq!(table.replace_value(0, 200), None);
        assert_eq!(table.replace_value(99, 200), None);
    }

    #[test]
    fn random_operations_match_a_list() {
        let operations = size(20_000, 300);
        compare_with_model(operations, 12, |key| key, 1);
        compare_with_model(operations, 300, |key| key << 20, 2);
        compare_with_model(operations, 300, |key| key % 7 - 3, 3);
    }
}
